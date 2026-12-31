use crate::desk::*;
use crate::event::{KeyEvent, KeyModifiers as Mod, MouseEvent, MouseEventKind};
use crate::theme::Theme;
use anyhow::{Result, ensure};
use ratatui::layout::{Position, Rect};
#[cfg(not(target_arch = "wasm32"))]
pub type ClickTime = std::time::Instant;
#[cfg(target_arch = "wasm32")]
pub type ClickTime = crate::event::ClickTime;
use std::time::Duration;

pub const BAR: &[(u16, &str, Action)] = &[
    (0, " tdesk ", Action::DesktopMenu),
    (7, " Files ", Action::New),
    (14, " Shell ", Action::Shell),
    (21, " Tile ", Action::ChooseTiles),
    #[cfg(not(target_arch = "wasm32"))]
    (27, " Remote ", Action::Remote),
];
pub struct TabStrip {
    pub first: usize,
    pub count: usize,
    pub width: u16,
    pub plus: u16,
}
impl TabStrip {
    pub fn new(b: &Browser, r: Rect) -> Self {
        let available = r.width - 5;
        let width = (available as usize / b.tabs.len()).clamp(8, 19) as u16;
        let capacity = (available / width) as usize;
        let first = b.current / capacity * capacity;
        let count = (b.tabs.len() - first).min(capacity);
        Self {
            first,
            count,
            width,
            plus: r.x + 1 + width * count as u16,
        }
    }
}
pub struct FileBar {
    pub view: Rect,
    pub sort: Rect,
    pub find: Rect,
    pub find_label: &'static str,
    pub view_label: &'static str,
    pub sort_label: &'static str,
}
impl FileBar {
    pub fn new(r: Rect, tab: &Tab) -> Self {
        use unicode_width::UnicodeWidthStr;
        let view_label = match (tab.dir.is_pc(), tab.grid, r.width < 46) {
            (true, _, _) => " Refresh",
            (_, true, true) => " ≡ ",
            (_, false, true) => " ▦ ",
            (_, true, false) => " ≡ List ",
            _ => " ▦ Grid ",
        };
        let sort_label = if tab.dir.is_pc() {
            ""
        } else {
            match tab.sort {
                SortBy::Name => " ▼ A-Z ",
                SortBy::Descending => " ▼ Z-A ",
                SortBy::Created => " ▼ Created ",
                SortBy::Modified => " ▼ Modified ",
            }
        };
        let mut end = r.right() - 1;
        let mut place = |width: u16| {
            end -= width;
            Rect::new(end, r.y + 2, width, 1)
        };
        let find_label = match (tab.find.is_some(), r.width < 46) {
            (true, _) => " × ",
            (_, true) => " ⌕ ",
            _ => " ⌕ Find ",
        };
        let view = place(view_label.width() as u16);
        let sort = place(sort_label.width() as u16);
        let find = place(find_label.width() as u16);
        Self {
            view,
            sort,
            find,
            find_label,
            view_label,
            sort_label,
        }
    }
}
pub fn dock_width(d: &Desk) -> u16 {
    (d.area.width / d.wins.len().max(1) as u16).clamp(1, 18)
}
pub fn selection(p: Position, q: Position) -> Rect {
    Rect::new(
        p.x.min(q.x),
        p.y.min(q.y),
        p.x.abs_diff(q.x) + 1,
        p.y.abs_diff(q.y) + 1,
    )
}
pub struct Address {
    pub(crate) text: String,
    pub(crate) at: usize,
    selected: bool,
}
impl Address {
    pub(crate) fn new(text: String) -> Self {
        Self {
            at: text.len(),
            text,
            selected: true,
        }
    }
    pub fn insert(&mut self, s: &str) {
        if self.selected {
            self.text.clear();
            self.at = 0;
            self.selected = false
        }
        self.text.insert_str(self.at, s);
        self.at += s.len()
    }
    pub(crate) fn edit(&mut self, k: KeyEvent) {
        use crate::event::KeyCode::*;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        let prev = self.text[..self.at]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.at
            + self.text[self.at..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        match k.code {
            Char('a' | 'l') if ctrl => {
                self.selected = true;
                self.at = self.text.len();
                return;
            }
            Char('u') if ctrl => {
                self.selected = true;
                self.insert("")
            }
            Char(c) if !ctrl => self.insert(&c.to_string()),
            Left => self.at = if self.selected { 0 } else { prev },
            Right => self.at = if self.selected { self.text.len() } else { next },
            Home => self.at = 0,
            End => self.at = self.text.len(),
            Backspace | Delete if self.selected => self.insert(""),
            Backspace => {
                self.text.drain(prev..self.at);
                self.at = prev
            }
            Delete => {
                self.text.drain(self.at..next);
            }
            _ => return,
        }
        self.selected = false;
    }
    pub fn visible(&self, width: usize) -> (&str, u16, bool) {
        use unicode_width::UnicodeWidthChar;
        let mut col = 0;
        let mut start = self.at;
        for (i, c) in self.text[..self.at].char_indices().rev() {
            let n = c.width().unwrap_or(1);
            if col + n >= width {
                break;
            }
            col += n;
            start = i;
        }
        (&self.text[start..], col as u16, self.selected)
    }
}
pub struct FileSearch {
    pub field: Address,
    pub editing: bool,
    pub hits: Vec<usize>,
    pub origin: (usize, usize),
}
impl FileSearch {
    pub fn update(&mut self, items: &[crate::fs::Entry]) {
        let needle = self.field.text.to_lowercase();
        self.hits.clear();
        self.hits
            .extend(items.iter().enumerate().filter_map(|(i, entry)| {
                (needle.is_empty() || entry.name.to_lowercase().contains(&needle)).then_some(i)
            }));
        self.origin.0 = self.origin.0.min(items.len().saturating_sub(1));
        self.origin.1 = self.origin.1.min(items.len().saturating_sub(1));
    }
}
impl crate::desk::Tab {
    // A cell fills the row or tile. Only its contents should start a file drag.
    fn hits_content(&self, index: usize, body: Rect, area: Rect) -> bool {
        use unicode_width::UnicodeWidthStr;
        let c = self.cell(index, body);
        if !c.intersects(area) {
            return false;
        }
        let entry = self.item(index).unwrap();
        if !self.grid {
            let width = entry.name.width().min((c.width - 18) as usize) as u16;
            return Rect::new(c.x + 3, c.y, 3 + width, 1).intersects(area);
        }
        let centered = |width, y, height| Rect::new(c.x + (c.width - width) / 2, y, width, height);
        let icon = if photo(&entry.name) && !entry.loc.remote && entry.size <= 8 << 20 {
            c.width - 2
        } else {
            8
        };
        let label = crate::ui::icons::label(&entry.name, (c.width - 2) as usize);
        centered(icon, c.y, 4).intersects(area)
            || centered(label.width() as u16, c.y + 4, 1).intersects(area)
    }
    fn start_find(&mut self) {
        if let Some(find) = &mut self.find {
            find.editing = true;
            find.field.selected = true;
            find.field.at = find.field.text.len();
        } else {
            self.find = Some(FileSearch {
                field: Address::new(String::new()),
                editing: true,
                hits: (0..self.items.len()).collect(),
                origin: (self.focus, self.offset),
            });
        }
    }
    fn close_find(&mut self, body: Rect) {
        if let Some(find) = self.find.take() {
            self.focus = find.origin.0;
            let (cols, rows, _) = self.layout(body);
            self.offset =
                (find.origin.1 / cols).min(self.len().div_ceil(cols).saturating_sub(rows)) * cols;
            self.selected.clear();
        }
    }
    fn filter_names(&mut self) {
        let find = self.find.as_mut().unwrap();
        find.update(&self.items);
        self.selected.clear();
        self.focus = 0;
        self.offset = 0;
    }
    pub fn paste_find(&mut self, text: &str) {
        if let Some(find) = &mut self.find
            && find.editing
        {
            find.field.insert(text.lines().next().unwrap_or_default());
            self.filter_names();
        }
    }
}
impl Desk {
    fn confirm(&mut self, yes: bool) -> Result<()> {
        if self.confirm_quit {
            self.confirm_quit = false;
            if yes {
                self.action(Action::Quit)?;
            }
            Ok(())
        } else {
            self.finish_delete(yes)
        }
    }
    // The window stack follows focus. Dock slots follow creation order.
    pub fn dock_order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.wins.len()).collect();
        order.sort_unstable_by_key(|i| self.wins[*i].id);
        order
    }
    pub fn dock_close_at(&self, p: Position) -> Option<usize> {
        let dw = dock_width(self);
        let i = (p.x / dw) as usize;
        (p.y + 1 == self.area.height && dw >= 3 && p.x % dw == 1 && i < self.wins.len())
            .then(|| self.dock_order()[i])
    }
    pub fn key(&mut self, k: KeyEvent) -> Result<()> {
        use crate::event::KeyCode::*;
        use Action as A;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        #[cfg(not(target_arch = "wasm32"))]
        if self.dialog.is_some() {
            return self.dialog_key(k);
        }
        if k.code == F(12)
            && let Some(cancel) = &self.copying
        {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            self.transfer = "Cancelling…".into();
            return Ok(());
        }
        if let Some(mut picker) = self.tiling.take() {
            match k.code {
                Esc => return Ok(()),
                Up => picker.cursor = picker.cursor.saturating_sub(1),
                Down => picker.cursor = (picker.cursor + 1).min(picker.ids.len() - 1),
                Char(' ') => picker.toggle(),
                Enter if picker.selected.len() >= 2 => return self.tile(&picker.selected),
                _ => (),
            }
            self.tiling = Some(picker);
            return Ok(());
        }
        if self.confirm_quit || self.deleting.is_some() {
            return match k.code {
                Esc | Char('n' | 'N') | Enter => self.confirm(false),
                Char('y' | 'Y') if !ctrl => self.confirm(true),
                _ => Ok(()),
            };
        }
        if ctrl && k.code == Char('f') && self.address.is_some() {
            self.address = None;
        }
        if let Some(field) = &mut self.address {
            match k.code {
                Esc => self.address = None,
                Enter => {
                    let input = field.text.clone();
                    self.navigate_address(input)?;
                    self.address = None;
                }
                _ => field.edit(k),
            }
            return Ok(());
        }
        if let Some(mut dialog) = self.chooser.take() {
            match k.code {
                Esc => return Ok(()),
                Up => dialog.index = dialog.index.saturating_sub(1),
                Down => dialog.index = (dialog.index + 1).min(dialog.choices.len() - 1),
                Enter => return self.launch(dialog.loc, dialog.choices[dialog.index].1),
                _ => (),
            }
            self.chooser = Some(dialog);
            return Ok(());
        }
        if let Some((op, mut value)) = self.prompt.take() {
            match k.code {
                Esc => return Ok(()),
                Enter => {
                    if op == A::SaveAs {
                        let Some(i) = self.top() else { return Ok(()) };
                        let App::Text(loc, ed) = &mut self.wins[i].app else {
                            return Ok(());
                        };
                        let dir = loc
                            .parent()
                            .ok_or_else(|| anyhow::anyhow!("Missing parent directory"))?;
                        let dest = dir.join(&value)?;
                        if ed.readonly {
                            ensure!(
                                crate::apps::extension(&value) == "txt",
                                "Export read-only content as .txt"
                            )
                        }
                        self.store.write(&dest, ed.text.as_bytes(), true)?;
                        if !ed.readonly {
                            ed.saved.clone_from(&ed.text);
                            ed.set_ext(crate::apps::extension(&value));
                            *loc = dest;
                        }
                        self.refresh(&dir)?;
                        self.status = format!("Saved {value}");
                    } else if op == A::Rename {
                        let Some(i) = self.top() else { return Ok(()) };
                        let App::Files(b) = &self.wins[i].app else {
                            return Ok(());
                        };
                        let t = b.tab();
                        let dir = t.dir.clone();
                        let old = t
                            .item(t.focus)
                            .ok_or_else(|| anyhow::anyhow!("File no longer listed"))?
                            .loc
                            .clone();
                        let new = dir.join(&value)?;
                        if old != new {
                            self.store.rename(&old, &new)?;
                            for w in &mut self.wins {
                                if let App::Text(loc, e) = &mut w.app
                                    && *loc == old
                                {
                                    *loc = new.clone();
                                    if !e.readonly {
                                        e.set_ext(crate::apps::extension(&value))
                                    }
                                }
                            }
                            for loc in &mut self.clipboard {
                                if *loc == old {
                                    *loc = new.clone()
                                }
                            }
                            self.refresh_dir(&dir, Some((&old, &new)))?;
                        }
                    } else if op == A::Discard {
                        if value == "yes" {
                            self.action(A::Discard)?
                        }
                    } else {
                        let dir = self.dir();
                        let loc = dir.join(&value)?;
                        if op == A::File {
                            self.store.write(&loc, &[], true)?
                        } else {
                            self.store.mkdir(&loc)?
                        }
                        self.refresh(&dir)?;
                        if op == A::File {
                            self.open(loc, false)?
                        }
                    }
                    return Ok(());
                }
                Char('u') if ctrl => value.clear(),
                Char(c) if !ctrl => value.push(c),
                Backspace => {
                    value.pop();
                }
                _ => (),
            }
            self.prompt = Some((op, value));
            return Ok(());
        }
        if self.menu.take().is_some() && k.code == Esc {
            return Ok(());
        }
        if ctrl {
            match k.code {
                Char('q') => return self.action(A::Quit),
                Char('n') => return self.action(A::New),
                Char('w') => {
                    if let Some(i) = self.top()
                        && let App::Files(b) = &mut self.wins[i].app
                        && b.tabs.len() > 1
                    {
                        b.close_tab(b.current);
                        return Ok(());
                    }
                    return self.action(A::Close);
                }
                _ => (),
            }
        }
        if let F(n) = k.code {
            let op = match n {
                1 => A::Help,
                2 => A::New,
                3 => A::Shell,
                4 => A::Tile,
                5 => A::Refresh,
                6 => A::Settings,
                7 => A::Other,
                8 => A::Min,
                9 => A::Max,
                10 => A::Quit,
                _ => return Ok(()),
            };
            return self.action(op);
        }
        let Some(i) = self.top() else { return Ok(()) };
        let body = self.wins[i].body();
        match &mut self.wins[i].app {
            App::Terminal(sh) => sh.key(k)?,
            App::Text(loc, e) => {
                if ctrl && k.code == Char('e') {
                    self.prompt = Some((
                        A::SaveAs,
                        if e.readonly {
                            format!("{}.txt", loc.name())
                        } else {
                            String::new()
                        },
                    ));
                } else if ctrl && k.code == Char('s') {
                    ensure!(!e.readonly, "Read only · Ctrl+E exports text");
                    if e.text != e.saved {
                        ensure!(
                            self.store.read(loc, 2 << 20)? == e.saved.as_bytes(),
                            "File changed on disk · save cancelled"
                        );
                        ensure!(e.text.len() <= 2 << 20, "Editor limit is 2 MiB");
                        self.store.write(loc, e.text.as_bytes(), false)?;
                        e.saved.clone_from(&e.text);
                        self.status = "Saved".into();
                    }
                } else if k.code == Esc && e.tool.is_none() {
                    return self.action(A::Close);
                } else {
                    e.key(k, body.height, &mut self.clip, &mut self.status)?;
                }
            }
            App::Image(_, media) => {
                #[cfg(not(target_arch = "wasm32"))]
                if media.opening.is_some() {
                    return if k.code == Esc {
                        self.action(A::Close)
                    } else {
                        Ok(())
                    };
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(v) = &mut media.video {
                    return match k.code {
                        Char(' ') => v.toggle(),
                        Left => v.seek(v.position - 5.),
                        Right => v.seek(v.position + 5.),
                        Home => v.seek(0.),
                        Esc => self.action(A::Close),
                        _ => Ok(()),
                    };
                }
                let cell = self.picker.font_size();
                match k.code {
                    Char('+' | '=' | '-') => {
                        media
                            .zoom
                            .step(&media.img, body, cell, k.code != Char('-'), None)
                    }
                    Char('0') => media.zoom = Default::default(),
                    Left | Right | Up | Down => {
                        let (dx, dy) = match k.code {
                            Left => (-5, 0),
                            Right => (5, 0),
                            Up => (0, -3),
                            _ => (0, 3),
                        };
                        media.zoom.pan(&media.img, body, cell, dx, dy)
                    }
                    Esc => return self.action(A::Close),
                    _ => (),
                }
            }
            App::Settings => match k.code {
                Down | Right => self.theme = self.theme.next(),
                Up | Left => {
                    self.theme =
                        Theme::ALL[(self.theme as usize + Theme::ALL.len() - 1) % Theme::ALL.len()]
                }
                Enter | Esc => return self.action(A::Close),
                _ => (),
            },
            App::Properties(_, info) => match k.code {
                #[cfg(not(target_arch = "wasm32"))]
                Char('c') if ctrl => return self.copy_path(),
                Esc => return self.action(A::Close),
                Up => info.scroll = info.scroll.saturating_sub(1),
                Down => info.scroll += 1,
                _ => (),
            },
            App::Help(scroll) => match k.code {
                Esc | Enter => return self.action(A::Close),
                Up => *scroll = scroll.saturating_sub(1),
                Down => *scroll += 1,
                PageUp => *scroll = scroll.saturating_sub(body.height as usize - 2),
                PageDown => *scroll += body.height as usize - 2,
                _ => (),
            },
            App::About => {
                if k.code == Esc {
                    return self.action(A::Close);
                }
            }
            App::Files(b) => {
                if k.code == Tab {
                    b.current = (b.current + 1) % b.tabs.len();
                    return Ok(());
                }
                let t = b.active();
                if ctrl && k.code == Char('t') {
                    return self.action(A::Tab);
                }
                if ctrl && k.code == Char('f') {
                    t.start_find();
                    return Ok(());
                }
                if ctrl && k.code == Char('l') {
                    t.close_find(body);
                    self.address = Some(Address::new(t.dir.address()));
                    return Ok(());
                }
                if let Some(find) = &mut t.find {
                    if k.code == Esc {
                        t.close_find(body);
                        return Ok(());
                    }
                    if find.editing && !matches!(k.code, Up | Down | PageUp | PageDown | Enter) {
                        let changes = matches!(k.code, Backspace | Delete)
                            || matches!(k.code,Char(c) if !ctrl || c=='u');
                        find.field.edit(k);
                        if changes {
                            t.filter_names();
                        }
                        return Ok(());
                    }
                }
                let (cols, rows, _) = t.layout(body);
                if t.dir.is_pc() && matches!(k.code, Char(' ' | 'a')) {
                    return Ok(());
                }
                let step = if t.find.as_ref().is_some_and(|s| s.editing) {
                    1
                } else {
                    cols
                };
                let max = t.len().saturating_sub(1);
                let act = match (ctrl, k.code) {
                    (true, Char('c')) => A::Copy,
                    (true, Char('v')) => A::Paste,
                    (true, Char('a')) => {
                        t.selected = (0..t.len()).collect();
                        return Ok(());
                    }
                    (false, Char('g')) => A::Grid,
                    (false, Char('o')) => A::OpenWith,
                    (false, Char('r')) => A::Rename,
                    (false, Char('f')) if k.modifiers == Mod::NONE => A::File,
                    (false, Char('d')) if k.modifiers == Mod::NONE => A::Folder,
                    (_, Enter) => A::Open,
                    (_, Backspace) => A::Parent,
                    (_, Delete) => A::Delete,
                    (_, Char(' ')) => {
                        if t.len() != 0 && !t.selected.remove(&t.focus) {
                            t.selected.insert(t.focus);
                        }
                        return Ok(());
                    }
                    _ => {
                        t.focus = match k.code {
                            Up => t.focus.saturating_sub(step),
                            Down => t.focus + step,
                            Left => t.focus.saturating_sub(1),
                            Right => t.focus + 1,
                            Home => 0,
                            End => max,
                            PageUp => t.focus.saturating_sub(cols * rows),
                            PageDown => t.focus + cols * rows,
                            Esc => {
                                t.selected.clear();
                                return Ok(());
                            }
                            _ => return Ok(()),
                        }
                        .min(max);
                        t.reveal(body);
                        return Ok(());
                    }
                };
                return self.action(act);
            }
        }
        Ok(())
    }
    pub fn mouse(&mut self, m: MouseEvent) -> Result<()> {
        use crate::event::MouseButton::*;
        use Action as A;
        use MouseEventKind::*;
        if self.prompt.is_some() || self.area.width < 48 || self.area.height < 12 {
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.dialog.is_some() {
            return self.dialog_mouse(m);
        }
        let p = Position::new(m.column, m.row);
        self.pointer = p;
        if let Some(picker) = &mut self.tiling {
            let (rect, start) = picker.layout(self.area);
            let code = match m.kind {
                ScrollUp => crate::event::KeyCode::Up,
                ScrollDown => crate::event::KeyCode::Down,
                Down(Left) if rect.contains(p) => {
                    if p.y == rect.bottom() - 2 {
                        if p.x >= rect.right() - 12 {
                            crate::event::KeyCode::Enter
                        } else {
                            crate::event::KeyCode::Esc
                        }
                    } else if p.y > rect.y && p.y < rect.bottom() - 3 {
                        picker.cursor = start + (p.y - rect.y - 1) as usize;
                        crate::event::KeyCode::Char(' ')
                    } else {
                        return Ok(());
                    }
                }
                Down(_) => crate::event::KeyCode::Esc,
                _ => return Ok(()),
            };
            return self.key(KeyEvent::new(code, Mod::NONE));
        }
        if self.confirm_quit || self.deleting.is_some() {
            let (dialog, cancel, confirm) = confirmation_rects(self.area);
            if m.kind == Down(Left) {
                if confirm.contains(p) {
                    return self.confirm(true);
                }
                if cancel.contains(p) || !dialog.contains(p) {
                    return self.confirm(false);
                }
            }
            return Ok(());
        }
        if self.address.is_some() {
            if matches!(m.kind, Down(_)) {
                self.address = None
            } else {
                return Ok(());
            }
        }
        let a = self.desktop();
        if let Some(dialog) = &self.chooser {
            let rect = dialog.rect(self.area);
            match m.kind {
                ScrollDown | ScrollUp => {
                    return self.key(KeyEvent::new(
                        if m.kind == ScrollUp {
                            crate::event::KeyCode::Up
                        } else {
                            crate::event::KeyCode::Down
                        },
                        Mod::NONE,
                    ));
                }
                Down(Left) => {
                    let dialog = self.chooser.take().unwrap();
                    if rect.contains(p) && p.y > rect.y && p.y < rect.bottom() - 1 {
                        let idx = dialog.offset(rect.height) + (p.y - rect.y - 1) as usize;
                        return self.launch(dialog.loc, dialog.choices[idx].1);
                    }
                }
                _ => (),
            }
            return Ok(());
        }
        if let Some(menu) = &self.menu {
            if let Down(_) = m.kind {
                let op = menu
                    .rect
                    .contains(p)
                    .then(|| menu.actions[(p.y - menu.rect.y) as usize].1);
                self.menu = None;
                if let Some(op) = op {
                    return self.action(op);
                }
            }
            return Ok(());
        }
        if matches!(m.kind, Drag(Left) | Up(Left)) && self.drag.is_some() {
            let Some(i) = self.top() else { return Ok(()) };
            let w = &mut self.wins[i];
            let body = w.body();
            match self.drag.as_ref().unwrap() {
                crate::desk::Drag::Move(x, y) => {
                    w.rect.x = p.x.saturating_sub(*x);
                    w.rect.y = p.y.saturating_sub(*y);
                    w.rect = fit(w.rect, a)
                }
                crate::desk::Drag::Pan(start, zoom) => {
                    if let App::Image(_, m) = &mut w.app {
                        m.zoom = *zoom;
                        m.zoom.pan(
                            &m.img,
                            body,
                            self.picker.font_size(),
                            start.x as i32 - p.x as i32,
                            start.y as i32 - p.y as i32,
                        );
                    }
                }
                crate::desk::Drag::Text => {
                    if let App::Text(_, e) = &mut w.app {
                        e.point(p, body, true)
                    }
                }
                crate::desk::Drag::Resize => {
                    w.rect.width =
                        (p.x.saturating_sub(w.rect.x) + 1).clamp(32, a.right() - w.rect.x);
                    w.rect.height =
                        (p.y.saturating_sub(w.rect.y) + 1).clamp(10, a.bottom() - w.rect.y);
                }
                crate::desk::Drag::Select(start) => {
                    if let App::Files(b) = &mut w.app {
                        let t = b.active();
                        let area = selection(*start, p).intersection(body);
                        if *start != p {
                            self.last = None;
                            t.selected = t
                                .range(body)
                                .filter(|&i| {
                                    if t.grid {
                                        t.hits_content(i, body, area)
                                    } else {
                                        t.cell(i, body).intersects(area)
                                    }
                                })
                                .collect();
                        } else {
                            t.selected.clear();
                        }
                    }
                }
                crate::desk::Drag::Copy(start, files) if m.kind == Up(Left) && *start != p => {
                    let files = files.clone();
                    self.drag = None;
                    if let Some(j) = self.hit(p)
                        && let App::Files(b) = &self.wins[j].app
                    {
                        let t = b.tab();
                        let r = self.wins[j].body();
                        let dest = t
                            .range(r)
                            .find(|k| t.cell(*k, r).contains(p) && t.item(*k).unwrap().dir)
                            .map(|k| t.item(k).unwrap().loc.clone())
                            .unwrap_or_else(|| t.dir.clone());
                        ensure!(!dest.is_pc(), "Drop files onto a drive");
                        return self.copy(files, dest);
                    }
                    return Ok(());
                }
                _ => (),
            }
            if m.kind == Up(Left) {
                self.drag = None
            }
            return Ok(());
        }
        if m.kind == Down(Left) {
            self.drag = None;
            if p.y == 0 {
                for &(x, s, act) in BAR {
                    if p.x >= x && p.x < x + s.len() as u16 {
                        return self.action(act);
                    }
                }
                return Ok(());
            }
            if p.y == a.bottom() {
                let slot = (p.x / dock_width(self)) as usize;
                let Some(&i) = self.dock_order().get(slot) else {
                    return Ok(());
                };
                if self.dock_close_at(p) == Some(i) {
                    self.pointer = Position::default();
                    if self.wins[i].dirty() {
                        self.bring(i);
                        return self.action(A::Close);
                    }
                    self.wins.remove(i);
                } else {
                    self.bring(i)
                }
                return Ok(());
            }
        }
        if !matches!(m.kind, Down(_) | ScrollDown | ScrollUp) {
            return Ok(());
        }
        let Some(i) = self.hit(p) else {
            if m.kind == Down(Right) {
                self.context(ContextTarget::Desktop)
            }
            return Ok(());
        };
        if matches!(m.kind, ScrollUp | ScrollDown) {
            let r = self.wins[i].body();
            if let App::Image(_, media) = &mut self.wins[i].app
                && r.contains(p)
            {
                #[cfg(not(target_arch = "wasm32"))]
                if media.video.is_some() || media.opening.is_some() {
                    return Ok(());
                }
                media.zoom.step(
                    &media.img,
                    r,
                    self.picker.font_size(),
                    m.kind == ScrollUp,
                    Some(p),
                );
                return Ok(());
            }
            let scroll = match &mut self.wins[i].app {
                App::Properties(_, info) => Some(&mut info.scroll),
                App::Help(scroll) => Some(scroll),
                _ => None,
            };
            if let Some(scroll) = scroll {
                *scroll = if m.kind == ScrollUp {
                    scroll.saturating_sub(2)
                } else {
                    *scroll + 2
                };
                return Ok(());
            }
            if let App::Text(_, e) = &mut self.wins[i].app {
                e.wheel(m.kind == ScrollUp, r.height)
            }
            if let App::Files(b) = &mut self.wins[i].app {
                if p.y == r.y - 2 {
                    b.current = if m.kind == ScrollUp {
                        b.current.saturating_sub(1)
                    } else {
                        (b.current + 1).min(b.tabs.len() - 1)
                    };
                    return Ok(());
                }
                let t = b.active();
                let (cols, rows, _) = t.layout(r);
                let n = if t.grid || t.dir.is_pc() { cols } else { 3 };
                t.offset = if m.kind == ScrollUp {
                    t.offset.saturating_sub(n)
                } else {
                    (t.offset + n).min(t.len().div_ceil(cols).saturating_sub(rows) * cols)
                };
            }
            return Ok(());
        }
        self.bring(i);
        let w = self.wins.last_mut().unwrap();
        let double = self.last.is_some_and(|(id, pos, t)| {
            id == w.id && pos == p && t.elapsed() < Duration::from_millis(420)
        });
        self.last = if double {
            None
        } else {
            Some((w.id, p, ClickTime::now()))
        };
        let r = w.rect;
        let body = w.body();
        let x = p.x - r.x;
        let y = p.y - r.y;
        if m.kind == Down(Left) {
            if w.app.fixed_size().is_some() {
                if w.close_button().contains(p) {
                    return self.action(A::Close);
                }
                if y == 0 {
                    self.drag = Some(crate::desk::Drag::Move(x, y))
                }
                if !body.contains(p) {
                    return Ok(());
                }
            } else if y == 0 {
                if (1..10).contains(&x) {
                    return self.action([A::Close, A::Min, A::Max][((x - 1) / 3) as usize]);
                }
                if double {
                    return self.action(A::Max);
                }
                if w.restore.is_none() {
                    self.drag = Some(crate::desk::Drag::Move(x, y))
                }
                return Ok(());
            }
            if p.y == r.bottom() - 1 && x >= r.width - 3 && w.restore.is_none() {
                self.drag = Some(crate::desk::Drag::Resize);
                return Ok(());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(w.app, App::Properties(..))
            && m.kind == Down(Left)
            && Rect::new(body.right() - 17, body.bottom() - 1, 16, 1).contains(p)
        {
            return self.copy_path();
        }
        if let App::Image(_, media) = &mut w.app
            && m.kind == Down(Left)
        {
            #[cfg(not(target_arch = "wasm32"))]
            if media.opening.is_some() {
                return Ok(());
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(v) = &mut media.video {
                let (bar, _, _) = v.timeline(body);
                if p.y == bar.y && p.x < body.x + 4 {
                    return v.toggle();
                }
                if bar.contains(p)
                    && let Some(duration) = v.duration
                {
                    return v.seek(
                        duration * (p.x - bar.x) as f64 / bar.width.saturating_sub(1).max(1) as f64,
                    );
                }
                return Ok(());
            }
            if p.y == r.bottom() - 1 {
                match x {
                    2..=7 => {
                        media
                            .zoom
                            .step(&media.img, body, self.picker.font_size(), x >= 5, None)
                    }
                    8..=12 => media.zoom = Default::default(),
                    _ => (),
                }
            } else if body.contains(p) && media.zoom.percent() > 100 {
                self.drag = Some(crate::desk::Drag::Pan(p, media.zoom))
            }
            return Ok(());
        }
        if matches!(w.app, App::Settings) && body.contains(p) && m.kind == Down(Left) {
            if p.y > body.y
                && let Some(theme) = Theme::ALL.get((p.y - body.y - 1) as usize)
            {
                self.theme = *theme;
            }
            return Ok(());
        }
        if let App::Text(_, e) = &mut w.app
            && body.contains(p)
            && m.kind == Down(Left)
        {
            if p.y == body.bottom() - 1 {
                e.click_status((p.x - body.x) as usize, body.width as usize);
                return Ok(());
            }
            e.point(p, body, m.modifiers.contains(Mod::SHIFT));
            self.drag = Some(crate::desk::Drag::Text);
            return Ok(());
        }
        let mut target = ContextTarget::Desktop;
        if let App::Files(b) = &mut w.app {
            target = ContextTarget::Background;
            if y == 1 && x > 0 && matches!(m.kind,Down(button) if button!=Right) {
                let tabs = TabStrip::new(b, r);
                self.last = None;
                if p.x < tabs.plus {
                    let idx = tabs.first + ((x - 1) / tabs.width) as usize;
                    if m.kind != Down(Left) || (x - 1) % tabs.width >= tabs.width - 3 {
                        if b.tabs.len() == 1 {
                            return self.action(A::Close);
                        }
                        b.close_tab(idx)
                    } else {
                        b.current = idx
                    }
                } else if p.x < tabs.plus + 3 && m.kind == Down(Left) {
                    return self.action(A::Tab);
                }
                return Ok(());
            }
            if y == 2 && m.kind == Down(Left) {
                #[cfg(windows)]
                if !b.tab().dir.remote && (4..7).contains(&x) {
                    return self.navigate(crate::fs::Location::computer());
                }
                if x < 6 {
                    return self.action(A::Parent);
                }
                let bar = FileBar::new(r, b.tab());
                if bar.view.contains(p) {
                    let op = if b.tab().dir.is_pc() {
                        A::Refresh
                    } else {
                        A::Grid
                    };
                    return self.action(op);
                }
                let t = b.active();
                if bar.sort.contains(p) {
                    let actions = [
                        ("A-Z", SortBy::Name),
                        ("Z-A", SortBy::Descending),
                        ("Created", SortBy::Created),
                        ("Modified", SortBy::Modified),
                    ]
                    .into_iter()
                    .map(|(label, sort)| (label, A::Sort(sort)))
                    .collect();
                    self.menu = Some(Menu {
                        rect: Rect::new(bar.sort.x.min(r.right() - 15), r.y + 3, 14, 4),
                        actions,
                    });
                    return Ok(());
                }
                if let Some(find) = &mut t.find {
                    if bar.find.contains(p) {
                        t.close_find(body);
                    } else {
                        find.editing = true;
                    }
                } else if bar.find.contains(p) {
                    t.start_find();
                } else {
                    self.address = Some(Address::new(t.dir.address()));
                }
                return Ok(());
            }
            if body.contains(p) {
                let t = b.active();
                if let Some(find) = &mut t.find {
                    find.editing = false;
                }
                let idx = t.range(body).find(|i| t.cell(*i, body).contains(p));
                let multi = m.modifiers.intersects(Mod::CONTROL | Mod::SHIFT);
                if t.dir.is_pc() {
                    if let Some(idx) = idx {
                        t.focus = idx;
                        if m.kind == Down(Left) && double {
                            return self.action(A::Open);
                        }
                    }
                    if m.kind == Down(Right) {
                        self.context(ContextTarget::Drives(idx.is_some()));
                    }
                    return Ok(());
                }
                if let Some(idx) = idx {
                    t.focus = idx;
                    if m.kind == Down(Right) {
                        if !t.selected.contains(&idx) {
                            t.selected.clear()
                        }
                        target = if t.selected.len() > 1 {
                            ContextTarget::Multiple(
                                t.selected.iter().all(|i| !t.item(*i).unwrap().dir),
                            )
                        } else if t.item(idx).unwrap().dir {
                            ContextTarget::Folder
                        } else {
                            ContextTarget::File
                        };
                    } else if m.kind == Down(Left) {
                        if m.modifiers.contains(Mod::SHIFT)
                            || (!multi && !t.hits_content(idx, body, Rect::new(p.x, p.y, 1, 1)))
                        {
                            t.selected.clear();
                            self.drag = Some(crate::desk::Drag::Select(p));
                            return Ok(());
                        }
                        if multi {
                            if !t.selected.remove(&idx) {
                                t.selected.insert(idx);
                            }
                        } else if !t.selected.contains(&idx) {
                            t.selected.clear()
                        }
                        if double && !multi {
                            return self.action(A::Open);
                        }
                        self.drag = Some(crate::desk::Drag::Copy(p, t.files()))
                    }
                } else if m.kind == Down(Left) {
                    t.selected.clear();
                    self.drag = Some(crate::desk::Drag::Select(p))
                }
            }
        }
        if m.kind == Down(Right) {
            self.context(target)
        }
        Ok(())
    }
    fn hit(&self, p: Position) -> Option<usize> {
        self.wins
            .iter()
            .rposition(|w| !w.hidden && w.rect.contains(p))
    }
    fn context(&mut self, target: ContextTarget) {
        use Action::*;
        let actions = match target {
            ContextTarget::Drives(true) => vec![("Open", Open), ("Refresh", Refresh)],
            ContextTarget::Drives(false) => vec![("Refresh", Refresh)],
            ContextTarget::File => vec![
                ("Open", Open),
                ("Open with…", OpenWith),
                ("Copy", Copy),
                ("Rename", Rename),
                ("Delete", Delete),
                ("Properties", Properties),
            ],
            ContextTarget::Folder => vec![
                ("Open", Open),
                ("Delete", Delete),
                ("Properties", Properties),
            ],
            ContextTarget::Multiple(true) => vec![("Copy", Copy), ("Delete", Delete)],
            ContextTarget::Multiple(false) => vec![("Delete", Delete)],
            ContextTarget::Background => vec![
                ("New file", File),
                ("New folder", Folder),
                ("Paste here", Paste),
                ("Refresh", Refresh),
                ("Shell", Shell),
            ],
            ContextTarget::Desktop => {
                vec![("New window", New), ("Shell", Shell), ("Tile", ChooseTiles)]
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let actions = {
            let mut actions = actions;
            if matches!(
                target,
                ContextTarget::File | ContextTarget::Folder | ContextTarget::Multiple(_)
            ) && let Some(i) = self.top()
                && let App::Files(b) = &self.wins[i].app
            {
                let tab = b.tab();
                let mut at = actions
                    .iter()
                    .position(|(_, action)| *action == Delete)
                    .unwrap();
                if tab.dir.remote
                    && matches!(target, ContextTarget::File | ContextTarget::Multiple(true))
                {
                    actions.insert(at, ("Send to my PC", Download));
                    at += 1;
                }
                actions.insert(at, ("Compress to…", Compress));
                if matches!(target, ContextTarget::File)
                    && tab
                        .item(tab.focus)
                        .is_some_and(|e| crate::archive::supported(&e.name))
                {
                    actions.insert(at + 1, ("Extract to…", Extract));
                }
            }
            actions
        };
        let h = actions.len() as u16;
        self.menu = Some(Menu {
            rect: Rect::new(
                self.pointer.x.min(self.area.width - 18),
                self.pointer.y.min(self.area.height - h),
                18,
                h,
            ),
            actions,
        })
    }
}

enum ContextTarget {
    Drives(bool),
    Desktop,
    Background,
    File,
    Folder,
    Multiple(bool),
}
