use super::*;
impl Desk {
    pub(super) fn draw_overlays(&self, f: &mut Frame, hover: Option<usize>) {
        let a = f.area();
        let bottom = a.bottom() - 1;
        let p = self.apps.theme.palette();
        let top = self.wm.top();
        let border = self.border();
        if let Some(Drag::Select(start)) = self.interaction.drag
            && start != self.interaction.pointer
            && let Some(i) = top
        {
            let r = selection(start, self.interaction.pointer).intersection(self.wm.wins[i].body());
            f.render_widget(
                Block::bordered().border_style(Style::default().fg(p.accent)),
                r,
            )
        }

        self.draw_menu(f, top);
        self.draw_tiles(f, a, border);
        self.draw_confirmation(f, a, border);
        self.draw_prompt(f, a, border);
        #[cfg(not(target_arch = "wasm32"))]
        if let Overlay::Dialog(form) = &self.overlay {
            form.draw(self, f)
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.draw_quick(f);
        let status = self.status.as_str();
        #[cfg(not(target_arch = "wasm32"))]
        let combined;
        #[cfg(not(target_arch = "wasm32"))]
        let status = match (status, self.files.hint()) {
            (s, "") => s,
            ("", hint) => hint,
            (s, hint) => {
                combined = format!("{hint} · {s}");
                &combined
            }
        };
        if !status.is_empty() && hover.is_none() {
            let width = (status.width() + 2).min(a.width as usize) as u16;
            text(
                f,
                a.width - width,
                bottom,
                width,
                &format!(" {status} "),
                p.gold,
                p.bar,
            )
        }
    }
    fn draw_menu(&self, f: &mut Frame, top: Option<usize>) {
        let p = self.apps.theme.palette();
        if let Overlay::Menu(m) = &self.overlay {
            paint(f, m.rect, p.bar);
            for (i, (s, action)) in m.actions.iter().enumerate() {
                let bg = if self.interaction.menu_row == i {
                    p.sel
                } else {
                    p.bar
                };
                paint(
                    f,
                    Rect::new(m.rect.x, m.rect.y + i as u16, m.rect.width, 1),
                    bg,
                );
                #[cfg(not(target_arch = "wasm32"))]
                if m.desktop
                    && let Some(key) = self.apps.settings.prefs.key(*action)
                {
                    text(
                        f,
                        m.rect.right() - 5,
                        m.rect.y + i as u16,
                        4,
                        &format!("F{key}"),
                        p.dim,
                        bg,
                    );
                }
                if let Action::Sort(order) = action
                    && let Some(iwin) = top
                    && let App::Files(b) = &self.wm.wins[iwin].app
                    && b.tab().sort == *order
                {
                    text(
                        f,
                        m.rect.right() - 3,
                        m.rect.y + i as u16,
                        1,
                        "✓",
                        p.accent,
                        p.bar,
                    );
                }
                text(
                    f,
                    m.rect.x + 1,
                    m.rect.y + i as u16,
                    m.rect.width - 2,
                    s,
                    if matches!(*action, Action::Delete | Action::ConfirmQuit) {
                        p.hot
                    } else {
                        p.ink
                    },
                    bg,
                )
            }
        }
    }
    fn draw_tiles(&self, f: &mut Frame, a: Rect, border: BorderType) {
        let p = self.apps.theme.palette();
        if let Overlay::Tiles(picker) = &self.overlay {
            let (r, start) = picker.layout(a);
            panel(
                f,
                r,
                &format!(" Tile windows   {}/4 ", picker.selected.len()),
                p.accent,
                p.bar,
                border,
            );
            for (i, id) in picker
                .ids
                .iter()
                .enumerate()
                .skip(start)
                .take((r.height - 4) as usize)
            {
                let w = self.wm.wins.iter().find(|w| w.id == *id).unwrap();
                let checked = picker.selected.contains(id);
                let bg = if i == picker.cursor { p.sel } else { p.bar };
                let y = r.y + 1 + (i - start) as u16;
                paint(f, Rect::new(r.x + 1, y, r.width - 2, 1), bg);
                text(
                    f,
                    r.x + 2,
                    y,
                    4,
                    if checked { "[×]" } else { "[ ]" },
                    if checked { p.accent } else { p.dim },
                    bg,
                );
                text(f, r.x + 6, y, r.width - 8, &w.title(), p.ink, bg);
            }
            text(
                f,
                r.x + 2,
                r.bottom() - 3,
                r.width - 4,
                &format!(
                    "Space  Select 2–4       {}/{}",
                    picker.cursor + 1,
                    picker.ids.len()
                ),
                p.dim,
                p.bar,
            );
            text(f, r.x + 2, r.bottom() - 2, 12, " Cancel Esc ", p.ink, p.sel);
            text(
                f,
                r.right() - 12,
                r.bottom() - 2,
                10,
                "  Apply   ",
                p.base,
                if picker.selected.len() >= 2 {
                    p.accent
                } else {
                    p.dim
                },
            );
        }
    }
    fn draw_confirmation(&self, f: &mut Frame, a: Rect, border: BorderType) {
        let p = self.apps.theme.palette();
        if matches!(self.overlay, Overlay::Quit) || matches!(self.overlay, Overlay::Delete(_)) {
            let (r, cancel, confirm) = confirmation_rects(a);
            panel(
                f,
                r,
                if matches!(self.overlay, Overlay::Quit) {
                    " Quit "
                } else {
                    " Delete "
                },
                p.hot,
                p.bar,
                border,
            );
            if let Overlay::Delete(req) = &self.overlay {
                let question = if req.folder.remote {
                    "Permanently delete from SFTP?"
                } else if cfg!(target_arch = "wasm32") {
                    "Remove from demo files?"
                } else {
                    "Move to Trash?"
                };
                let target = if req.targets.len() == 1 {
                    req.targets[0].name()
                } else {
                    format!("{} items in {}", req.targets.len(), req.folder.display())
                };
                text(f, r.x + 2, r.y + 1, r.width - 4, question, p.ink, p.bar);
                text(
                    f,
                    r.x + 2,
                    r.y + 2,
                    r.width - 4,
                    &icons::label(&target, (r.width - 4) as usize),
                    p.accent,
                    p.bar,
                );
            } else {
                text(
                    f,
                    r.x + 2,
                    r.y + 1,
                    r.width - 4,
                    "Quit TerminalDesktop?",
                    p.ink,
                    p.bar,
                );
                text(
                    f,
                    r.x + 2,
                    r.y + 2,
                    r.width - 4,
                    "All windows and shells will close.",
                    p.dim,
                    p.bar,
                );
            }
            text(
                f,
                cancel.x,
                cancel.y,
                cancel.width,
                " Cancel N ",
                p.ink,
                p.sel,
            );
            text(
                f,
                confirm.x,
                confirm.y,
                confirm.width,
                if matches!(self.overlay, Overlay::Quit) {
                    "  Quit Y  "
                } else {
                    " Delete Y "
                },
                p.panel,
                p.hot,
            );
        }
    }
    fn draw_prompt(&self, f: &mut Frame, a: Rect, border: BorderType) {
        let p = self.apps.theme.palette();
        if let Overlay::Chooser(chooser) = &self.overlay {
            let r = chooser.rect(a);
            panel(f, r, " Open with ", p.accent, p.bar, border);
            let start = chooser.offset(r.height);
            for (i, (name, _)) in chooser
                .choices
                .iter()
                .enumerate()
                .skip(start)
                .take((r.height - 2) as usize)
            {
                let selected = i == chooser.index;
                text(
                    f,
                    r.x + 1,
                    r.y + 1 + (i - start) as u16,
                    r.width - 2,
                    &format!(" {name:<39}"),
                    if selected { p.panel } else { p.ink },
                    if selected { p.accent } else { p.bar },
                )
            }
        }
        if let Overlay::Prompt((op, value)) = &self.overlay {
            let r = Rect::new((a.width - 42) / 2, a.height / 2 - 2, 42, 5);
            panel(f, r, "", p.accent, p.bar, border);
            text(
                f,
                r.x + 2,
                r.y + 1,
                38,
                match op {
                    Prompt::Discard(_) => "Discard changes? Type yes to confirm",
                    Prompt::Create { file: true, .. } => "New file",
                    Prompt::Rename(_) => "Rename · Ctrl+U clears",
                    Prompt::SaveAs(_) => "Save a new file · Ctrl+U clears",
                    Prompt::Create { file: false, .. } => "New folder",
                },
                p.ink,
                p.bar,
            );
            text(
                f,
                r.x + 2,
                r.y + 3,
                38,
                &format!("> {value}█"),
                p.accent,
                p.bar,
            )
        }
    }
}
