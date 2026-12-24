//! Rainbow CSV: a colour per column, like `bat` does for `.csv` files.
//!
//! A small RFC 4180 style tokenizer, not a tree-sitter grammar: fields are split
//! on the detected separator, double-quoted fields may contain separators and line
//! breaks, and `""` inside quotes is an escaped quote.

use std::path::Path;

use karet_core::AppliedEdit;
use karet_core::BytePos;
use karet_core::HighlightSpan;
use karet_core::Span;
use karet_core::StandardToken;
use karet_core::TokenId;
use karet_core::shift_span;

/// Theme token classes the columns cycle through. Picked for distinct hues in
/// most themes; the actual colours come from the active theme.
const PALETTE: [StandardToken; 8] = [
    StandardToken::String,
    StandardToken::Type,
    StandardToken::Keyword,
    StandardToken::Tag,
    StandardToken::Constant,
    StandardToken::Function,
    StandardToken::Attribute,
    StandardToken::Namespace,
];

/// Separators are dimmed so the columns stand out.
const SEPARATOR: StandardToken = StandardToken::Comment;

/// The most rows that do not fit the header kept as problems. An export whose
/// header misses a name has one on every row, and each problem costs time on
/// every key; the top bar still counts them all.
pub const MAX_PROBLEMS: usize = 1000;

/// Whether a path should be shown as a table.
pub fn is_table(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("csv" | "tsv" | "psv")
    )
}

/// What the tokenizer learned about a table, for the status line.
#[derive(Default)]
pub struct Table {
    pub separator: u8,
    /// Field names from the first record.
    pub header: Vec<String>,
    /// Per line: whether it starts inside a quoted field, and the column index
    /// at its start (non-zero only when a quoted field spans lines).
    line_start: Vec<(bool, u32)>,
    /// Rows that do not fit the header (the first [`MAX_PROBLEMS`]), and an
    /// unclosed quote.
    pub problems: Vec<Problem>,
    /// How many rows do not fit the header, those not kept included.
    pub bad_rows: usize,
}

/// A structural problem, as a byte range in the text.
pub struct Problem {
    pub start: usize,
    pub end: usize,
    pub message: String,
    pub error: bool,
}

impl Table {
    /// A row with more or fewer fields than the header. Extra fields are marked
    /// themselves; a short row is marked as a whole.
    fn check_record(&mut self, start: usize, end: usize, fields: usize, extra: Option<usize>) {
        let width = self.header.len();
        if fields == width || (end <= start && fields == 1) {
            return; // it fits, or is a blank line
        }
        self.bad_rows += 1;
        if self.problems.len() >= MAX_PROBLEMS {
            return;
        }
        let (from, message) = if fields > width {
            let more = fields - width;
            let noun = if more == 1 { "field" } else { "fields" };
            (
                extra.unwrap_or(start),
                format!("{more} more {noun} than the header ({fields} instead of {width})"),
            )
        } else {
            let missing = width - fields;
            (
                start,
                format!("{fields} of {width} fields: this row is missing {missing}"),
            )
        };
        self.problems.push(Problem {
            start: from,
            end,
            message,
            error: false,
        });
    }

    /// Whether the text was read yet (a large file is read in the background).
    pub fn ready(&self) -> bool {
        self.separator != 0
    }

    /// The colours of `text`, the lines from `line` on, which start at `offset`
    /// in the file.
    pub fn colours(&self, line: usize, offset: usize, text: &str) -> Vec<HighlightSpan> {
        let mut spans = Vec::new();
        if !self.ready() {
            return spans;
        }
        let mut offset = offset;
        for (idx, line_text) in text.split_inclusive('\n').enumerate() {
            let (mut quoted, mut col) = self
                .line_start
                .get(line + idx)
                .copied()
                .unwrap_or((false, 0));
            let content = line_text.trim_end_matches(['\n', '\r']);
            let mut push = |from: usize, until: usize, token: TokenId| {
                if until > from {
                    spans.push(HighlightSpan {
                        span: Span::new(BytePos(offset + from), BytePos(offset + until)),
                        token,
                    });
                }
            };
            let mut start = 0;
            // A doubled quote closes and opens the field again, which leaves
            // the colours as they are.
            for (pos, byte) in content.bytes().enumerate() {
                if byte == b'"' {
                    quoted = !quoted;
                } else if byte == self.separator && !quoted {
                    push(start, pos, column_colour(col));
                    push(pos, pos + 1, SEPARATOR.id());
                    col += 1;
                    start = pos + 1;
                }
            }
            push(start, content.len(), column_colour(col));
            offset += line_text.len();
        }
        spans
    }

    /// Move everything along with `edits`, until the text is read again: lines
    /// that are new or changed count as starting a row.
    pub fn shift(&mut self, edits: &[AppliedEdit]) {
        for edit in edits {
            for problem in &mut self.problems {
                let span = Span::new(BytePos(problem.start), BytePos(problem.end));
                let moved = shift_span(span, edit);
                (problem.start, problem.end) = (moved.start.0, moved.end.0);
            }
            let count = self.line_start.len();
            let first = (edit.start_point.row + 1).min(count);
            let last = (edit.old_end_point.row + 1).clamp(first, count);
            let added = edit.new_end_point.row.saturating_sub(edit.start_point.row);
            self.line_start
                .splice(first..last, std::iter::repeat_n((false, 0), added));
        }
    }

    /// The zero-based column at `byte` within `line`, whose text is `text`.
    pub fn column_at(&self, line: usize, text: &str, byte: usize) -> u32 {
        let (mut quoted, mut col) = self.line_start.get(line).copied().unwrap_or((false, 0));
        let mut bytes = text.as_bytes().iter().enumerate().peekable();
        while let Some((idx, &chr)) = bytes.next() {
            if idx >= byte {
                break;
            }
            if quoted {
                // A doubled quote is an escaped quote and keeps the field open.
                if chr == b'"' && bytes.next_if(|&(_, &next)| next == b'"').is_none() {
                    quoted = false;
                }
            } else if chr == b'"' {
                quoted = true;
            } else if chr == self.separator {
                col += 1;
            }
        }
        col
    }

    /// A status-line label such as `col 4: aanleverroute`.
    pub fn describe(&self, col: u32) -> String {
        match self
            .header
            .get(col as usize)
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
        {
            Some(name) => format!("col {}: {name}", col + 1),
            None if col as usize >= self.header.len() => format!("col {} (no header)", col + 1),
            None => format!("col {}", col + 1),
        }
    }
}

fn column_colour(col: u32) -> TokenId {
    PALETTE
        .get(col as usize % PALETTE.len())
        .copied()
        .unwrap_or(StandardToken::String)
        .id()
}

/// Pick the separator from the extension, else from the first lines: the
/// candidate that appears most often, outside quotes, with the same count on
/// every sampled line wins.
pub fn detect_separator(path: &Path, text: &str) -> u8 {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("tsv") => return b'\t',
        Some("psv") => return b'|',
        _ => {}
    }
    let sample: Vec<&str> = text
        .lines()
        .filter(|line| !line.is_empty())
        .take(20)
        .collect();
    let mut best = (b',', 0usize, false);
    for sep in *b",;\t|" {
        let counts: Vec<usize> = sample
            .iter()
            .map(|line| count_unquoted(line, sep))
            .collect();
        let first = counts.first().copied().unwrap_or(0);
        let consistent = first > 0 && counts.iter().all(|count| *count == first);
        // Consistency beats frequency; then more separators per line wins.
        if (consistent, first) > (best.2, best.1) {
            best = (sep, first, consistent);
        }
    }
    best.0
}

fn count_unquoted(line: &str, sep: u8) -> usize {
    let mut quoted = false;
    line.bytes()
        .filter(|chr| {
            if *chr == b'"' {
                quoted = !quoted;
            }
            !quoted && *chr == sep
        })
        .count()
}

/// Read the whole text: its header, where each line starts, and its problems.
pub fn check(text: &str, separator: u8) -> Table {
    let bytes = text.as_bytes();
    let mut table = Table {
        separator,
        header: parse_header(text, separator),
        line_start: vec![(false, 0)],
        problems: Vec::new(),
        bad_rows: 0,
    };
    let width = table.header.len();
    let mut col: u32 = 0;
    let mut quoted = false;
    // Per record: where it starts, where its first field past the header's
    // width starts, and where the last quote opened.
    let mut record_start = 0;
    let mut extra_start: Option<usize> = None;
    let mut quote_start = 0;
    let mut iter = bytes.iter().enumerate().peekable();
    while let Some((idx, &chr)) = iter.next() {
        if quoted {
            if chr == b'"' {
                if iter.next_if(|&(_, &next)| next == b'"').is_none() {
                    quoted = false;
                }
            } else if chr == b'\n' {
                table.line_start.push((true, col));
            }
            continue;
        }
        if chr == b'"' {
            quoted = true;
            quote_start = idx;
        } else if chr == separator {
            col += 1;
            if col as usize == width {
                extra_start = Some(idx + 1);
            }
        } else if chr == b'\n' {
            let end = if idx > record_start && bytes.get(idx - 1) == Some(&b'\r') {
                idx - 1
            } else {
                idx
            };
            table.check_record(record_start, end, col as usize + 1, extra_start);
            col = 0;
            extra_start = None;
            record_start = idx + 1;
            table.line_start.push((false, 0));
        }
    }
    if quoted {
        table.problems.push(Problem {
            start: quote_start,
            end: bytes.len(),
            message: "Quote is never closed: the rest of the file is one field".into(),
            error: true,
        });
    } else {
        let end = bytes.len() - usize::from(bytes.ends_with(b"\r"));
        table.check_record(record_start, end, col as usize + 1, extra_start);
    }
    table
}

/// The first record's fields, unquoted.
fn parse_header(text: &str, separator: u8) -> Vec<String> {
    let sep = separator as char;
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(chr) = chars.next() {
        match chr {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            '\r' if !quoted => {}
            other if other == sep && !quoted => fields.push(std::mem::take(&mut field)),
            other => field.push(other),
        }
    }
    fields.push(field);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_semicolons() {
        let text = "a;b;c\n1;\"x, y\";3\n";
        assert_eq!(detect_separator(Path::new("f.csv"), text), b';');
    }

    #[test]
    fn quoted_separator_stays_in_column() -> Result<(), Box<dyn std::error::Error>> {
        let text = "naam,status,route\nAnglia,\"Aangeschreven, geen reactie\",Onbekend\n";
        let table = check(text, b',');
        assert_eq!(table.header, ["naam", "status", "route"]);
        let line = "Anglia,\"Aangeschreven, geen reactie\",Onbekend";
        let byte = line.find("Onbekend").ok_or("no Onbekend in line")?;
        assert_eq!(table.column_at(1, line, byte), 2);
        Ok(())
    }

    #[test]
    fn multiline_field_carries_column() {
        let text = "a,b,c\n1,\"two\nlines\",3\n";
        let table = check(text, b',');
        assert_eq!(table.column_at(2, "lines\",3", 7), 2);
    }

    #[test]
    fn reports_rows_that_do_not_fit_the_header() {
        let text = "a,b,c\n1,2,3\n1,2,3,4\n1,2\n\n";
        let table = check(text, b',');
        let found: Vec<(Option<&str>, &str)> = table
            .problems
            .iter()
            .map(|problem| {
                (
                    text.get(problem.start..problem.end),
                    problem.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found.len(),
            2,
            "{:?}",
            found.iter().map(|item| item.1).collect::<Vec<_>>()
        );
        let marked: Vec<Option<&str>> = found.iter().map(|item| item.0).collect();
        assert_eq!(marked, [Some("4"), Some("1,2")]);
    }

    #[test]
    fn reports_an_unclosed_quote() {
        let table = check("a,b\n1,\"open\n", b',');
        assert!(table.problems.iter().any(|problem| problem.error));
    }

    #[test]
    fn keeps_the_first_problems_but_counts_all() {
        let text = format!("a,b\n{}1,\"open\n", "1,2,3\n".repeat(MAX_PROBLEMS + 5));
        let table = check(&text, b',');
        assert_eq!(table.bad_rows, MAX_PROBLEMS + 5);
        assert_eq!(table.problems.len(), MAX_PROBLEMS + 1);
        // The unclosed quote is never the one left out.
        assert!(table.problems.last().is_some_and(|problem| problem.error));
    }

    #[test]
    fn colours_some_lines_of_a_table() {
        let text = "a,b\n1,\"two\r\nx, \"\"y\"\"\",3\n";
        let table = check(text, b',');
        let offset = text.find("x,").unwrap_or(0);
        let lines = text.get(offset..).unwrap_or("");
        let found: Vec<(Option<&str>, TokenId)> = table
            .colours(2, offset, lines)
            .iter()
            .map(|part| {
                let (start, end) = (part.span.start.0, part.span.end.0);
                (text.get(start..end), part.token)
            })
            .collect();
        let expected = [
            (Some("x, \"\"y\"\"\""), column_colour(1)),
            (Some(","), SEPARATOR.id()),
            (Some("3"), column_colour(2)),
        ];
        assert_eq!(found, expected);
    }
}
