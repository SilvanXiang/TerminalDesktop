use super::*;
impl Desk {
    pub(super) fn draw_windows(&mut self, f: &mut Frame, mode: &'static str, border: BorderType) {
        let top = self.wm.top();
        let blocked = !matches!(self.overlay, Overlay::None | Overlay::Address(_))
            || self.interaction.bar_focus.is_some();
        let rects: Vec<_> = self.wm.wins.iter().map(|w| (w.rect, w.hidden)).collect();
        let mut jobs = Vec::new();
        for (i, w) in self.wm.wins.iter_mut().enumerate() {
            #[cfg(not(target_arch = "wasm32"))]
            if let App::Tasks(manager) = &mut w.app {
                manager.set_visible(!w.hidden, w.id, &self.tx);
            }
            let active = top == Some(i);
            if w.hidden
                || rects[i + 1..]
                    .iter()
                    .any(|(r, hidden)| !hidden && r.intersection(w.rect) == w.rect)
            {
                continue;
            }
            let r = w.rect;
            let body = w.body();
            let over = rects[i + 1..].iter().any(|(rr, hidden)| {
                !hidden && Rect::new(rr.x, rr.y, rr.width + 1, rr.height + 1).intersects(body)
            }) || blocked
                || matches!(self.interaction.drag, Some(Drag::Select(_)))
                || (active
                    && matches!(
                        self.interaction.drag,
                        Some(Drag::Move(..) | Drag::Resize | Drag::Pan(..))
                    ));

            let title = self.connection.title(&w.app, w.title());
            let ready = w.app.prepare(
                body,
                &self.connection.store,
                &self.render.picker,
                self.apps.theme,
                #[cfg(not(target_arch = "wasm32"))]
                &self.workers,
                #[cfg(not(target_arch = "wasm32"))]
                &self.tx,
            );
            let mut view = View {
                render: &mut self.render,
                apps: &self.apps,
                #[cfg(not(target_arch = "wasm32"))]
                slow: self.connection.slow,
                #[cfg(not(target_arch = "wasm32"))]
                files: &self.files,
                overlay: &self.overlay,
                active,
                blocked,
                over,
                rect: r,
                body,
                mode,
                border,
            };
            view.frame(f, w, &title);
            if let Err(error) = ready.and_then(|_| view.content(f, &mut w.app, &mut jobs)) {
                let p = self.apps.theme.palette();
                text(
                    f,
                    body.x,
                    body.bottom(),
                    body.width,
                    &format!(" Draw failed · {error:#} "),
                    p.hot,
                    p.panel,
                );
            }
        }
        if let Err(e) = self.load_thumbnail(jobs) {
            self.status = e.to_string();
        }
    }
}
impl View<'_> {
    fn frame(&self, f: &mut Frame, w: &Window, title: &str) {
        let (a, r, active, border) = (f.area(), self.rect, self.active, self.border);
        let bottom = a.bottom() - 1;
        let p = self.apps.theme.palette();
        let fixed = w.app.fixed_size().is_some();
        if !fixed && r.right() < a.width && r.bottom() < bottom {
            paint(
                f,
                Rect::new(r.x + 1, r.y + 1, r.width, r.height),
                Color::from_u32(if self.apps.theme.light() {
                    0xa5bac1
                } else {
                    0x060e19
                }),
            )
        }
        let edge = if active { p.accent } else { p.dim };
        let y = r.y;
        if fixed {
            panel(f, r, &format!(" {title} "), edge, p.panel, border);
            let close = w.close_button();
            text(
                f,
                close.x,
                close.y,
                close.width,
                "  Close  ",
                if active { p.panel } else { p.ink },
                if active { p.accent } else { p.bar },
            );
        } else {
            panel(f, r, "", edge, p.panel, border);
            #[cfg(not(target_arch = "wasm32"))]
            let controls_right = self.apps.settings.prefs.right;
            #[cfg(target_arch = "wasm32")]
            let controls_right = false;
            let right = r.right() - 1;
            for (x, action) in window_controls(r.width, controls_right) {
                let (symbol, color) = match action {
                    Action::Close => (" × ", p.hot),
                    Action::Min => (" − ", p.gold),
                    Action::Max => (
                        if w.restore.is_some() {
                            " 🗗 "
                        } else {
                            " 🗖 "
                        },
                        p.accent,
                    ),
                    _ => unreachable!(),
                };
                text(f, r.x + x, y, 3, symbol, color, p.panel)
            }
            middle(
                f,
                Rect::new(r.x + 10, y, r.width - 20, 1),
                y,
                &format!(" {} ", icons::label(title, (r.width - 22) as usize)),
                p.ink,
                p.panel,
            );
            if w.restore.is_none() {
                text(f, right, r.bottom() - 1, 1, "◢", edge, p.panel);
            }
        }
    }
    fn content(
        &mut self,
        f: &mut Frame,
        app: &mut App,
        jobs: &mut Vec<crate::fs::Location>,
    ) -> Result<()> {
        let (body, mode) = (self.body, self.mode);
        #[cfg(not(target_arch = "wasm32"))]
        let (active, dialog, over) = (self.active, self.blocked, self.over);
        let p = self.apps.theme.palette();
        match app {
            #[cfg(not(target_arch = "wasm32"))]
            App::Loading(_, task) => middle(
                f,
                body,
                body.y + body.height / 2,
                &format!("{}   Esc cancel", task.label),
                p.dim,
                p.panel,
            ),
            App::Files(b) => self.browser(f, b, jobs),
            App::Text(_, editor) => self.editor(f, editor)?,
            App::Image(_, media) => self.image(f, media)?,
            App::Terminal(sh) => {
                sh.resize(body.width, body.height)?;
                f.render_widget(
                    tui_term::widget::PseudoTerminal::new(sh.parser.screen())
                        .style(Style::default().fg(p.ink).bg(p.panel)),
                    body,
                )
            }
            App::Properties(loc, info) => self.properties(f, loc, info),
            #[cfg(not(target_arch = "wasm32"))]
            App::Settings => self
                .apps
                .settings
                .draw(f, body, self.apps.theme, active && !dialog),
            #[cfg(not(target_arch = "wasm32"))]
            App::Transfers => self.files.queue.draw(f, body, self.apps.theme),
            #[cfg(not(target_arch = "wasm32"))]
            App::Tasks(t) => {
                let pixels = !over
                    && !self.slow
                    && self.render.picker.protocol_type()
                        != ratatui_image::picker::ProtocolType::Halfblocks;
                t.draw(
                    f,
                    body,
                    self.apps.theme,
                    active && !dialog,
                    pixels.then_some((&self.render.picker, &mut self.render.pixels)),
                )
            }
            #[cfg(target_arch = "wasm32")]
            App::Settings => {
                let x = body.x + 1;
                let width = body.width - 2;
                for (k, theme) in Theme::ALL.into_iter().enumerate() {
                    let y = body.y + k as u16 + 1;
                    let selected = theme == self.apps.theme;
                    let bg = if selected { p.sel } else { p.panel };
                    let swatch = theme.palette();
                    paint(f, Rect::new(x, y, width, 1), bg);
                    text(
                        f,
                        x,
                        y,
                        17,
                        &format!(" {} {}", if selected { "●" } else { " " }, theme.name()),
                        if selected { p.accent } else { p.ink },
                        bg,
                    );
                    for (j, color) in [
                        swatch.panel,
                        swatch.accent,
                        swatch.green,
                        swatch.gold,
                        swatch.hot,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        text(f, x + width - 10 + 2 * j as u16, y, 2, "  ", color, color);
                    }
                }
                text(
                    f,
                    x,
                    body.bottom() - 1,
                    width - 11,
                    "↑ ↓  Change theme",
                    p.dim,
                    p.panel,
                );
            }
            App::About => {
                let y = body.y + (body.height - 6) / 2;
                let x = body.x + 19;
                text(f, x, y, 21, "Terminal Desktop", p.accent, p.panel);
                text(f, x, y + 1, 21, env!("CARGO_PKG_VERSION"), p.ink, p.panel);
                text(
                    f,
                    x,
                    y + 3,
                    21,
                    &format!("{mode}  ·  {:?}", self.render.picker.protocol_type()),
                    p.dim,
                    p.panel,
                );
                text(f, x, y + 4, 21, "Computerization", p.gold, p.panel);
                self.mark(f, Rect::new(body.x + 4, y, 11, 5))?;
            }
            App::Help(scroll) => {
                #[cfg(not(target_arch = "wasm32"))]
                let key = |s: &str| self.apps.settings.prefs.hint(s);
                #[cfg(target_arch = "wasm32")]
                let key = str::to_owned;
                guide(f, body, scroll, p, key);
            }
        }

        Ok(())
    }
    fn mark(&mut self, f: &mut Frame, area: Rect) -> Result<()> {
        let p = self.apps.theme.palette();
        #[cfg(not(target_arch = "wasm32"))]
        if !self.over
            && self.render.picker.protocol_type() != ratatui_image::picker::ProtocolType::Halfblocks
        {
            let cache = &mut self.render.mark;
            if cache
                .as_ref()
                .is_none_or(|(theme, _)| *theme != self.apps.theme)
            {
                let icon = image::load_from_memory(include_bytes!("../../images/mark.png"))?;
                let Color::Rgb(r, g, b) = p.panel else {
                    unreachable!()
                };
                let mut bg = image::RgbaImage::from_pixel(
                    icon.width(),
                    icon.height(),
                    image::Rgba([r, g, b, 255]),
                );
                image::imageops::overlay(&mut bg, &icon, 0, 0);
                *cache = Some((
                    self.apps.theme,
                    Box::new(crate::media::Media::still(bg.into())),
                ));
            }
            let (_, icon) = cache.as_mut().unwrap();
            return icon.draw(f, area, &self.render.picker, false, &mut self.render.pixels);
        }
        let blue = Color::from_u32(0x1955b3);
        let (x, y) = (area.x, area.y);
        text(f, x, y, 10, "█▀▀▀▀▀▀▀▀", blue, p.panel);
        for row in 1..=3 {
            text(
                f,
                x,
                y + row,
                1,
                if row == 3 { "▀" } else { "█" },
                blue,
                p.panel,
            );
            text(
                f,
                x + 2,
                y + row,
                9,
                if row == 2 { "   >_    " } else { "         " },
                Color::White,
                blue,
            );
        }
        text(f, x + 2, y + 4, 9, "▀▀▀▀▀▀▀▀▀", blue, p.panel);
        Ok(())
    }
    fn properties(
        &self,
        f: &mut Frame,
        loc: &crate::fs::Location,
        info: &mut crate::apps::Properties,
    ) {
        let (r, body) = (self.rect, self.body);
        let p = self.apps.theme.palette();
        use unicode_segmentation::UnicodeSegmentation;
        let amount = match info.size {
            Some(n) if n >= 1024 => format!("{} ({n} bytes)", size(n)),
            Some(n) => format!("{n} bytes"),
            None if info.scan.is_some() => "Calculating…".into(),
            None => "Unavailable".into(),
        };
        let name = loc.name();
        let path = loc.address();
        let values = [
            ("Name", name.as_str()),
            ("Type", info.kind),
            ("Size", amount.as_str()),
            ("Created", info.created.as_deref().unwrap_or("Unavailable")),
            (
                "Modified",
                info.modified.as_deref().unwrap_or("Unavailable"),
            ),
            ("Path", path.as_str()),
        ];
        let width = body.width - 13;
        let mut lines = Vec::new();
        for (label, value) in values {
            let mut key = label;
            let mut start = 0;
            let mut used = 0;
            for (i, g) in value.grapheme_indices(true) {
                if used + g.width() > width as usize {
                    lines.push((key, &value[start..i]));
                    key = "";
                    start = i;
                    used = 0;
                }
                used += g.width();
            }
            lines.push((key, &value[start..]));
        }
        let rows = body.height as usize - 2;
        info.scroll = info.scroll.min(lines.len().saturating_sub(rows));
        for (i, (key, value)) in lines.iter().skip(info.scroll).take(rows).enumerate() {
            let y = body.y + 1 + i as u16;
            text(f, body.x + 2, y, 9, key, p.dim, p.panel);
            text(
                f,
                body.x + 12,
                y,
                width,
                value,
                if *key == "Name" { p.accent } else { p.ink },
                p.panel,
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        text(
            f,
            body.right() - 17,
            body.bottom() - 1,
            16,
            " Copy path  ^C ",
            p.accent,
            p.bar,
        );
        if lines.len() > rows {
            text(
                f,
                r.x + 2,
                r.bottom() - 1,
                16,
                " ↑↓ Scroll ",
                p.accent,
                p.panel,
            );
        }
    }
}
