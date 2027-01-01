use super::*;
impl Desk {
    fn confirm(&mut self, yes: bool) -> Result<()> {
        if matches!(self.overlay, Overlay::Quit) {
            self.overlay = Overlay::None;
            if yes {
                self.action(Action::Quit)?;
            }
            Ok(())
        } else {
            self.finish_delete(yes)
        }
    }
    pub(super) fn overlay_key(&mut self, k: KeyEvent) -> Result<()> {
        use crate::event::KeyCode::*;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        match &mut self.overlay {
            Overlay::Tiles(picker) => match k.code {
                Esc => self.overlay = Overlay::None,
                Up => picker.cursor = picker.cursor.saturating_sub(1),
                Down => picker.cursor = (picker.cursor + 1).min(picker.ids.len() - 1),
                Char(' ') => picker.toggle(),
                Enter if picker.selected.len() >= 2 => {
                    self.wm.tile(&picker.selected)?;
                    self.overlay = Overlay::None;
                }
                _ => (),
            },
            Overlay::Quit | Overlay::Delete(_) => match k.code {
                Esc | Char('n' | 'N') | Enter => return self.confirm(false),
                Char('y' | 'Y') if !ctrl => return self.confirm(true),
                _ => (),
            },
            Overlay::Address(field) => match k.code {
                Esc => self.overlay = Overlay::None,
                Enter => {
                    let input = field.text.clone();
                    self.navigate_address(input)?;
                    self.overlay = Overlay::None;
                }
                _ => field.edit(k),
            },
            Overlay::Chooser(dialog) => match k.code {
                Esc => self.overlay = Overlay::None,
                Up => dialog.index = dialog.index.saturating_sub(1),
                Down => dialog.index = (dialog.index + 1).min(dialog.choices.len() - 1),
                Enter => {
                    let (loc, handler) = (dialog.loc.clone(), dialog.choices[dialog.index].1);
                    self.overlay = Overlay::None;
                    return self.launch(loc, handler);
                }
                _ => (),
            },
            Overlay::Prompt((op, value)) => match k.code {
                Esc => self.overlay = Overlay::None,
                Enter => {
                    let submit = Command::Submit(op.clone(), std::mem::take(value));
                    self.overlay = Overlay::None;
                    return self.command(submit);
                }
                Char('u') if ctrl => value.clear(),
                Char(c) if !ctrl => value.push(c),
                Backspace => {
                    value.pop();
                }
                _ => (),
            },
            Overlay::Menu(menu) => {
                let len = menu.actions.len();
                self.interaction.menu_row = self.interaction.menu_row.min(len - 1);
                match k.code {
                    Up => self.interaction.menu_row = (self.interaction.menu_row + len - 1) % len,
                    Down | Tab => self.interaction.menu_row = (self.interaction.menu_row + 1) % len,
                    Enter => {
                        let op = menu.actions[self.interaction.menu_row].1;
                        return self.action(op);
                    }
                    _ => {
                        self.overlay = Overlay::None;
                        self.interaction.menu_row = 0
                    }
                }
            }
            Overlay::None => return self.bar_key(k),
            #[cfg(not(target_arch = "wasm32"))]
            Overlay::Dialog(_) => return self.dialog_key(k),
            #[cfg(not(target_arch = "wasm32"))]
            Overlay::Quick(_) => return self.quick_key(k),
        }
        Ok(())
    }
    fn bar_key(&mut self, k: KeyEvent) -> Result<()> {
        use crate::event::KeyCode::*;
        if let Some((dock, index)) = self.interaction.bar_focus {
            let len = if dock { self.wm.wins.len() } else { BAR.len() };
            let i = index.min(len.saturating_sub(1));
            self.interaction.bar_focus = match k.code {
                Esc => None,
                #[cfg(not(target_arch = "wasm32"))]
                BackTab if !self.wm.wins.is_empty() => Some((!dock, 0)),
                Tab if !self.wm.wins.is_empty() => Some((!dock, 0)),
                Right | Down if len > 0 => Some((dock, (i + 1) % len)),
                Left | Up if len > 0 => Some((dock, (i + len - 1) % len)),
                Enter if len > 0 => {
                    self.interaction.bar_focus = None;
                    if dock {
                        self.wm.bring(self.dock_order()[i]);
                        return Ok(());
                    }
                    return self.action(BAR[i].2);
                }
                _ => None,
            };
            return Ok(());
        }
        Ok(())
    }
    pub(super) fn overlay_mouse(&mut self, m: MouseEvent, p: Position) -> Result<()> {
        use crate::event::MouseButton::*;
        use MouseEventKind::*;
        if let Overlay::Tiles(picker) = &mut self.overlay {
            let (rect, start) = picker.layout(self.wm.area);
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
        if matches!(self.overlay, Overlay::Quit) || matches!(self.overlay, Overlay::Delete(_)) {
            let (dialog, cancel, confirm) = confirmation_rects(self.wm.area);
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
        if let Overlay::Chooser(dialog) = &self.overlay {
            let rect = dialog.rect(self.wm.area);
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
                    let Overlay::Chooser(dialog) = self.overlay.take() else {
                        unreachable!()
                    };
                    if rect.contains(p) && p.y > rect.y && p.y < rect.bottom() - 1 {
                        let idx = dialog.offset(rect.height) + (p.y - rect.y - 1) as usize;
                        return self.launch(dialog.loc, dialog.choices[idx].1);
                    }
                }
                _ => (),
            }
            return Ok(());
        }
        if let Overlay::Menu(menu) = &self.overlay {
            if let Down(_) = m.kind {
                let op = menu
                    .rect
                    .contains(p)
                    .then(|| menu.actions[(p.y - menu.rect.y) as usize].1);
                self.overlay = Overlay::None;
                if let Some(op) = op {
                    return self.action(op);
                }
            }
            return Ok(());
        }
        Ok(())
    }
}
