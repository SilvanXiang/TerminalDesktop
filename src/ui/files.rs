use super::*;
impl View<'_> {
    pub(super) fn browser(
        &mut self,
        f: &mut Frame,
        b: &crate::desk::Browser,
        jobs: &mut Vec<crate::fs::Location>,
    ) {
        self.toolbar(f, b);
        self.entries(f, b.tab(), jobs);
        self.summary(f, b.tab());
    }
    fn toolbar(&self, f: &mut Frame, b: &Browser) {
        let (r, body, active, y) = (self.rect, self.body, self.active, self.rect.y);
        let p = self.apps.theme.palette();
        let tabs = TabStrip::new(b, r);
        paint(f, Rect::new(body.x, y + 1, body.width, 1), p.bar);
        for k in 0..tabs.count {
            let i = tabs.first + k;
            let x = body.x + k as u16 * tabs.width;
            let selected = b.current == i;
            let bg = if selected { p.panel } else { p.bar };
            let fg = if selected { p.accent } else { p.dim };
            let name = icons::label(&b.tabs[i].dir.name(), (tabs.width - 4) as usize);
            paint(f, Rect::new(x, y + 1, tabs.width, 1), bg);
            text(f, x + 1, y + 1, tabs.width - 4, &name, fg, bg);
            text(f, x + tabs.width - 3, y + 1, 3, " × ", p.dim, bg);
        }
        text(f, tabs.plus, y + 1, 3, " + ", p.accent, p.bar);
        let t = b.tab();
        let parent = if cfg!(windows) && !t.dir.remote {
            if t.dir.is_pc() { "   PC " } else { " ↑ PC " }
        } else {
            " ↑  │ "
        };
        text(f, body.x, y + 2, 6, parent, p.accent, p.panel);
        let path = t.dir.display();
        let bar = FileBar::new(r, t);
        let width = bar.find.x - body.x - 6;
        let path = if path.width() > width as usize {
            let mut tail = String::new();
            for c in path.chars().rev() {
                if tail.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
                    >= width as usize
                {
                    break;
                }
                tail.insert(0, c)
            }
            format!("…{tail}")
        } else {
            path
        };
        let x = body.x + 6;
        let field = if let Some(find) = &t.find {
            Some((&find.field, active && find.editing))
        } else {
            match self.overlay {
                Overlay::Address(field) if active => Some((field, true)),
                _ => None,
            }
        };
        if let Some((field, editing)) = field {
            let (shown, col, selected) = field.visible(width as usize);
            paint(f, Rect::new(x, y + 2, width, 1), p.bar);
            let (fg, bg) = if selected && editing {
                (p.panel, p.accent)
            } else {
                (p.ink, p.bar)
            };
            text(f, x, y + 2, width, shown, fg, bg);
            if t.find.is_some() && shown.is_empty() && col == 0 {
                text(f, x + 1, y + 2, width - 1, "Find by name", p.dim, p.bar);
            }
            if editing && !self.blocked {
                f.set_cursor_position((x + col, y + 2))
            }
        } else {
            text(f, x, y + 2, width, &path, p.dim, p.panel)
        }
        for (button, label) in [
            (bar.find, bar.find_label),
            (bar.sort, bar.sort_label),
            (bar.view, bar.view_label),
        ] {
            text(
                f,
                button.x,
                button.y,
                button.width,
                label,
                p.accent,
                p.panel,
            );
        }
    }
    fn entries(&mut self, f: &mut Frame, t: &Tab, jobs: &mut Vec<crate::fs::Location>) {
        let (body, over) = (self.body, self.over);
        let p = self.apps.theme.palette();
        if t.len() == 0 {
            middle(
                f,
                body,
                body.y + body.height / 2,
                if t.loading.is_some() {
                    "Loading…"
                } else if t.find.is_some() {
                    "No matches"
                } else {
                    "Empty folder"
                },
                p.dim,
                p.panel,
            )
        }
        for k in t.range(body) {
            let c = t.cell(k, body);
            let entry = t.item(k).unwrap();
            let selected = t.selected.contains(&k);
            let bg = if selected {
                p.sel
            } else if k == t.focus {
                p.bar
            } else {
                p.panel
            };
            paint(f, c, bg);
            #[cfg(windows)]
            if t.dir.is_pc() {
                let x = c.x + 2;
                let width = c.width - 4;
                let fg = if k == t.focus { p.accent } else { p.ink };
                text(
                    f,
                    x,
                    c.y + 1,
                    width,
                    &icons::label(&entry.name, width as usize),
                    fg,
                    bg,
                );
                if let Some(free) = entry.free
                    && entry.size > 0
                {
                    let used = entry.size.saturating_sub(free);
                    let filled = (used as f64 / entry.size as f64 * width as f64).round() as u16;
                    let color = if free < entry.size / 10 {
                        p.hot
                    } else {
                        p.accent
                    };
                    let bar = "━".repeat(width as usize);
                    text(f, x, c.y + 2, width, &bar, p.dim, bg);
                    text(f, x, c.y + 2, filled, &bar, color, bg);
                    text(
                        f,
                        x,
                        c.y + 3,
                        width,
                        &format!("{} free of {}", size(free), size(entry.size)),
                        p.ink,
                        bg,
                    );
                } else {
                    text(f, x, c.y + 3, width, "Space unavailable", p.dim, bg);
                }
                continue;
            }
            let img = photo(&entry.name);
            let (icon, color) = if entry.dir {
                ("▰", p.gold)
            } else if img {
                ("▧", p.accent)
            } else {
                ("≡", p.dim)
            };
            if t.grid {
                let mut shown = false;
                if img && !entry.loc.remote && entry.size <= 8 << 20 {
                    #[cfg(not(target_arch = "wasm32"))]
                    if jobs.len() < 192 {
                        jobs.push(entry.loc.clone());
                    }
                    if let Some(Some(thumb)) = self.render.thumbs.get_mut(&entry.loc) {
                        shown = thumb
                            .draw(
                                f,
                                Rect::new(c.x + 1, c.y, c.width - 2, 4),
                                &self.render.picker,
                                over,
                                &mut self.render.pixels,
                            )
                            .is_ok();
                    }
                    #[cfg(target_arch = "wasm32")]
                    if !self.render.thumbs.contains_key(&entry.loc) {
                        jobs.push(entry.loc.clone())
                    }
                }
                if !shown {
                    icons::draw(f, c, entry, p, bg);
                }
                let label = icons::label(&entry.name, (c.width - 2) as usize);
                middle(
                    f,
                    c,
                    c.y + 4,
                    &label,
                    if k == t.focus { p.accent } else { p.ink },
                    bg,
                );
                if selected {
                    text(f, c.x + 1, c.y, 1, "✓", p.accent, bg);
                }
            } else {
                text(
                    f,
                    c.x,
                    c.y,
                    2,
                    if selected {
                        " ✓"
                    } else if k == t.focus {
                        " ›"
                    } else {
                        "  "
                    },
                    p.accent,
                    bg,
                );
                text(f, c.x + 3, c.y, 2, icon, color, bg);
                text(f, c.x + 6, c.y, c.width - 18, &entry.name, p.ink, bg);
                let value = if entry.dir {
                    "folder".into()
                } else {
                    size(entry.size)
                };
                text(
                    f,
                    c.right() - 11,
                    c.y,
                    10,
                    &format!("{value:>10}"),
                    p.dim,
                    bg,
                )
            }
        }
    }
    fn summary(&self, f: &mut Frame, t: &Tab) {
        let r = self.rect;
        let p = self.apps.theme.palette();
        let mut summary = if t.loading.is_some() {
            " Loading… ".into()
        } else if t.find.is_some() {
            let noun = if t.len() == 1 { "match" } else { "matches" };
            let mut label = format!(" {} {noun}  ·  Esc clear ", t.len());
            if r.width >= 56 {
                label.push_str(" ↑↓ select  Enter open ");
            }
            label
        } else if t.dir.is_pc() {
            format!(" Devices and drives ({}) ", t.len())
        } else {
            format!(" {} items  ·  {} marked ", t.len(), t.selected.len())
        };
        if t.grid
            && !t.dir.is_pc()
            && t.find.is_none()
            && let Some(item) = t.item(t.focus)
        {
            let limit = (r.width - 6) as usize;
            let avail = limit.saturating_sub(summary.width() + 3);
            if avail < 16 {
                summary = format!(" {} ", icons::label(&item.name, limit - 2))
            } else {
                summary.push_str(&format!("· {} ", icons::label(&item.name, avail)))
            }
        }
        text(
            f,
            r.x + 2,
            r.bottom() - 1,
            r.width - 6,
            &summary,
            p.dim,
            p.panel,
        )
    }
}
