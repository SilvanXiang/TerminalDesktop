use super::*;
impl View<'_> {
    pub(super) fn editor(
        &mut self,
        f: &mut Frame,
        editor: &mut crate::editor::Editor,
    ) -> Result<()> {
        let (body, over) = (self.body, self.over);
        editor.draw(f, body, self.active && !self.blocked, self.apps.theme);

        if let Some(preview) = &mut editor.preview {
            preview.paint_images(f, body, &self.render.picker, over, &mut self.render.pixels)?;
        }
        Ok(())
    }
    pub(super) fn image(&mut self, f: &mut Frame, media: &mut crate::media::Media) -> Result<()> {
        let (r, body, over) = (self.rect, self.body, self.over);
        let p = self.apps.theme.palette();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(task) = &media.opening {
            middle(
                f,
                body,
                body.y + body.height / 2,
                &task.status,
                p.ink,
                p.panel,
            );
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(v) = &media.video {
            let (bar, now, total) = v.timeline(body);
            if v.audio_error {
                text(
                    f,
                    r.x + 2,
                    r.bottom() - 1,
                    r.width - 6,
                    " Audio unavailable · ffplay ",
                    p.gold,
                    p.panel,
                );
            }
            paint(f, Rect::new(body.x, bar.y, body.width, 1), p.bar);
            text(
                f,
                body.x,
                bar.y,
                4,
                if v.paused { " ▶ " } else { " Ⅱ " },
                p.accent,
                p.bar,
            );
            text(f, body.x + 4, bar.y, now.len() as u16, &now, p.ink, p.bar);
            text(
                f,
                bar.right() + 1,
                bar.y,
                total.len() as u16,
                &total,
                p.ink,
                p.bar,
            );
            text(
                f,
                bar.x,
                bar.y,
                bar.width,
                &"─".repeat(bar.width as usize),
                p.dim,
                p.bar,
            );
            if let Some(duration) = v.duration
                && bar.width > 0
            {
                let pos =
                    (v.position.min(duration) / duration * (bar.width - 1) as f64).round() as u16;
                text(
                    f,
                    bar.x,
                    bar.y,
                    pos + 1,
                    &format!("{}●", "━".repeat(pos as usize)),
                    p.accent,
                    p.bar,
                );
            }
            let mut frame = body;
            frame.height -= 1;

            media.draw(f, frame, &self.render.picker, over, &mut self.render.pixels)?;
            return Ok(());
        }
        let label = format!(" −  +  Fit   {}% ", media.zoom.percent());
        text(
            f,
            r.x + 2,
            r.bottom() - 1,
            r.width - 6,
            &label,
            p.accent,
            p.panel,
        );

        media.draw(f, body, &self.render.picker, over, &mut self.render.pixels)?;
        Ok(())
    }
}
