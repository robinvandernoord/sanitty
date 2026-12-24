//! The colours: karet's dark theme, a light one, or a VS Code theme file.
//!
//! karet's loader fills whatever a theme file cannot set (properties,
//! punctuation, problems, muted text) from its dark palette, which is
//! unreadable on a light background. [`Palette::adapt`] corrects those after
//! drawing: text gets darker until it stands out, backgrounds become a tint.

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;

use karet_core::ThemeRole;
use karet_core::TokenId;
use karet_theme::Rgba;
use karet_theme::Theme;
use karet_theme::contrast_ratio;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

const LIGHT: &str = include_str!("light.json");

/// The least contrast text keeps with its background (WCAG AA).
const READABLE: f32 = 4.5;

/// The roles a theme file cannot set, or often leaves out.
const ROLES: &[ThemeRole] = &[
    ThemeRole::Foreground,
    ThemeRole::Background,
    ThemeRole::CursorLine,
    ThemeRole::Cursor,
    ThemeRole::Selection,
    ThemeRole::LineNumber,
    ThemeRole::LineNumberActive,
    ThemeRole::IndentGuide,
    ThemeRole::MatchingBracket,
    ThemeRole::StatusBarBackground,
    ThemeRole::StatusBarForeground,
    ThemeRole::DiagnosticError,
    ThemeRole::DiagnosticWarning,
    ThemeRole::DiagnosticInfo,
    ThemeRole::DiagnosticHint,
    ThemeRole::DiffAdded,
    ThemeRole::DiffRemoved,
    ThemeRole::DiffModified,
    ThemeRole::SearchMatch,
    ThemeRole::SearchMatchCurrent,
    ThemeRole::HoverHighlight,
    ThemeRole::ActiveEditorRow,
    ThemeRole::Muted,
    ThemeRole::InlayHint,
    ThemeRole::ScrollbarTrack,
    ThemeRole::ScrollbarThumb,
];

/// More than the token classes karet has; it gives the rest the text colour.
const TOKENS: usize = 64;

type Rgb = (u8, u8, u8);

/// Adapts the dark palette's colours to a light theme.
pub struct Palette {
    background: Rgb,
    /// The dark palette's colours; empty for a dark theme, which keeps them.
    foreign: HashSet<Rgb>,
    /// Text colours worked out so far, by text and background.
    readable: HashMap<(Rgb, Rgb), Rgb>,
}

/// The theme `name` stands for: `dark`, `light`, the name of a VS Code theme
/// in the `themes` directory next to the settings, or a path to one. With a
/// message, and the dark theme, when it cannot be used.
pub fn load(name: &str) -> (Theme, Option<String>) {
    let failed = |why: String| (Theme::dark(), Some(format!("Theme {name}: {why}")));
    let text = match name {
        "dark" => return (Theme::dark(), None),
        "light" => LIGHT.to_string(),
        _ => {
            let Some(path) = file(name) else {
                return failed("no config directory".into());
            };
            match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(err) => return failed(format!("{}: {err}", path.display())),
            }
        }
    };
    match Theme::load_vscode(&plain_json(&text)) {
        Ok(theme) => (theme, None),
        Err(err) => failed(err.to_string()),
    }
}

/// Where a theme file is: a path as given (`~/` is the home directory), a bare
/// name in the `themes` directory.
fn file(name: &str) -> Option<PathBuf> {
    if let Some(rest) = name.strip_prefix("~/") {
        return dirs::home_dir().map(|home| home.join(rest));
    }
    if name.contains('/') {
        return Some(PathBuf::from(name));
    }
    let name = name.strip_suffix(".json").unwrap_or(name);
    crate::config_dir().map(|dir| dir.join("themes").join(format!("{name}.json")))
}

/// VS Code's theme files may hold comments and trailing commas; JSON may not.
fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut in_string = false;
    // A comma waits here (with the space after it) until something follows.
    let mut comma = String::new();
    while let Some(chr) = chars.next() {
        if in_string {
            out.push(chr);
            if chr == '\\' {
                out.extend(chars.next());
            } else if chr == '"' {
                in_string = false;
            }
            continue;
        }
        match chr {
            '/' if chars.peek() == Some(&'/') => {
                while chars.next_if(|next| *next != '\n').is_some() {}
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for next in chars.by_ref() {
                    if last == '*' && next == '/' {
                        break;
                    }
                    last = next;
                }
            }
            ',' => {
                out.push_str(&comma);
                comma = ",".into();
            }
            _ if chr.is_whitespace() => {
                if comma.is_empty() {
                    out.push(chr);
                } else {
                    comma.push(chr);
                }
            }
            _ => {
                if matches!(chr, '}' | ']') {
                    comma.clear();
                }
                out.push_str(&comma);
                comma.clear();
                in_string = chr == '"';
                out.push(chr);
            }
        }
    }
    out
}

fn plain(colour: Rgba) -> Rgb {
    (colour.r, colour.g, colour.b)
}

/// `colour` with `part` of a hundred of it, and the rest `other`.
fn mix(colour: Rgb, other: Rgb, part: u16) -> Rgb {
    let blend = |one: u8, two: u8| {
        let sum = u16::from(one) * part + u16::from(two) * (100 - part);
        u8::try_from(sum / 100).unwrap_or(u8::MAX)
    };
    (
        blend(colour.0, other.0),
        blend(colour.1, other.1),
        blend(colour.2, other.2),
    )
}

/// `text`, made darker until it reads well on `background`.
fn darkened(text: Rgb, background: Rgb) -> Rgb {
    let rgba = |colour: Rgb| Rgba::rgb(colour.0, colour.1, colour.2);
    (1..=20)
        .rev()
        .map(|step| mix(text, (0, 0, 0), step * 5))
        .find(|colour| contrast_ratio(rgba(*colour), rgba(background)) >= READABLE)
        .unwrap_or((0, 0, 0))
}

impl Palette {
    pub fn new(theme: &Theme) -> Self {
        let dark = Theme::dark();
        let foreign = if theme.is_dark() {
            HashSet::new()
        } else {
            let tokens = (0..TOKENS)
                .filter_map(|id| u16::try_from(id).ok())
                .map(|id| dark.color(TokenId(id)));
            let roles = ROLES.iter().map(|role| dark.role(*role));
            tokens.chain(roles).map(plain).collect()
        };
        Self {
            background: plain(theme.role(ThemeRole::Background)),
            foreign,
            readable: HashMap::new(),
        }
    }

    /// Correct what was drawn in the dark palette's colours.
    pub fn adapt(&mut self, buffer: &mut Buffer) {
        if self.foreign.is_empty() {
            return;
        }
        for cell in &mut buffer.content {
            let mut behind = self.background;
            if let Color::Rgb(red, green, blue) = cell.bg {
                behind = (red, green, blue);
                if self.foreign.contains(&behind) {
                    behind = mix(behind, self.background, 20);
                    cell.bg = Color::Rgb(behind.0, behind.1, behind.2);
                }
            }
            if let Color::Rgb(red, green, blue) = cell.fg
                && self.foreign.contains(&(red, green, blue))
            {
                let text = (red, green, blue);
                let (red, green, blue) = *self
                    .readable
                    .entry((text, behind))
                    .or_insert_with(|| darkened(text, behind));
                cell.fg = Color::Rgb(red, green, blue);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_left_out() {
        let text = "{ // one\n \"a\": \"x // y, }\", /* two */ \"b\": [1, 2, ],\n}";
        let value: Result<serde_json::Value, _> = serde_json::from_str(&plain_json(text));
        assert_eq!(
            value.ok(),
            Some(serde_json::json!({"a": "x // y, }", "b": [1, 2]}))
        );
    }

    #[test]
    fn everything_in_the_light_theme_is_readable() {
        let (theme, problem) = load("light");
        assert_eq!(problem, None);
        assert!(!theme.is_dark());
        let area = ratatui::layout::Rect::new(0, 0, 1, 1);
        let mut palette = Palette::new(&theme);
        let background = theme.role(ThemeRole::Background);
        for id in 0..TOKENS {
            let token = TokenId(u16::try_from(id).unwrap_or_default());
            let mut buffer = Buffer::empty(area);
            buffer.set_style(area, theme.token_style(token));
            palette.adapt(&mut buffer);
            let Some(Color::Rgb(red, green, blue)) = buffer.cell((0, 0)).map(|cell| cell.fg) else {
                continue;
            };
            let contrast = contrast_ratio(Rgba::rgb(red, green, blue), background);
            assert!(contrast >= READABLE, "{token:?}: {contrast}");
        }
    }

    #[test]
    fn a_missing_theme_is_reported() {
        let (theme, problem) = load("/no/such/theme.json");
        assert!(theme.is_dark());
        assert!(problem.is_some_and(|text| text.contains("/no/such/theme.json")));
    }
}
