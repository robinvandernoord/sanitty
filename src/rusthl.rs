//! Colouring Rust files, an edit at a time.
//!
//! karet derives every embedded layer of a file again on each edit: all doc
//! comments as one Markdown document, the code in those, and every macro body.
//! In a file of a few MB that takes seconds. Here the file has one tree,
//! reparsed incrementally, and karet's layers are only made for one doc
//! comment or macro at a time: the ones an edit reaches.

use std::sync::OnceLock;

use karet_core::AppliedEdit;
use karet_core::BytePos;
use karet_core::HighlightSpan;
use karet_core::Highlights;
use karet_core::Span;
use karet_core::StandardToken;
use karet_core::TokenId;
use karet_core::merge_spans;
use karet_core::shift_span;
use karet_syntax::LanguageId;
use karet_syntax::LayeredHighlighter;
use karet_syntax::LayeredParser;
use streaming_iterator::StreamingIterator;
use tree_sitter::InputEdit;
use tree_sitter::Parser;
use tree_sitter::Point;
use tree_sitter::Query;
use tree_sitter::QueryCursor;
use tree_sitter::Tree;

/// What karet's layers are made for.
const EMBEDDED: &str = "
(line_comment doc: (doc_comment)) @doc
(block_comment doc: (doc_comment)) @block
(macro_invocation) @macro
(macro_definition) @macro
";

pub struct RustColourer {
    lang: LanguageId,
    parser: Parser,
    tree: Option<Tree>,
    layers: LayeredParser,
    highlighter: LayeredHighlighter,
}

/// The two queries, compiled once: the colours, and [`EMBEDDED`].
fn queries() -> Option<&'static (Query, Query)> {
    static QUERIES: OnceLock<Option<(Query, Query)>> = OnceLock::new();
    QUERIES
        .get_or_init(|| {
            let language = tree_sitter_rust::LANGUAGE.into();
            let colours = Query::new(&language, tree_sitter_rust::HIGHLIGHTS_QUERY).ok()?;
            Some((colours, Query::new(&language, EMBEDDED).ok()?))
        })
        .as_ref()
}

/// A capture name's token, as karet maps it.
fn token_for(name: &str) -> Option<TokenId> {
    match name {
        "escape" => Some(StandardToken::StringEscape.id()),
        "constructor" => Some(StandardToken::Type.id()),
        "field" => Some(StandardToken::Property.id()),
        _ => crate::tshl::token_for(name),
    }
}

fn span(start: usize, end: usize) -> Span {
    Span::new(BytePos(start), BytePos(end))
}

/// `part` widened to whole lines.
fn whole_lines(text: &str, part: Span) -> Span {
    let bytes = text.as_bytes();
    let end = part.end.0.min(bytes.len());
    let start = part.start.0.min(end);
    let before = bytes.get(..start).unwrap_or_default();
    let after = bytes.get(end..).unwrap_or_default();
    span(
        before
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |found| found + 1),
        after
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |found| end + found + 1),
    )
}

impl RustColourer {
    /// `None` when the grammar does not load; karet does the colours then.
    pub fn new(lang: LanguageId) -> Option<Self> {
        queries()?;
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .ok()?;
        Some(Self {
            lang,
            parser,
            tree: None,
            layers: LayeredParser::new(),
            highlighter: LayeredHighlighter::new(),
        })
    }

    /// The colours of `text`, given those (`previous`) of the text before
    /// `edits`. No edits is a fresh start.
    pub fn colour(
        &mut self,
        text: &str,
        previous: Option<&Highlights>,
        edits: &[AppliedEdit],
    ) -> Option<Highlights> {
        let old = self.tree.take();
        let (Some(mut old), Some(previous), false) = (old, previous, edits.is_empty()) else {
            let tree = self.parser.parse(text, None)?;
            let spans = self.region(&tree, text, span(0, text.len()));
            self.tree = Some(tree);
            return Some(Highlights::from_sorted_spans(spans));
        };
        let mut changed: Vec<Span> = Vec::new();
        for edit in edits {
            let point = |pos: karet_core::BytePoint| Point::new(pos.row, pos.col);
            old.edit(&InputEdit {
                start_byte: edit.start_byte,
                old_end_byte: edit.old_end_byte,
                new_end_byte: edit.new_end_byte,
                start_position: point(edit.start_point),
                old_end_position: point(edit.old_end_point),
                new_end_position: point(edit.new_end_point),
            });
            for part in &mut changed {
                *part = shift_span(*part, edit);
            }
            changed.push(span(edit.start_byte, edit.new_end_byte));
        }
        let tree = self.parser.parse(text, Some(&old))?;
        changed.extend(
            old.changed_ranges(&tree)
                .map(|range| span(range.start_byte, range.end_byte)),
        );
        let regions = Self::widened(&tree, text, changed);

        let mut moved = previous.all().to_vec();
        for edit in edits {
            for coloured in &mut moved {
                coloured.span = shift_span(coloured.span, edit);
            }
        }
        let mut out: Vec<HighlightSpan> = Vec::with_capacity(moved.len());
        let mut kept = 0;
        let mut from = 0;
        for region in &regions {
            keep(&mut out, &moved, &mut kept, from, region.start.0);
            for fresh in self.region(&tree, text, *region) {
                emit(&mut out, fresh.span.start.0, fresh.span.end.0, fresh.token);
            }
            from = region.end.0;
        }
        keep(&mut out, &moved, &mut kept, from, text.len());
        self.tree = Some(tree);
        Some(Highlights::from_sorted_spans(out))
    }

    /// The lines to colour again for `changed`: with the whole of everything
    /// coloured or embedded that reaches them.
    fn widened(tree: &Tree, text: &str, changed: Vec<Span>) -> Vec<Span> {
        let lines = |parts: Vec<Span>| {
            merge_spans(
                parts
                    .into_iter()
                    .map(|part| whole_lines(text, part))
                    .collect(),
            )
        };
        let regions = lines(changed);
        let mut wide = regions.clone();
        for region in regions {
            wide.extend(
                captures(tree, text, region)
                    .iter()
                    .map(|cap| span(cap.start, cap.end)),
            );
            wide.extend(embedded(tree, text, region));
        }
        lines(wide)
    }

    /// The colours of `region`, which nothing embedded crosses the edge of.
    fn region(&mut self, tree: &Tree, text: &str, region: Span) -> Vec<HighlightSpan> {
        let (from, until) = (region.start.0, region.end.0);
        let mut paint: Vec<Option<TokenId>> = vec![None; until - from];
        let mut brush = |start: usize, end: usize, token: TokenId| {
            let (start, end) = (start.clamp(from, until), end.clamp(from, until));
            if let Some(cells) = paint.get_mut(start - from..end - from) {
                cells.fill(Some(token));
            }
        };
        let mut caps = captures(tree, text, region);
        // Outer and weaker ones first, so inner and more specific ones end up
        // on top: karet's order.
        caps.sort_by_key(|cap| {
            (
                std::cmp::Reverse(cap.end - cap.start),
                cap.specificity,
                std::cmp::Reverse(cap.index),
            )
        });
        for cap in caps {
            brush(cap.start, cap.end, cap.token);
        }
        for part in embedded(tree, text, region) {
            // Alone, a macro is only a statement with its semicolon.
            let Some(source) = text.get(part.start.0..part.end.0) else {
                continue;
            };
            let source = format!("{source};");
            let Ok(layered) = self.layers.parse(self.lang, &source) else {
                continue;
            };
            for coloured in self.highlighter.highlight(&layered, &source).all() {
                brush(
                    part.start.0 + coloured.span.start.0,
                    part.end.0.min(part.start.0 + coloured.span.end.0),
                    coloured.token,
                );
            }
        }
        let mut spans = Vec::new();
        let mut offset = from;
        for run in paint.chunk_by(PartialEq::eq) {
            let start = offset;
            offset += run.len();
            if let Some(&Some(token)) = run.first() {
                spans.push(HighlightSpan {
                    span: span(start, offset),
                    token,
                });
            }
        }
        spans
    }
}

struct Cap {
    start: usize,
    end: usize,
    specificity: usize,
    index: u32,
    token: TokenId,
}

/// The coloured nodes that reach `region`, whole.
fn captures(tree: &Tree, text: &str, region: Span) -> Vec<Cap> {
    let Some((query, _)) = queries() else {
        return Vec::new();
    };
    let names = query.capture_names();
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(region.start.0..region.end.0);
    let mut found = cursor.captures(query, tree.root_node(), text.as_bytes());
    let mut caps = Vec::new();
    while let Some((matched, idx)) = found.next() {
        if let Some(capture) = matched.captures.get(*idx)
            && let Some(name) = names.get(capture.index as usize)
            && let Some(token) = token_for(name)
        {
            caps.push(Cap {
                start: capture.node.start_byte(),
                end: capture.node.end_byte(),
                specificity: name.split('.').count(),
                index: capture.index,
                token,
            });
        }
    }
    caps
}

/// The doc comments and macros that reach or touch `region`, in order; not
/// those inside another. The lines of one doc comment are one part, also the
/// ones outside `region`.
fn embedded(tree: &Tree, text: &str, region: Span) -> Vec<Span> {
    let Some((_, query)) = queries() else {
        return Vec::new();
    };
    let mut cursor = QueryCursor::new();
    // A byte wider: a comment that only touches the region may have been
    // one with it before the edit.
    cursor.set_byte_range(region.start.0.saturating_sub(1)..region.end.0 + 1);
    let mut found = cursor.matches(query, tree.root_node(), text.as_bytes());
    let mut parts: Vec<Span> = Vec::new();
    while let Some(matched) = found.next() {
        for capture in matched.captures {
            let node = capture.node;
            let mut part = span(node.start_byte(), node.end_byte());
            if node.kind() == "line_comment" {
                if parts.iter().any(|known| contains(*known, part)) {
                    continue;
                }
                let mut first = node;
                while let Some(prev) = first.prev_sibling().filter(is_doc_line) {
                    first = prev;
                }
                let mut last = node;
                while let Some(next) = last.next_sibling().filter(is_doc_line) {
                    last = next;
                }
                part = span(first.start_byte(), last.end_byte());
            }
            parts.push(part);
        }
    }
    parts.sort_by_key(|part| (part.start.0, std::cmp::Reverse(part.end.0)));
    let mut out: Vec<Span> = Vec::new();
    for part in parts {
        if !out.last().is_some_and(|outer| contains(*outer, part)) {
            out.push(part);
        }
    }
    out
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.start.0 <= inner.start.0 && inner.end.0 <= outer.end.0
}

fn is_doc_line(node: &tree_sitter::Node) -> bool {
    node.kind() == "line_comment" && node.child_by_field_name("doc").is_some()
}

/// Add the parts of `spans` in `from..until`, starting at `next`.
fn keep(
    out: &mut Vec<HighlightSpan>,
    spans: &[HighlightSpan],
    next: &mut usize,
    from: usize,
    until: usize,
) {
    while let Some(coloured) = spans.get(*next) {
        let (start, end) = (coloured.span.start.0, coloured.span.end.0);
        emit(out, start.max(from), end.min(until), coloured.token);
        if end > until {
            return;
        }
        *next += 1;
    }
}

/// Add a colour, as one with the last when it goes on in the same.
fn emit(out: &mut Vec<HighlightSpan>, start: usize, end: usize, token: TokenId) {
    if end <= start {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.token == token
        && last.span.end.0 == start
    {
        last.span.end = BytePos(end);
        return;
    }
    out.push(HighlightSpan {
        span: span(start, end),
        token,
    });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn matches_karet_in_doc_comments_and_macros() -> Result<(), Box<dyn std::error::Error>> {
        let text = "/// Adds *one*:\n///\n/// ```\n/// let x = 1;\n/// ```\n#[inline]\nfn add(count: u32) -> u32 {\n    println!(\"{}\", vec![1, 2]);\n    count + 1 // one\n}\n";
        let lang = karet_syntax::language_id_from_path(Path::new("a.rs")).ok_or("no Rust")?;
        let tree = LayeredParser::new().parse(lang, text)?;
        let karet = LayeredHighlighter::new().highlight(&tree, text);
        let mut colourer = RustColourer::new(lang).ok_or("no grammar")?;
        let ours = colourer.colour(text, None, &[]).ok_or("no colours")?;
        // Compared per byte: karet may split a run where nothing changes.
        let paint = |highlights: &Highlights| -> Vec<Option<TokenId>> {
            let mut bytes = vec![None; text.len()];
            for part in highlights.all() {
                if let Some(cells) = bytes.get_mut(part.span.start.0..part.span.end.0) {
                    cells.fill(Some(part.token));
                }
            }
            bytes
        };
        assert_eq!(paint(&ours), paint(&karet));
        Ok(())
    }
}
