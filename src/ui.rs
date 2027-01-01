pub(crate) mod icons;
#[cfg(target_arch = "wasm32")]
use crate::theme::Theme;
use crate::{
    apps::files::{FileBar, TabStrip},
    desk::*,
    input::{BAR, dock_width, selection},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    widgets::{Block, BorderType, Clear},
};

use anyhow::Result;
use unicode_width::UnicodeWidthStr;

pub(crate) fn paint(f: &mut Frame, r: Rect, bg: Color) {
    f.render_widget(Clear, r);
    f.render_widget(Block::default().style(Style::default().bg(bg)), r)
}
impl Desk {
    pub(crate) fn border(&self) -> BorderType {
        #[cfg(not(target_arch = "wasm32"))]
        if self.apps.settings.prefs.square {
            return BorderType::Plain;
        }
        BorderType::Rounded
    }
}
pub(crate) fn panel(
    f: &mut Frame,
    r: Rect,
    title: &str,
    edge: Color,
    bg: Color,
    border: BorderType,
) {
    paint(f, r, bg);
    f.render_widget(
        Block::bordered()
            .title(title)
            .border_type(border)
            .border_style(Style::default().fg(edge)),
        r,
    );
}
pub(crate) fn text(f: &mut Frame, x: u16, y: u16, width: u16, s: &str, fg: Color, bg: Color) {
    if width == 0 || y >= f.area().bottom() || x >= f.area().right() {
        return;
    }
    let cleaned;
    let s = if s.chars().any(char::is_control) {
        cleaned = s.replace(char::is_control, "?");
        &cleaned
    } else {
        s
    };
    f.buffer_mut()
        .set_stringn(x, y, s, width as usize, Style::default().fg(fg).bg(bg));
}
fn middle(f: &mut Frame, r: Rect, y: u16, s: &str, fg: Color, bg: Color) {
    let dx = r
        .width
        .saturating_sub(s.width().min(u16::MAX as usize) as u16)
        / 2;
    text(f, r.x + dx, y, r.width - dx, s, fg, bg)
}
pub(crate) fn size(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / 1073741824.)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{n} B")
    }
}

mod desktop;
mod files;
mod guide;
mod overlays;
mod preview;
mod windows;
use guide::guide;

struct View<'a> {
    render: &'a mut RenderState,
    apps: &'a AppState,
    #[cfg(not(target_arch = "wasm32"))]
    slow: bool,
    #[cfg(not(target_arch = "wasm32"))]
    files: &'a FileOps,
    overlay: &'a Overlay,
    active: bool,
    blocked: bool,
    over: bool,
    rect: Rect,
    body: Rect,
    mode: &'static str,
    border: BorderType,
}
impl Desk {
    pub fn draw(&mut self, f: &mut Frame) -> Result<()> {
        self.render.pixels.begin();
        let a = f.area();
        let p = self.apps.theme.palette();
        let border = self.border();
        paint(f, a, p.base);
        if a.width < 48 || a.height < 12 {
            middle(f, a, a.height / 2, "Resize to 48 × 12", p.accent, p.base);
            return Ok(());
        }

        let mode = self.connection.mode();
        let hover = self.dock_close_at(self.interaction.pointer).filter(|_| {
            self.overlay.idle()
                && self.interaction.bar_focus.is_none()
                && self.interaction.drag.is_none()
        });
        self.draw_desktop(f, mode, hover);
        self.draw_windows(f, mode, border);
        self.draw_overlays(f, hover);
        Ok(())
    }
}
