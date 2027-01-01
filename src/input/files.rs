use super::*;
use crate::apps::files::{FileBar, FileSearch, TabStrip};
impl crate::desk::Tab {
    // A cell fills the row or tile. Only its contents should start a file drag.
    pub(super) fn hits_content(&self, index: usize, body: Rect, area: Rect) -> bool {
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
impl Browser {
    pub(super) fn key(&mut self, k: KeyEvent, body: Rect) -> Option<Command> {
        use crate::event::KeyCode::*;
        use Action as A;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        if k.code == Tab {
            self.current = (self.current + 1) % self.tabs.len();
            return None;
        }
        let t = self.active();
        if ctrl && k.code == Char('t') {
            return Some(Command::Action(A::Tab));
        }
        if ctrl && k.code == Char('f') {
            t.start_find();
            return None;
        }
        if ctrl && k.code == Char('l') {
            t.close_find(body);
            return Some(Command::Address(t.dir.address()));
        }
        if let Some(find) = &mut t.find {
            if k.code == Esc {
                t.close_find(body);
                return None;
            }
            if find.editing && !matches!(k.code, Up | Down | PageUp | PageDown | Enter) {
                let changes = matches!(k.code, Backspace | Delete)
                    || matches!(k.code,Char(c) if !ctrl || c=='u');
                find.field.edit(k);
                if changes {
                    t.filter_names();
                }
                return None;
            }
        }
        let (cols, rows, _) = t.layout(body);
        if t.dir.is_pc() && matches!(k.code, Char(' ' | 'a')) {
            return None;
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
                return None;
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
                return None;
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
                        return None;
                    }
                    _ => return None,
                }
                .min(max);
                t.reveal(body);
                return None;
            }
        };
        Some(Command::Action(act))
    }
}
impl Desk {
    pub(super) fn file_click(&mut self, m: MouseEvent, p: Position, double: bool) -> Result<()> {
        use crate::event::MouseButton::*;
        use Action as A;
        use MouseEventKind::*;
        let w = self.wm.wins.last_mut().unwrap();
        let r = w.rect;
        let body = w.body();
        let x = p.x - r.x;
        let y = p.y - r.y;
        let mut target = ContextTarget::Desktop;
        if let App::Files(b) = &mut w.app {
            target = ContextTarget::Background;
            if y == 1 && x > 0 && matches!(m.kind,Down(button) if button!=Right) {
                let tabs = TabStrip::new(b, r);
                self.interaction.last = None;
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
                    self.overlay = Overlay::Menu(Menu {
                        desktop: false,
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
                    self.overlay = Overlay::Address(Address::new(t.dir.address()));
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
                            self.interaction.drag = Some(crate::desk::Drag::Select(p));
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
                        self.interaction.drag = Some(crate::desk::Drag::Copy(p, t.files()))
                    }
                } else if m.kind == Down(Left) {
                    t.selected.clear();
                    self.interaction.drag = Some(crate::desk::Drag::Select(p))
                }
            }
        }
        if m.kind == Down(Right) {
            self.context(target)
        }
        Ok(())
    }
    pub(super) fn context(&mut self, target: ContextTarget) {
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
                #[cfg(not(target_arch = "wasm32"))]
                ("Copy", Copy),
                ("Delete", Delete),
                ("Properties", Properties),
            ],
            ContextTarget::Multiple(true) => vec![("Copy", Copy), ("Delete", Delete)],
            ContextTarget::Multiple(false) => vec![
                #[cfg(not(target_arch = "wasm32"))]
                ("Copy", Copy),
                ("Delete", Delete),
            ],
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
            ) && let Some(i) = self.wm.top()
                && let App::Files(b) = &self.wm.wins[i].app
            {
                let tab = b.tab();
                let mut at = actions
                    .iter()
                    .position(|(_, action)| *action == Delete)
                    .unwrap();
                if tab.dir.remote {
                    actions.insert(at, ("Send to my PC", Download));
                    at += 1;
                }
                actions.insert(at, ("Compress to…", Compress));
                if matches!(target, ContextTarget::File) && tab.can_extract() {
                    actions.insert(at + 1, ("Extract to…", Extract));
                }
            }
            actions
        };
        let h = actions.len() as u16;
        self.overlay = Overlay::Menu(Menu {
            desktop: false,
            rect: Rect::new(
                self.interaction.pointer.x.min(self.wm.area.width - 18),
                self.interaction.pointer.y.min(self.wm.area.height - h),
                18,
                h,
            ),
            actions,
        })
    }
}

pub(super) enum ContextTarget {
    Drives(bool),
    Desktop,
    Background,
    File,
    Folder,
    Multiple(bool),
}
