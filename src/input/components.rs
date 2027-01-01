use super::*;
impl Desk {
    pub(super) fn component_key(&mut self, k: KeyEvent) -> Result<()> {
        use crate::event::KeyCode::*;
        use Action as A;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        let Some(i) = self.wm.top() else {
            return Ok(());
        };
        let body = self.wm.wins[i].body();
        match &mut self.wm.wins[i].app {
            #[cfg(not(target_arch = "wasm32"))]
            App::Loading(..) => {
                if matches!(k.code, Esc | F(12)) {
                    return self.action(A::Close);
                }
            }
            App::Terminal(sh) => sh.key(k)?,
            App::Text(_, e) => {
                if ctrl && k.code == Char('e') {
                    return self.action(A::SaveAs);
                } else if ctrl && k.code == Char('s') {
                    return self.command(Command::Save);
                } else if k.code == Esc && e.tool.is_none() {
                    return self.action(A::Close);
                } else {
                    e.key(k, body.height, &mut self.apps.clip, &mut self.status)?;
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
                        Char(' ') => v.toggle(&self.workers),
                        Left => v.start(v.position - 5., &self.workers),
                        Right => v.start(v.position + 5., &self.workers),
                        Home => v.start(0., &self.workers),
                        Esc => self.action(A::Close),
                        _ => Ok(()),
                    };
                }
                let cell = self.render.picker.font_size();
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
            #[cfg(not(target_arch = "wasm32"))]
            App::Settings => {
                if self.apps.settings.key(k, &mut self.apps.theme)? {
                    return self.action(A::Close);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            App::Transfers => return self.transfer_key(k),
            #[cfg(not(target_arch = "wasm32"))]
            App::Tasks(t) => {
                if t.key(k) {
                    return self.action(A::Close);
                }
            }
            #[cfg(target_arch = "wasm32")]
            App::Settings => match k.code {
                Down | Right => self.apps.theme = self.apps.theme.next(),
                Up | Left => {
                    self.apps.theme = Theme::ALL
                        [(self.apps.theme as usize + Theme::ALL.len() - 1) % Theme::ALL.len()]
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
                let command = b.key(k, body);
                if let Some(command) = command {
                    return self.command(command);
                }
            }
        }
        Ok(())
    }
    pub(super) fn scroll_window(&mut self, i: usize, m: MouseEvent, p: Position) -> Result<()> {
        use MouseEventKind::*;
        let r = self.wm.wins[i].body();
        if let App::Image(_, media) = &mut self.wm.wins[i].app
            && r.contains(p)
        {
            #[cfg(not(target_arch = "wasm32"))]
            if media.video.is_some() || media.opening.is_some() {
                return Ok(());
            }
            media.zoom.step(
                &media.img,
                r,
                self.render.picker.font_size(),
                m.kind == ScrollUp,
                Some(p),
            );
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if r.contains(p) {
            match &mut self.wm.wins[i].app {
                App::Tasks(t) => {
                    t.mouse(m, r);
                    return Ok(());
                }
                App::Settings => return self.apps.settings.mouse(m, r, &mut self.apps.theme),
                _ => (),
            }
        }
        let scroll = match &mut self.wm.wins[i].app {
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
        if let App::Text(_, e) = &mut self.wm.wins[i].app {
            e.wheel(m.kind == ScrollUp, r.height)
        }
        if let App::Files(b) = &mut self.wm.wins[i].app {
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
        Ok(())
    }
    pub(super) fn component_click(
        &mut self,
        m: MouseEvent,
        p: Position,
        double: bool,
    ) -> Result<()> {
        use crate::event::MouseButton::*;
        use MouseEventKind::*;
        let w = self.wm.wins.last_mut().unwrap();
        let r = w.rect;
        let body = w.body();
        let x = p.x - r.x;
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
                    return v.toggle(&self.workers);
                }
                if bar.contains(p)
                    && let Some(duration) = v.duration
                {
                    return v.start(
                        duration * (p.x - bar.x) as f64 / bar.width.saturating_sub(1).max(1) as f64,
                        &self.workers,
                    );
                }
                return Ok(());
            }
            if p.y == r.bottom() - 1 {
                match x {
                    2..=7 => media.zoom.step(
                        &media.img,
                        body,
                        self.render.picker.font_size(),
                        x >= 5,
                        None,
                    ),
                    8..=12 => media.zoom = Default::default(),
                    _ => (),
                }
            } else if body.contains(p) && media.zoom.percent() > 100 {
                self.interaction.drag = Some(crate::desk::Drag::Pan(p, media.zoom))
            }
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if body.contains(p) && m.kind == Down(Left) {
            match &mut w.app {
                App::Settings => return self.apps.settings.mouse(m, body, &mut self.apps.theme),
                App::Transfers => return self.transfer_mouse(m, body),
                App::Tasks(t) => {
                    t.mouse(m, body);
                    return Ok(());
                }
                _ => (),
            }
        }
        #[cfg(target_arch = "wasm32")]
        if matches!(w.app, App::Settings) && body.contains(p) && m.kind == Down(Left) {
            if p.y > body.y
                && let Some(theme) = Theme::ALL.get((p.y - body.y - 1) as usize)
            {
                self.apps.theme = *theme;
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
            self.interaction.drag = Some(crate::desk::Drag::Text);
            return Ok(());
        }
        if matches!(w.app, App::Files(_)) {
            return self.file_click(m, p, double);
        }
        if m.kind == Down(Right) {
            self.context(ContextTarget::Desktop)
        }
        Ok(())
    }
}
