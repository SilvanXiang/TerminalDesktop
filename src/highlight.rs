use crate::theme::{Palette, Theme};
use ratatui::style::Style;
use std::sync::LazyLock;
use syntect::{easy::HighlightLines, highlighting::ThemeSet, parsing::SyntaxSet};

static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_nonewlines);
static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);
pub struct Highlighter(HighlightLines<'static>, Palette);
impl Highlighter {
    pub fn new(language: &str, theme: Theme) -> Self {
        let name = language.to_ascii_lowercase();
        let token = match name.as_str() {
            "ts" | "tsx" | "jsx" | "typescript" | "mjs" | "cjs" => "js",
            "rs" | "rust" => "rs",
            "c++" => "cpp",
            "py" | "python3" => "py",
            "bash" | "zsh" | "shell" => "sh",
            "latex" | "ltx" => "tex",
            s => s,
        };
        let syntax = SYNTAX
            .find_syntax_by_token(token)
            .unwrap_or_else(|| SYNTAX.find_syntax_plain_text());
        Self(
            HighlightLines::new(syntax, &THEMES.themes["base16-ocean.dark"]),
            theme.palette(),
        )
    }
    pub fn line<'a>(&mut self, s: &'a str) -> Vec<(Style, &'a str)> {
        if s.len() <= 4096
            && let Ok(parts) = self.0.highlight_line(s, &SYNTAX)
        {
            return parts
                .into_iter()
                .map(|(style, s)| {
                    let c = style.foreground;
                    let p = self.1;
                    let color = match (c.r, c.g, c.b) {
                        (180, 142, 173) => p.purple,
                        (163, 190, 140) => p.green,
                        (208, 135, 112) | (235, 203, 139) => p.gold,
                        (191, 97, 106) => p.hot,
                        (143, 161, 179) => p.accent,
                        (150, 181, 180) => p.cyan,
                        (101, 115, 126) | (79, 91, 102) => p.dim,
                        _ => p.ink,
                    };
                    (Style::default().fg(color), s)
                })
                .collect();
        }
        vec![(Style::default(), s)]
    }
}
