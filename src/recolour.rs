//! Recolouring large files away from the input loop.
//!
//! Reading a large file again takes from tens of milliseconds to seconds,
//! depending on the language. Such a file gets a thread that owns its syntax
//! tree. An edit moves the colours on screen along at once, and the exact
//! ones follow as [`Event::Recoloured`]. Edits made while the thread is busy
//! are done together in its next pass.

use std::path::PathBuf;
use std::sync::mpsc;

use karet_core::AppliedEdit;
use karet_core::BytePos;
use karet_core::Highlights;
use karet_core::Span;
use karet_core::shift_span;
use karet_syntax::LanguageId;
use karet_syntax::LayeredHighlighter;
use karet_syntax::LayeredParser;
use karet_syntax::LayeredTree;
use tokio::sync::mpsc::UnboundedSender;

use crate::Event;
use crate::csv::Table;
use crate::rusthl::RustColourer;

/// Files from this many bytes on are coloured in the background.
pub const LARGE: usize = 128 * 1024;

/// What reading a text gives.
#[derive(Default)]
pub struct Painted {
    pub highlights: Option<Highlights>,
    /// For a CSV or TSV file, instead of colours: those are worked out for
    /// the lines on screen only.
    pub table: Option<Table>,
}

/// Colours a text and keeps its syntax tree, so an edit reparses only what it
/// touched.
pub struct Colourer {
    path: PathBuf,
    lang: Option<LanguageId>,
    /// For a CSV or TSV file. Detected once: a separator that flips mid-edit
    /// would repaint everything.
    separator: Option<u8>,
    /// For a Rust file.
    rust: Option<RustColourer>,
    tree: Option<LayeredTree>,
    parser: LayeredParser,
    highlighter: LayeredHighlighter,
}

impl Colourer {
    pub fn new(path: PathBuf, lang: Option<LanguageId>) -> Self {
        let rust = lang
            .filter(|_| path.extension().is_some_and(|ext| ext == "rs"))
            .and_then(RustColourer::new);
        Self {
            path,
            lang,
            rust,
            separator: None,
            tree: None,
            parser: LayeredParser::new(),
            highlighter: LayeredHighlighter::new(),
        }
    }

    /// Read `text`: its colours, or its columns and problems for a CSV file.
    /// See [`Self::colour`].
    pub fn paint(
        &mut self,
        text: &str,
        previous: Option<&Highlights>,
        edits: &[AppliedEdit],
    ) -> Painted {
        if !crate::csv::is_table(&self.path) {
            return Painted {
                highlights: self.colour(text, previous, edits),
                table: None,
            };
        }
        let separator = *self
            .separator
            .get_or_insert_with(|| crate::csv::detect_separator(&self.path, text));
        Painted {
            highlights: None,
            table: Some(crate::csv::check(text, separator)),
        }
    }

    /// The colours of `text`, given those (`previous`) of the text before
    /// `edits`. No edits is a fresh start, which parses everything.
    pub fn colour(
        &mut self,
        text: &str,
        previous: Option<&Highlights>,
        edits: &[AppliedEdit],
    ) -> Option<Highlights> {
        if crate::tshl::handles(&self.path)
            && let Some(highlights) = crate::tshl::highlight(text, &self.path)
        {
            return Some(highlights);
        }
        if let Some(rust) = &mut self.rust {
            return rust.colour(text, previous, edits);
        }
        let lang = self.lang?;
        if let (Some(tree), Some(previous), false) =
            (self.tree.as_mut(), previous, edits.is_empty())
            && let Ok(changed) = self.parser.reparse_changed(tree, edits, text)
        {
            return Some(
                self.highlighter
                    .rehighlight(tree, text, previous, edits, &changed),
            );
        }
        self.tree = self.parser.parse(lang, text).ok();
        let tree = self.tree.as_ref()?;
        Some(self.highlighter.highlight(tree, text))
    }
}

/// A text to colour and the edits that led to it from the job before.
struct Job {
    number: u64,
    text: String,
    edits: Vec<AppliedEdit>,
}

/// The background thread of one open file; it stops when this is dropped.
pub struct Worker {
    jobs: mpsc::Sender<Job>,
    /// The number of the last job sent.
    sent: u64,
    /// The edits of every job not answered yet, oldest first.
    pending: Vec<(u64, Vec<AppliedEdit>)>,
}

impl Worker {
    /// Start colouring `text` for the file opened as `instance`.
    pub fn start(
        mut colourer: Colourer,
        instance: u64,
        text: String,
        tx: UnboundedSender<Event>,
    ) -> std::io::Result<Self> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("recolour".into())
            .spawn(move || {
                let mut colours: Option<Highlights> = None;
                while let Ok(mut job) = inbox.recv() {
                    while let Ok(newer) = inbox.try_recv() {
                        job.number = newer.number;
                        job.text = newer.text;
                        // A fresh start among them makes the whole a fresh start.
                        if job.edits.is_empty() || newer.edits.is_empty() {
                            job.edits.clear();
                        } else {
                            job.edits.extend(newer.edits);
                        }
                    }
                    let started = std::time::Instant::now();
                    let painted = colourer.paint(&job.text, colours.as_ref(), &job.edits);
                    colours.clone_from(&painted.highlights);
                    crate::debug_log(&format!(
                        "recoloured in the background: {:?}",
                        started.elapsed()
                    ));
                    let answer = Event::Recoloured(instance, job.number, painted);
                    if tx.send(answer).is_err() {
                        return;
                    }
                }
            })?;
        let mut worker = Self {
            jobs,
            sent: 0,
            pending: Vec::new(),
        };
        worker.send(text, Vec::new());
        Ok(worker)
    }

    /// Hand over the text after `edits`. False when the thread is gone.
    pub fn send(&mut self, text: String, edits: Vec<AppliedEdit>) -> bool {
        self.sent += 1;
        self.pending.push((self.sent, edits.clone()));
        let job = Job {
            number: self.sent,
            text,
            edits,
        };
        self.jobs.send(job).is_ok()
    }

    /// Whether every job was answered.
    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.pending.is_empty()
    }

    /// The answer to job `number`, moved along by the edits made since.
    pub fn receive(&mut self, number: u64, mut painted: Painted) -> Painted {
        self.pending.retain(|(job, _)| *job > number);
        for (_, edits) in &self.pending {
            painted.shift(edits);
        }
        painted
    }
}

impl Painted {
    /// Move everything along with `edits`, until the exact answer is there.
    pub fn shift(&mut self, edits: &[AppliedEdit]) {
        if let Some(highlights) = &mut self.highlights {
            shift(highlights, edits);
        }
        if let Some(table) = &mut self.table {
            table.shift(edits);
        }
    }
}

/// Move `colours` along with `edits`, until the exact ones are there. A colour
/// an edit falls inside stretches over it, so typing in a comment or a string
/// stays coloured; other new text has none yet.
fn shift(colours: &mut Highlights, edits: &[AppliedEdit]) {
    if edits.is_empty() {
        return;
    }
    let mut spans = colours.all().to_vec();
    for edit in edits {
        let moved = |byte: BytePos| BytePos((byte.0 + edit.new_end_byte) - edit.old_end_byte);
        for coloured in &mut spans {
            // Text typed right before a coloured word is not part of it.
            coloured.span = if coloured.span.start.0 >= edit.old_end_byte {
                Span {
                    start: moved(coloured.span.start),
                    end: moved(coloured.span.end),
                }
            } else {
                shift_span(coloured.span, edit)
            };
        }
        spans.retain(|coloured| coloured.span.end > coloured.span.start);
    }
    *colours = Highlights::from_sorted_spans(spans);
}

#[cfg(test)]
mod tests {
    use karet_core::HighlightSpan;
    use karet_core::StandardToken;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn edit(start: usize, old_end: usize, new_end: usize) -> AppliedEdit {
        AppliedEdit {
            start_byte: start,
            old_end_byte: old_end,
            new_end_byte: new_end,
            ..AppliedEdit::default()
        }
    }

    fn shifted(edits: &[AppliedEdit]) -> Vec<(usize, usize)> {
        let span = |start, end| HighlightSpan {
            span: Span {
                start: BytePos(start),
                end: BytePos(end),
            },
            token: StandardToken::Keyword.id(),
        };
        let mut colours = Highlights::from_sorted_spans(vec![span(2, 5), span(10, 20)]);
        shift(&mut colours, edits);
        colours
            .all()
            .iter()
            .map(|coloured| (coloured.span.start.0, coloured.span.end.0))
            .collect()
    }

    #[test]
    fn colours_move_with_the_text() {
        // Typed inside, right before and right after a coloured span.
        assert_eq!(shifted(&[edit(12, 12, 13)]), [(2, 5), (10, 21)]);
        assert_eq!(shifted(&[edit(10, 10, 11)]), [(2, 5), (11, 21)]);
        assert_eq!(shifted(&[edit(5, 5, 6)]), [(2, 5), (11, 21)]);
        // Deleted: a whole span, and the start of one.
        assert_eq!(shifted(&[edit(1, 6, 1)]), [(5, 15)]);
        assert_eq!(shifted(&[edit(8, 12, 8)]), [(2, 5), (8, 16)]);
        // One edit after another.
        assert_eq!(
            shifted(&[edit(12, 12, 13), edit(0, 0, 2)]),
            [(4, 7), (12, 23)]
        );
    }

    /// A large Rust file edited while its colours are still being worked out
    /// ends up with the colours a fresh start gives.
    #[test]
    fn background_colours_end_up_exact() -> TestResult {
        let dir = std::env::temp_dir().join(format!("sanitty-recolour-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("large.rs");
        let item = "/// Adds *one*.\n///\n/// ```\n/// let x = 1;\n/// ```\nfn add() { println!(\"{}\", 1); }\n\n";
        std::fs::write(&path, item.repeat(LARGE / item.len() + 1))?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut doc = crate::doc::Doc::open_in_background(&path, tx)?;
        assert!(
            doc.painted.highlights.is_none(),
            "opening waited for the colours"
        );
        for text in ["let y = \"open", "\";", "\n/* a", " comment */", "\n"] {
            doc.type_text(text);
        }
        doc.undo();
        doc.backspace(false);
        while !doc.colours_settled() {
            let Some(Event::Recoloured(_, number, painted)) = rx.blocking_recv() else {
                return Err("the thread stopped".into());
            };
            doc.recoloured(number, painted);
        }
        let text = doc.buffer.text();
        std::fs::remove_dir_all(&dir)?;
        let fresh = crate::doc::highlight_text(&path, &text).ok_or("no colours")?;
        let got = doc
            .painted
            .highlights
            .as_ref()
            .ok_or("no colours after edits")?;
        assert_eq!(got.all(), fresh.all());
        Ok(())
    }
}
