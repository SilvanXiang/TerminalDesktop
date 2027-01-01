use super::*;
impl Desk {
    pub(super) fn drag_pointer(&mut self, m: MouseEvent, p: Position) -> Result<()> {
        use crate::event::MouseButton::*;
        use MouseEventKind::*;
        let a = self.wm.desktop();
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self.interaction.drag, Some(crate::desk::Drag::Divider))
            && matches!(m.kind, Drag(Left) | Up(Left))
        {
            self.wm.divider(p.x);
            if m.kind == Up(Left) {
                self.interaction.drag = None
            }
            return Ok(());
        }
        let Some(i) = self.wm.top() else {
            return Ok(());
        };
        let w = &mut self.wm.wins[i];
        let body = w.body();
        match self.interaction.drag.as_ref().unwrap() {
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
                        self.render.picker.font_size(),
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
                w.rect.width = (p.x.saturating_sub(w.rect.x) + 1).clamp(32, a.right() - w.rect.x);
                w.rect.height = (p.y.saturating_sub(w.rect.y) + 1).clamp(10, a.bottom() - w.rect.y);
            }
            crate::desk::Drag::Select(start) => {
                if let App::Files(b) = &mut w.app {
                    let t = b.active();
                    let area = selection(*start, p).intersection(body);
                    if *start != p {
                        self.interaction.last = None;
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
                self.interaction.drag = None;
                if let Some(j) = self.hit(p)
                    && let App::Files(b) = &self.wm.wins[j].app
                {
                    let t = b.tab();
                    let r = self.wm.wins[j].body();
                    let dest = t
                        .range(r)
                        .find(|k| t.cell(*k, r).contains(p) && t.item(*k).unwrap().dir)
                        .map(|k| t.item(k).unwrap().loc.clone())
                        .unwrap_or_else(|| t.dir.clone());
                    ensure!(!dest.is_pc(), "Drop files onto a drive");
                    return self.command(Command::Transfer(files, dest));
                }
                return Ok(());
            }
            _ => (),
        }
        if m.kind == Up(Left) {
            self.interaction.drag = None
        }
        Ok(())
    }
    pub(super) fn bar_click(&mut self, p: Position) -> Result<()> {
        let a = self.wm.desktop();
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
                self.interaction.pointer = Position::default();
                return self.command(Command::CloseWindow(i));
            } else {
                self.wm.bring(i)
            }
            return Ok(());
        }
        Ok(())
    }
    pub(super) fn window_click(&mut self, m: MouseEvent, p: Position) -> Result<()> {
        use crate::event::MouseButton::*;
        use Action as A;
        use MouseEventKind::*;
        #[cfg(not(target_arch = "wasm32"))]
        let a = self.wm.desktop();
        let w = self.wm.wins.last_mut().unwrap();
        let double = self.interaction.last.is_some_and(|(id, pos, t)| {
            id == w.id && pos == p && t.elapsed() < Duration::from_millis(420)
        });
        self.interaction.last = if double {
            None
        } else {
            Some((w.id, p, ClickTime::now()))
        };
        let r = w.rect;
        let body = w.body();
        let x = p.x - r.x;
        let y = p.y - r.y;
        if m.kind == Down(Left) {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(pair) = &self.wm.pair
                && pair.ids.contains(&w.id)
                && r.width < a.width
                && y > 0
                && ((pair.ids[0] == w.id && x == r.width - 1) || (pair.ids[1] == w.id && x == 0))
            {
                self.interaction.drag = Some(crate::desk::Drag::Divider);
                return Ok(());
            }
            if w.app.fixed_size().is_some() {
                if w.close_button().contains(p) {
                    return self.action(A::Close);
                }
                if y == 0 {
                    self.interaction.drag = Some(crate::desk::Drag::Move(x, y))
                }
                if !body.contains(p) {
                    return Ok(());
                }
            } else if y == 0 {
                #[cfg(not(target_arch = "wasm32"))]
                let right = self.apps.settings.prefs.right;
                #[cfg(target_arch = "wasm32")]
                let right = false;
                if let Some((_, action)) = window_controls(r.width, right)
                    .into_iter()
                    .find(|(start, _)| (*start..*start + 3).contains(&x))
                {
                    return self.action(action);
                }
                if double {
                    return self.action(A::Max);
                }
                if w.restore.is_none() {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let id = w.id;
                        self.wm.detach(id);
                    }
                    self.interaction.drag = Some(crate::desk::Drag::Move(x, y))
                }
                return Ok(());
            }
            if p.y == r.bottom() - 1 && x >= r.width - 3 && w.restore.is_none() {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let id = w.id;
                    self.wm.detach(id);
                }
                self.interaction.drag = Some(crate::desk::Drag::Resize);
                return Ok(());
            }
        }
        self.component_click(m, p, double)
    }
}
