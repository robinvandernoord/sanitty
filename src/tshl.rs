//! Highlighting with tree-sitter directly, for languages karet colours too
//! little of.
//!
//! The highlights queries of tree-sitter-typescript and tree-sitter-cpp only
//! hold what the language adds to its base (JavaScript, C); editors run them
//! together with the base query. karet uses the added part alone, so `const`,
//! `if`, `return`, strings and comments in `.ts` and `.cpp` files stay
//! uncoloured. This combines both queries over the language's own grammar and
//! flattens the result the way karet does: the innermost capture wins, then
//! the more specific name, then the earlier pattern.
//!
//! Mojo has no grammar in karet. Its syntax is Python's with more keywords, so
//! it is parsed as Python and its own keywords (`fn`, `struct`, `var`, ...)
//! are coloured on top, with the name after `fn`, `struct` and `trait`.
//!
//! karet's Kotlin rules cover declarations only, so Kotlin gets fuller ones
//! here. The `CMake` grammar's rules mark a file's first comment as a `#!`
//! line through a predicate tree-sitter's Rust binding ignores, so that is
//! fixed up.
//!
//! Svelte and Astro run their script blocks (and Astro's `---` header) through
//! TypeScript, so those get the combined TypeScript query too, on top of what
//! karet colours in the rest of the file.

use std::path::Path;
use std::sync::OnceLock;

use karet_core::BytePos;
use karet_core::HighlightSpan;
use karet_core::Highlights;
use karet_core::Span;
use karet_core::StandardToken;
use karet_core::TokenId;
use karet_syntax::LayeredHighlighter;
use karet_syntax::LayeredParser;
use streaming_iterator::StreamingIterator;
use tree_sitter::Language;
use tree_sitter::Parser;
use tree_sitter::Query;
use tree_sitter::QueryCursor;

#[derive(Clone, Copy)]
enum Grammar {
    TypeScript,
    Tsx,
    Cpp,
    Mojo,
    Kotlin,
    Cmake,
    /// Svelte or Astro: karet for the file, TypeScript for its scripts.
    Embedding,
}

const KOTLIN_QUERY: &str = r#"
[(line_comment) (block_comment) (shebang)] @comment
[(string_literal) (multiline_string_literal)] @string
(character_literal) @string.special
(escape_sequence) @string.escape
[(number_literal) (float_literal)] @number
(annotation) @attribute
(user_type (identifier) @type)
(class_declaration name: (identifier) @type)
(object_declaration name: (identifier) @type)
(function_declaration name: (identifier) @function)
(call_expression . (identifier) @function.call)
(call_expression . (navigation_expression (identifier) @function.method.call .))
(parameter (identifier) @variable.parameter)
(this_expression) @variable.builtin
(super_expression) @variable.builtin
[
  "abstract" "actual" "annotation" "as" "by" "catch" "class" "companion" "const"
  "constructor" "crossinline" "data" "delegate" "do" "dynamic" "else" "enum"
  "expect" "external" "field" "file" "final" "finally" "for" "fun" "get" "if"
  "import" "in" "infix" "init" "inline" "inner" "interface" "internal" "is"
  "lateinit" "noinline" "object" "open" "operator" "out" "override" "package"
  "param" "private" "property" "protected" "public" "receiver" "return" "sealed"
  "set" "setparam" "suspend" "tailrec" "throw" "try" "typealias" "val" "value"
  "var" "vararg" "when" "where" "while"
] @keyword
"#;

/// Mojo's keywords that Python does not have, old spellings included.
const MOJO_KEYWORDS: &[&str] = &[
    "alias",
    "borrowed",
    "capturing",
    "comptime",
    "deinit",
    "escaping",
    "fn",
    "inout",
    "let",
    "mut",
    "out",
    "owned",
    "raises",
    "read",
    "ref",
    "struct",
    "trait",
    "var",
];

fn grammar(path: &Path) -> Option<Grammar> {
    match path.extension()?.to_str()? {
        "ts" | "mts" | "cts" => Some(Grammar::TypeScript),
        "tsx" => Some(Grammar::Tsx),
        "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "tpp" => {
            Some(Grammar::Cpp)
        }
        "mojo" | "\u{1f525}" => Some(Grammar::Mojo),
        "kt" | "kts" => Some(Grammar::Kotlin),
        "cmake" => Some(Grammar::Cmake),
        "svelte" | "astro" => Some(Grammar::Embedding),
        _ if path
            .file_name()
            .is_some_and(|name| name == "CMakeLists.txt") =>
        {
            Some(Grammar::Cmake)
        }
        _ => None,
    }
}

/// Whether this file is highlighted here rather than by karet.
pub fn handles(path: &Path) -> bool {
    grammar(path).is_some()
}

fn language(grammar: Grammar) -> Language {
    match grammar {
        Grammar::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        Grammar::Cmake => tree_sitter_cmake::LANGUAGE.into(),
        Grammar::TypeScript | Grammar::Embedding => {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
        }
        Grammar::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Grammar::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        Grammar::Mojo => tree_sitter_python::LANGUAGE.into(),
    }
}

/// The combined query, compiled once per grammar. The language's own
/// patterns come first so they rank as earlier patterns.
fn query(grammar: Grammar) -> Option<&'static Query> {
    static TYPESCRIPT: OnceLock<Option<Query>> = OnceLock::new();
    static TSX: OnceLock<Option<Query>> = OnceLock::new();
    static CPP: OnceLock<Option<Query>> = OnceLock::new();
    static MOJO: OnceLock<Option<Query>> = OnceLock::new();
    static KOTLIN: OnceLock<Option<Query>> = OnceLock::new();
    static CMAKE: OnceLock<Option<Query>> = OnceLock::new();
    let cmake = || tree_sitter_cmake::HIGHLIGHTS_QUERY.replace("#lua-match?", "#match?");
    let (cell, own, base) = match grammar {
        Grammar::Kotlin => (&KOTLIN, KOTLIN_QUERY, ""),
        Grammar::Cmake => (&CMAKE, "", ""),
        Grammar::TypeScript | Grammar::Embedding => (
            &TYPESCRIPT,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ),
        Grammar::Tsx => (
            &TSX,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ),
        Grammar::Cpp => (
            &CPP,
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            tree_sitter_c::HIGHLIGHT_QUERY,
        ),
        Grammar::Mojo => (&MOJO, tree_sitter_python::HIGHLIGHTS_QUERY, ""),
    };
    cell.get_or_init(|| {
        let source = if matches!(grammar, Grammar::Cmake) {
            cmake()
        } else {
            format!("{own}\n{base}")
        };
        match Query::new(&language(grammar), &source) {
            Ok(compiled) => Some(compiled),
            Err(err) => {
                crate::debug_log(&format!("highlight query: {err}"));
                None
            }
        }
    })
    .as_ref()
}

/// A capture name to a theme token: the name itself, else its prefixes
/// (`function.method.call` -> `function.method` -> `function`).
pub fn token_for(name: &str) -> Option<TokenId> {
    let mut rest = name;
    loop {
        if let Some(token) = StandardToken::from_capture_name(rest) {
            return Some(token.id());
        }
        rest = rest.rsplit_once('.')?.0;
    }
}

pub fn highlight(text: &str, path: &Path) -> Option<Highlights> {
    let grammar = grammar(path)?;
    let paint = if matches!(grammar, Grammar::Embedding) {
        embedding(text, path)?
    } else {
        paint(text, grammar)?
    };
    let mut spans = Vec::new();
    let mut offset = 0;
    for run in paint.chunk_by(PartialEq::eq) {
        let start = offset;
        offset += run.len();
        if let Some(&Some(token)) = run.first() {
            spans.push(HighlightSpan {
                span: Span::new(BytePos(start), BytePos(offset)),
                token,
            });
        }
    }
    Some(Highlights::from_sorted_spans(spans))
}

/// The token for every byte of `text`.
fn paint(text: &str, grammar: Grammar) -> Option<Vec<Option<TokenId>>> {
    let query = query(grammar)?;
    let mut parser = Parser::new();
    parser.set_language(&language(grammar)).ok()?;
    let tree = parser.parse(text, None)?;
    let names = query.capture_names();
    // (start, end, specificity, pattern, token)
    let mut caps: Vec<(usize, usize, usize, usize, TokenId)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), text.as_bytes());
    while let Some(matched) = matches.next() {
        for capture in matched.captures {
            let Some(name) = names.get(capture.index as usize) else {
                continue;
            };
            if let Some(token) = token_for(name) {
                let range = capture.node.byte_range();
                caps.push((
                    range.start,
                    range.end,
                    name.split('.').count(),
                    matched.pattern_index,
                    token,
                ));
            }
        }
    }
    // Paint outer and weaker captures first, so inner, more specific and
    // earlier-pattern captures end up on top.
    caps.sort_by(|lhs, rhs| {
        (rhs.1 - rhs.0)
            .cmp(&(lhs.1 - lhs.0))
            .then(lhs.2.cmp(&rhs.2))
            .then(rhs.3.cmp(&lhs.3))
    });
    let mut paint: Vec<Option<TokenId>> = vec![None; text.len()];
    for (start, end, _, _, token) in caps {
        for slot in paint
            .get_mut(start..end.min(text.len()))
            .into_iter()
            .flatten()
        {
            *slot = Some(token);
        }
    }
    if matches!(grammar, Grammar::Mojo) {
        mojo_keywords(text, &mut paint);
    }
    Some(paint)
}

/// A Svelte or Astro file: karet's colours, with every script block painted
/// over by the combined TypeScript query.
fn embedding(text: &str, path: &Path) -> Option<Vec<Option<TokenId>>> {
    let lang = karet_syntax::language_id_from_path(path)?;
    let tree = LayeredParser::new().parse(lang, text).ok()?;
    let mut paint: Vec<Option<TokenId>> = vec![None; text.len()];
    for entry in LayeredHighlighter::new().highlight(&tree, text).all() {
        for slot in paint
            .get_mut(entry.span.start.0..entry.span.end.0.min(text.len()))
            .into_iter()
            .flatten()
        {
            *slot = Some(entry.token);
        }
    }
    for (start, end) in scripts(text) {
        let Some(script) = text.get(start..end) else {
            continue;
        };
        let Some(colours) = self::paint(script, Grammar::Embedding) else {
            continue;
        };
        if let Some(slots) = paint.get_mut(start..end) {
            slots.copy_from_slice(&colours);
        }
    }
    Some(paint)
}

/// The byte ranges of the script in a Svelte or Astro file: the inside of
/// each `<script>` element, and an Astro `---` header.
fn scripts(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        found.push((4, 4 + end + 1));
    }
    let mut from = 0;
    while let Some(open) = text.get(from..).and_then(|rest| rest.find("<script")) {
        let tag = from + open;
        let Some(body) = text
            .get(tag..)
            .and_then(|rest| rest.find('>'))
            .map(|close| tag + close + 1)
        else {
            break;
        };
        let Some(end) = text
            .get(body..)
            .and_then(|rest| rest.find("</script>"))
            .map(|close| body + close)
        else {
            break;
        };
        found.push((body, end));
        from = end;
    }
    found
}

/// Colour Mojo's own keywords, and the name a `fn`, `struct` or `trait`
/// introduces, where the Python query left a word plain (so never inside a
/// string or comment).
fn mojo_keywords(text: &str, paint: &mut [Option<TokenId>]) {
    let is_word = |chr: char| chr.is_alphanumeric() || chr == '_';
    let plain = |slot: Option<&Option<TokenId>>| {
        slot.is_some_and(|token| token.is_none_or(|id| id == StandardToken::Variable.id()))
    };
    // The colour for the next word, if only spaces come before it.
    let mut pending: Option<TokenId> = None;
    let mut word_start: Option<usize> = None;
    for (pos, chr) in text.char_indices().chain([(text.len(), ' ')]) {
        if is_word(chr) {
            word_start.get_or_insert(pos);
            continue;
        }
        if let Some(start) = word_start.take() {
            let word = text.get(start..pos).unwrap_or_default();
            let token = if MOJO_KEYWORDS.contains(&word) {
                Some(StandardToken::Keyword.id())
            } else {
                pending
            };
            if let Some(token) = token
                && plain(paint.get(start))
            {
                for slot in paint.get_mut(start..pos).into_iter().flatten() {
                    *slot = Some(token);
                }
            }
            pending = match word {
                "fn" => Some(StandardToken::Function.id()),
                "struct" | "trait" => Some(StandardToken::Type.id()),
                _ => None,
            };
        }
        if !chr.is_whitespace() {
            pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_strings_and_comments_get_colour() -> Result<(), Box<dyn std::error::Error>> {
        let text = "// note\nfunction f(): void {\n  const x = \"s\";\n  if (x) { return; }\n}\n";
        let highlights = highlight(text, Path::new("a.ts")).ok_or("no highlights")?;
        let token_at = |needle: &str| -> Option<TokenId> {
            let pos = text.find(needle)?;
            highlights
                .all()
                .iter()
                .find(|entry| entry.span.start.0 <= pos && pos < entry.span.end.0)
                .map(|entry| entry.token)
        };
        assert_eq!(token_at("const"), Some(StandardToken::Keyword.id()));
        assert_eq!(token_at("return"), Some(StandardToken::Keyword.id()));
        assert_eq!(token_at("\"s\""), Some(StandardToken::String.id()));
        assert_eq!(token_at("// note"), Some(StandardToken::Comment.id()));
        Ok(())
    }

    #[test]
    fn cpp_gets_the_c_colours_too() -> Result<(), Box<dyn std::error::Error>> {
        let text = "#include <vector>\n// note\nclass Foo {\n  int f() const {\n    if (true) return 42;\n    auto x = \"s\";\n  }\n};\n";
        let highlights = highlight(text, Path::new("a.cpp")).ok_or("no highlights")?;
        let token_at = |needle: &str| -> Option<TokenId> {
            let pos = text.find(needle)?;
            highlights
                .all()
                .iter()
                .find(|entry| entry.span.start.0 <= pos && pos < entry.span.end.0)
                .map(|entry| entry.token)
        };
        assert_eq!(token_at("return"), Some(StandardToken::Keyword.id()));
        assert_eq!(token_at("\"s\""), Some(StandardToken::String.id()));
        assert_eq!(token_at("// note"), Some(StandardToken::Comment.id()));
        assert!(token_at("#include").is_some());
        assert!(token_at("class").is_some());
        Ok(())
    }

    #[test]
    fn mojo_keywords_get_colour() -> Result<(), Box<dyn std::error::Error>> {
        let text = "# fn in a comment\nstruct Point(Copyable):\n    var x: Int\n\n    fn add(self, owned other: Point) raises -> Int:\n        return self.x + 1\n\ndef main():\n    print(\"var\")\n";
        let highlights = highlight(text, Path::new("a.mojo")).ok_or("no highlights")?;
        let token_at = |needle: &str| -> Option<TokenId> {
            let pos = text.find(needle)?;
            highlights
                .all()
                .iter()
                .find(|entry| entry.span.start.0 <= pos && pos < entry.span.end.0)
                .map(|entry| entry.token)
        };
        let keyword = Some(StandardToken::Keyword.id());
        assert_eq!(token_at("struct"), keyword);
        assert_eq!(token_at("var x"), keyword);
        assert_eq!(token_at("fn add"), keyword);
        assert_eq!(token_at("owned"), keyword);
        assert_eq!(token_at("raises"), keyword);
        assert_eq!(token_at("return"), keyword);
        assert_eq!(token_at("add("), Some(StandardToken::Function.id()));
        assert_eq!(token_at("Point("), Some(StandardToken::Type.id()));
        assert_eq!(token_at("# fn"), Some(StandardToken::Comment.id()));
        assert_eq!(token_at("\"var\""), Some(StandardToken::String.id()));
        Ok(())
    }

    #[test]
    fn kotlin_cmake_and_svelte_get_colour() {
        let token_at = |path: &str, text: &str, needle: &str| -> Option<TokenId> {
            let highlights = highlight(text, Path::new(path))?;
            let pos = text.find(needle)?;
            highlights
                .all()
                .iter()
                .find(|entry| entry.span.start.0 <= pos && pos < entry.span.end.0)
                .map(|entry| entry.token)
        };
        let keyword = Some(StandardToken::Keyword.id());
        let kotlin =
            "fun f(name: String): Int {\n    if (name.isEmpty()) return 42\n    return 0\n}\n";
        assert_eq!(token_at("a.kt", kotlin, "if"), keyword);
        assert_eq!(token_at("a.kt", kotlin, "return"), keyword);
        assert_eq!(
            token_at("a.kt", kotlin, "String"),
            Some(StandardToken::Type.id())
        );
        let cmake = "# note\nadd_executable(app main.cpp)\n";
        assert_eq!(
            token_at("CMakeLists.txt", cmake, "# note"),
            Some(StandardToken::Comment.id())
        );
        let svelte = "<script>\n  let count = 42;\n</script>\n<p class=\"x\">{count}</p>\n";
        assert_eq!(token_at("a.svelte", svelte, "let"), keyword);
        assert_eq!(
            token_at("a.svelte", svelte, "42"),
            Some(StandardToken::Number.id())
        );
        assert!(token_at("a.svelte", svelte, "p class").is_some());
        let astro = "---\nconst title = \"hi\";\n---\n<p>{title}</p>\n";
        assert_eq!(token_at("a.astro", astro, "const"), keyword);
    }
}
