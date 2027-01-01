use super::middle;
use crate::{fs::Entry, theme::Palette};
use ratatui::{Frame, layout::Rect, style::Color};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

enum Icon {
    Folder,
    Text,
    Code,
    Settings,
    Archive,
    Video,
    Image,
    Sheet,
    Database,
    Audio,
    Program,
    Book,
    Markdown,
}
use Icon::*;

pub(crate) fn label(name: &str, limit: usize) -> String {
    if name.width() <= limit {
        return name.to_string();
    }
    let mut suffix = name.len();
    let mut end_width = 0;
    for (at, g) in name.grapheme_indices(true).rev() {
        if end_width + g.width() > limit / 2 {
            break;
        }
        suffix = at;
        end_width += g.width()
    }
    let mut head = String::new();
    let mut used = end_width + 1;
    for g in name.graphemes(true) {
        if used + g.width() > limit {
            break;
        }
        head.push_str(g);
        used += g.width()
    }
    format!("{head}…{}", &name[suffix..])
}
impl Icon {
    fn classify(e: &Entry) -> Self {
        if e.dir {
            return Folder;
        }
        match crate::apps::extension(&e.name).as_str() {
            "md" | "markdown" | "mdown" => Markdown,
            "pdf" | "epub" | "doc" | "odt" | "rtf" => Book,
            ext if crate::apps::word_document(ext) => Book,
            "rs" | "go" | "c" | "h" | "cpp" | "hpp" | "java" | "js" | "ts" | "py" | "jsx"
            | "tsx" | "lua" | "css" | "html" | "sh" | "ps1" | "cs" | "tex" => Code,
            "zip" | "7z" | "rar" | "gz" | "xz" | "tar" | "bz2" | "zst" => Archive,
            "toml" | "json" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "xml" | "env"
            | "gitconfig" | "npmrc" => Settings,
            "db" | "sqlite" | "sqlite3" | "dat" | "bin" | "sql" => Database,
            "csv" | "xls" | "xlsx" | "ods" | "tsv" => Sheet,
            "exe" | "app" | "com" | "bat" | "msi" | "cmd" | "jar" => Program,
            "mp3" | "flac" | "aac" | "ogg" | "wav" | "m4a" => Audio,
            ext if crate::apps::video(ext) => Video,
            _ if crate::apps::photo(&e.name) => Image,
            _ => Text,
        }
    }
    fn art(self, p: Palette) -> ([&'static str; 4], Color) {
        match self {
            Folder => (["╭──╮    ", "├──┴───╮", "│      │", "╰──────╯"], p.accent),
            Archive => (["╭─┬─┬─╮", "│ │ │ │", "│ ╰─╯ │", "╰─────╯"], p.gold),
            Code => (["╭───┬╮", "│   ╰┤", "│ </>│", "╰────╯"], p.purple),
            Image => (["╭──────╮", "│  ◦   │", "│╱╲  ╱╲│", "╰──────╯"], p.cyan),
            Video => (["╭──────╮", "│  ▷   │", "│─•────│", "╰──────╯"], p.hot),
            Program => (["╭──────╮", "├──────┤", "│ >_   │", "╰──────╯"], p.green),
            Settings => (["╭──────╮", "│─●────│", "│────●─│", "╰──────╯"], p.dim),
            Sheet => (["╭──┬──╮", "├──┼──┤", "│  │  │", "╰──┴──╯"], p.green),
            Audio => (["  ╭───╮", "  │   │", "╭─┤ ╭─┤", "╰─╯ ╰─╯"], p.purple),
            Database => (["╭─────╮", "├─────┤", "├─────┤", "╰─────╯"], p.cyan),
            Book => (["╭┬───╮", "││ ─ │", "││   │", "╰┴───╯"], p.hot),
            Markdown => (["╭───┬╮", "│   ╰┤", "│ M↓ │", "╰────╯"], p.cyan),
            Text => (["╭───┬╮", "│── ╰┤", "│─── │", "╰────╯"], p.dim),
        }
    }
}
pub(super) fn draw(f: &mut Frame, c: Rect, e: &Entry, p: Palette, bg: Color) {
    let (rows, fg) = Icon::classify(e).art(p);
    for (i, s) in rows.iter().enumerate() {
        middle(f, c, c.y + i as u16, s, fg, bg)
    }
}
