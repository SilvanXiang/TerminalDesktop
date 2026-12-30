use crate::event::{KeyCode::*, KeyEvent, KeyModifiers as Mod};
use crate::theme::Theme;
use crate::{
    highlight::Highlighter,
    preview::{self, Preview},
};
use anyhow::{Result, ensure};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use std::{collections::VecDeque, ops::Range};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

struct Edit {
    start: usize,
    old: String,
    new: String,
    before: usize,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Find,
    Replace,
    With,
    Go,
}
struct Cache {
    start: usize,
    theme: Theme,
    lines: Vec<Line<'static>>,
}
pub struct Editor {
    pub text: String,
    pub saved: String,
    pub readonly: bool,
    pos: usize,
    anchor: Option<usize>,
    starts: Vec<usize>,
    top: usize,
    left: usize,
    ext: String,
    newline: &'static str,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    history_bytes: usize,
    pub tool: Option<Tool>,
    query: String,
    replacement: String,
    number: String,
    pub preview: Option<Preview>,
    cache: Option<Cache>,
    follow: bool,
}
fn cells(s: &str) -> usize {
    s.split('\t').map(str::width).sum::<usize>() + 4 * s.matches('\t').count()
}
fn at_col(s: &str, col: usize) -> usize {
    let mut n = 0;
    for (i, g) in s.grapheme_indices(true) {
        n += if g == "\t" { 4 } else { g.width() };
        if n > col {
            return i;
        }
    }
    s.len()
}
impl Editor {
    pub fn new(text: String, ext: String) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self {
            newline: if text.contains("\r\n") { "\r\n" } else { "\n" },
            saved: text.clone(),
            text,
            pos: 0,
            anchor: None,
            starts,
            top: 0,
            left: 0,
            preview: preview::supports(&ext).then(Preview::new),
            ext,
            readonly: false,
            undo: VecDeque::new(),
            redo: vec![],
            history_bytes: 0,
            tool: None,
            query: String::new(),
            replacement: String::new(),
            number: String::new(),
            cache: None,
            follow: true,
        }
    }
    pub fn set_ext(&mut self, ext: String) {
        self.ext = ext;
        self.cache = None;
        self.preview = None
    }
    fn row(&self) -> usize {
        self.starts.partition_point(|i| *i <= self.pos) - 1
    }
    fn line(&self, row: usize) -> &str {
        let end = self.starts.get(row + 1).map_or(self.text.len(), |i| i - 1);
        let s = &self.text[self.starts[row]..end];
        s.strip_suffix('\r').unwrap_or(s)
    }
    fn selection(&self) -> Range<usize> {
        let a = self.anchor.unwrap_or(self.pos);
        a.min(self.pos)..a.max(self.pos)
    }
    fn replace(&mut self, range: Range<usize>, new: &str) {
        let first = self.starts.partition_point(|p| *p <= range.start);
        let last = self.starts.partition_point(|p| *p <= range.end);
        if new.len() != range.len() {
            for p in &mut self.starts[last..] {
                *p = *p - range.len() + new.len()
            }
        }
        self.starts.splice(
            first..last,
            new.match_indices('\n').map(|(i, _)| range.start + i + 1),
        );
        self.pos = range.start + new.len();
        self.anchor = None;
        self.text.replace_range(range, new);
        self.cache = None;
        self.follow = true;
    }
    fn edit(&mut self, r: Range<usize>, s: &str) -> Result<()> {
        ensure!(!self.readonly, "Read only · Ctrl+E exports a copy");
        ensure!(
            self.text.len() - r.len() + s.len() <= 2 << 20,
            "Editor limit is 2 MiB"
        );
        let change = Edit {
            start: r.start,
            old: self.text[r.clone()].into(),
            new: s.into(),
            before: self.pos,
        };
        self.replace(r, s);
        self.redo.clear();
        self.history_bytes += change.old.len() + change.new.len();
        self.undo.push_back(change);
        while self.undo.len() > 1024 || self.history_bytes > 8 << 20 {
            let e = self.undo.pop_front().unwrap();
            self.history_bytes -= e.old.len() + e.new.len();
        }
        Ok(())
    }
    fn history(&mut self, redo: bool) {
        if redo {
            if let Some(e) = self.redo.pop() {
                self.replace(e.start..e.start + e.old.len(), &e.new);
                self.history_bytes += e.new.len() + e.old.len();
                self.undo.push_back(e)
            }
        } else if let Some(e) = self.undo.pop_back() {
            self.replace(e.start..e.start + e.new.len(), &e.old);
            self.pos = e.before;
            self.history_bytes -= e.old.len() + e.new.len();
            self.redo.push(e)
        }
    }
    pub fn paste(&mut self, s: &str) -> Result<()> {
        if let Some(tool) = self.tool {
            self.field(tool).push_str(s.lines().next().unwrap_or(""));
            return Ok(());
        }
        ensure!(self.preview.is_none(), "Ctrl+P to edit source");
        let s = s
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', self.newline);
        self.edit(self.selection(), &s)
    }
    fn move_to(&mut self, pos: usize, select: bool) {
        if select {
            self.anchor.get_or_insert(self.pos);
        } else {
            self.anchor = None
        }
        self.pos = pos;
        self.follow = true;
    }
    fn gutter(&self) -> usize {
        self.starts.len().to_string().len() + 2
    }
    pub fn point(&mut self, p: Position, r: Rect, select: bool) {
        if self.preview.is_some() {
            return;
        }
        let row = (self.top + p.y.saturating_sub(r.y) as usize).min(self.starts.len() - 1);
        let col = self.left + (p.x.saturating_sub(r.x) as usize).saturating_sub(self.gutter());
        self.move_to(self.starts[row] + at_col(self.line(row), col), select)
    }
    pub fn wheel(&mut self, up: bool, h: u16) {
        if let Some(v) = &mut self.preview {
            for _ in 0..3 {
                v.scroll(if up { Up } else { Down }, h.saturating_sub(1))
            }
        } else {
            self.follow = false;
            self.top = if up {
                self.top.saturating_sub(3)
            } else {
                (self.top + 3).min(self.starts.len() - 1)
            }
        }
    }
    fn field(&mut self, t: Tool) -> &mut String {
        match t {
            Tool::Go => &mut self.number,
            Tool::With => &mut self.replacement,
            _ => &mut self.query,
        }
    }
    pub fn start_tool(&mut self, t: Tool) {
        self.preview = None;
        self.tool = Some(t);
        self.field(t).clear();
        if t == Tool::Replace {
            self.replacement.clear()
        }
        if t != Tool::Go && !self.selection().is_empty() {
            self.query = self.text[self.selection()]
                .lines()
                .next()
                .unwrap_or("")
                .to_owned()
        }
    }
    fn find(&mut self, back: bool) -> Result<()> {
        ensure!(!self.query.is_empty(), "Enter search text");
        let r = self.selection();
        let hit = if back {
            self.text[..r.start]
                .rfind(&self.query)
                .or_else(|| self.text.rfind(&self.query))
        } else {
            self.text[r.end..]
                .find(&self.query)
                .map(|i| r.end + i)
                .or_else(|| self.text.find(&self.query))
        };
        let Some(start) = hit else {
            anyhow::bail!("No match")
        };
        self.anchor = Some(start);
        self.pos = start + self.query.len();
        self.follow = true;
        Ok(())
    }
    fn tool_key(&mut self, t: Tool, k: KeyEvent, clip: &str, status: &mut String) -> Result<()> {
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        match k.code {
            Esc => self.tool = None,
            Enter if t == Tool::Go => {
                let n = self.number.parse::<usize>()?;
                ensure!((1..=self.starts.len()).contains(&n), "Line out of range");
                self.move_to(self.starts[n - 1], false);
                self.tool = None
            }
            Enter | Tab if t == Tool::Replace => {
                self.find(false)?;
                self.tool = Some(Tool::With)
            }
            Tab if t == Tool::With => self.tool = Some(Tool::Replace),
            Enter if t == Tool::With => {
                let r = self.selection();
                if self.text[r.clone()] == self.query {
                    self.edit(r, &self.replacement.clone())?
                }
                if self.text.contains(&self.query) {
                    self.find(false)?
                } else {
                    self.tool = None;
                    *status = "Replaced".into()
                }
            }
            Enter | Down if t != Tool::Go => self.find(false)?,
            Up if t != Tool::Go => self.find(true)?,
            Char('a') if ctrl && t == Tool::With => {
                let count = self.text.matches(&self.query).count();
                ensure!(count > 0, "No match");
                ensure!(
                    self.text.len() - count * self.query.len()
                        + count.saturating_mul(self.replacement.len())
                        <= 2 << 20,
                    "Result exceeds 2 MiB"
                );
                let new = self.text.replace(&self.query, &self.replacement);
                self.edit(0..self.text.len(), &new)?;
                self.move_to(0, false);
                self.tool = None;
                *status = format!("Replaced {count} matches")
            }
            Char('u') if ctrl => self.field(t).clear(),
            Char('v') if ctrl => self.paste(clip)?,
            Backspace => {
                self.field(t).pop();
            }
            Char(c) if !ctrl => self.field(t).push(c),
            _ => (),
        }
        Ok(())
    }
    pub fn key(
        &mut self,
        k: KeyEvent,
        h: u16,
        clip: &mut String,
        status: &mut String,
    ) -> Result<()> {
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        let shift = k.modifiers.contains(Mod::SHIFT);
        let h = h.saturating_sub(1);
        if let Some(t) = self.tool {
            if ctrl && k.code == Char('h') && t == Tool::Find && !self.readonly {
                self.tool = Some(Tool::Replace);
                self.replacement.clear();
                return Ok(());
            }
            if ctrl && k.code == Char('f') && matches!(t, Tool::Replace | Tool::With) {
                self.tool = Some(Tool::Find);
                return Ok(());
            }
            return self.tool_key(t, k, clip, status);
        }
        if ctrl {
            match k.code {
                Char('p') if preview::supports(&self.ext) => {
                    self.preview = if self.preview.is_some() {
                        None
                    } else {
                        Some(Preview::new())
                    };
                    return Ok(());
                }
                Char('f') => {
                    self.start_tool(Tool::Find);
                    return Ok(());
                }
                Char('h') if !self.readonly => {
                    self.start_tool(Tool::Replace);
                    return Ok(());
                }
                Char('g') => {
                    self.start_tool(Tool::Go);
                    return Ok(());
                }
                Char('a') => {
                    self.preview = None;
                    self.anchor = Some(0);
                    self.pos = self.text.len();
                    self.follow = true;
                    return Ok(());
                }
                _ => (),
            }
        }
        if let Some(v) = &mut self.preview {
            v.scroll(k.code, h);
            return Ok(());
        }
        let r = self.selection();
        if ctrl {
            match k.code {
                Char('z') => self.history(false),
                Char('y') => self.history(true),
                Char('c' | 'x') if !r.is_empty() => {
                    *clip = self.text[r.clone()].to_string();
                    if k.code == Char('x') {
                        self.edit(r, "")?
                    }
                    *status = format!("{} chars copied", clip.chars().count())
                }
                Char('v') if !clip.is_empty() => self.paste(clip)?,
                Home => self.move_to(0, shift),
                End => self.move_to(self.text.len(), shift),
                _ => (),
            }
            return Ok(());
        }
        let p = self.pos;
        let row = self.row();
        let start = self.starts[row];
        match k.code {
            Char(c) => self.edit(r, &c.to_string())?,
            Tab => self.edit(r, "\t")?,
            Enter => {
                let indent = self.text[start..p]
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect::<String>();
                self.edit(r, &format!("{}{indent}", self.newline))?
            }
            Home => self.move_to(start, shift),
            End => self.move_to(start + self.line(row).len(), shift),
            Backspace | Delete if !r.is_empty() => self.edit(r, "")?,
            Left | Right if !shift && !r.is_empty() => {
                self.move_to(if k.code == Left { r.start } else { r.end }, false)
            }
            Left | Backspace if p > 0 => {
                let next = self.text[..p].grapheme_indices(true).next_back().unwrap().0;
                if k.code == Backspace {
                    self.edit(next..p, "")?
                } else {
                    self.move_to(next, shift)
                }
            }
            Right | Delete if p < self.text.len() => {
                let next = p + self.text[p..].graphemes(true).next().unwrap().len();
                if k.code == Delete {
                    self.edit(p..next, "")?
                } else {
                    self.move_to(next, shift)
                }
            }
            Up | Down | PageUp | PageDown => {
                let col = self.text[start..p].graphemes(true).count();
                let dy = if matches!(k.code, PageUp | PageDown) {
                    h as usize
                } else {
                    1
                };
                let row = if matches!(k.code, Up | PageUp) {
                    row.saturating_sub(dy)
                } else {
                    (row + dy).min(self.starts.len() - 1)
                };
                let line = self.line(row);
                let offset = line
                    .grapheme_indices(true)
                    .nth(col)
                    .map_or(line.len(), |(i, _)| i);
                self.move_to(self.starts[row] + offset, shift);
            }
            _ => (),
        }
        Ok(())
    }

    fn shortcuts(&self, row: usize, col: usize, width: usize) -> String {
        let save = if self.readonly {
            "Read only"
        } else if preview::supports(&self.ext) {
            "^P Preview"
        } else {
            "^S Save"
        };
        let mut label = format!(" {}:{}  {}  {save}", row + 1, col + 1, self.ext);
        for hint in ["^F Find", "^H Replace", "^G Line", "^E Save as"] {
            if self.readonly && hint == "^H Replace" {
                continue;
            }
            if label.width() + 2 + hint.len() > width {
                break;
            }
            label.push_str("  ");
            label.push_str(hint);
        }
        label
    }
    pub fn click_status(&mut self, x: usize, width: usize) {
        if self.preview.is_some() || self.tool.is_some() {
            return;
        }
        let row = self.row();
        let label = self.shortcuts(row, cells(&self.text[self.starts[row]..self.pos]), width);
        for (hint, tool) in [
            ("^F Find", Tool::Find),
            ("^H Replace", Tool::Replace),
            ("^G Line", Tool::Go),
        ] {
            if let Some((prefix, _)) = label.rsplit_once(hint) {
                let left = prefix.width();
                if (left..left + hint.len()).contains(&x) {
                    self.start_tool(tool);
                    return;
                }
            }
        }
    }
    pub fn draw(&mut self, f: &mut Frame, area: Rect, active: bool, theme: Theme) {
        let palette = theme.palette();
        let (accent, bar) = (palette.accent, palette.bar);
        let r = Rect::new(area.x, area.y, area.width, area.height - 1);
        let status = Rect::new(area.x, r.bottom(), area.width, 1);
        let label = if let Some(preview) = &mut self.preview {
            preview.draw(f, r, theme, &self.text, &self.ext)
        } else {
            let row = self.row();
            let col = cells(&self.text[self.starts[row]..self.pos]);
            let gutter = self.gutter();
            let width = r.width as usize - gutter;
            if self.follow {
                self.top = self
                    .top
                    .min(row)
                    .max((row + 1).saturating_sub(r.height as usize));
                self.left = self.left.min(col).max((col + 1).saturating_sub(width));
            }
            self.top = self
                .top
                .min(self.starts.len().saturating_sub(r.height as usize));
            let end = (self.top + r.height as usize).min(self.starts.len());
            if !self.cache.as_ref().is_some_and(|c| {
                c.theme == theme && c.start == self.top && c.lines.len() == end - self.top
            }) {
                let lines = if preview::markdown(&self.ext) {
                    let last = end - 1;
                    preview::source_lines(
                        &self.text,
                        self.starts[self.top]..self.starts[last] + self.line(last).len(),
                        theme,
                    )
                } else {
                    let mut hl = Highlighter::new(&self.ext, theme);
                    (self.top..end)
                        .map(|n| {
                            let s = self
                                .line(n)
                                .replace('\t', "    ")
                                .replace(char::is_control, "�");
                            Line::from(
                                hl.line(&s)
                                    .into_iter()
                                    .map(|(style, t)| Span::styled(t.to_owned(), style))
                                    .collect::<Vec<_>>(),
                            )
                        })
                        .collect()
                };
                self.cache = Some(Cache {
                    start: self.top,
                    lines,
                    theme,
                })
            }
            let range = self.selection();
            for (n, line) in self.cache.as_ref().unwrap().lines.iter().enumerate() {
                let y = r.y + n as u16;
                let i = self.top + n;
                if row == i && active {
                    f.buffer_mut()
                        .set_style(Rect::new(r.x, y, r.width, 1), Style::default().bg(bar))
                }
                let num = format!("{:>width$} │", i + 1, width = gutter - 2);
                f.buffer_mut().set_string(
                    r.x,
                    y,
                    num,
                    Style::default().fg(if i == row { accent } else { palette.dim }),
                );
                let x = r.x + gutter as u16;
                let content = Rect::new(x, y, width as u16, 1);
                if self.left <= 65535 {
                    f.render_widget(
                        Paragraph::new(line.clone()).scroll((0, self.left as u16)),
                        content,
                    );
                } else {
                    let raw = self.line(i);
                    let offset = at_col(raw, self.left);
                    let suffix = &raw[offset..];
                    let tail = at_col(suffix, width);
                    f.render_widget(
                        Paragraph::new(
                            suffix[..tail]
                                .replace('\t', "    ")
                                .replace(char::is_control, "�"),
                        ),
                        content,
                    )
                }
                let start = self.starts[i];
                let stop = start + self.line(i).len();
                if !range.is_empty() && range.end > start && range.start < stop {
                    let column = |ix: usize| {
                        cells(&self.text[start..ix.clamp(start, stop)])
                            .saturating_sub(self.left)
                            .min(width) as u16
                    };
                    let a = column(range.start);
                    let b = column(range.end);
                    if b > a {
                        f.buffer_mut().set_style(
                            Rect::new(x + a, y, b - a, 1),
                            Style::default().bg(accent).fg(bar),
                        )
                    }
                }
            }
            if active && self.tool.is_none() && (self.top..end).contains(&row) {
                f.set_cursor_position((
                    r.x + gutter as u16 + (col - self.left) as u16,
                    r.y + (row - self.top) as u16,
                ));
            }
            match self.tool {
                Some(Tool::Find) => format!(" Find › {}█   Enter next · ↑ prev · Esc", self.query),
                Some(Tool::Replace) => format!(" Replace › {}█   Enter to continue", self.query),
                Some(Tool::With) => {
                    format!(" With › {}█   Enter once · Ctrl+A all", self.replacement)
                }
                Some(Tool::Go) => format!(" Line › {}█   1–{}", self.number, self.starts.len()),
                None => self.shortcuts(row, col, area.width as usize),
            }
        };
        f.render_widget(
            Paragraph::new(label.replace(char::is_control, " "))
                .style(Style::default().fg(accent).bg(bar)),
            status,
        );
    }
}
