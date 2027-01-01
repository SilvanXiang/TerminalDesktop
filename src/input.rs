use crate::desk::*;
use crate::event::{KeyEvent, KeyModifiers as Mod, MouseEvent, MouseEventKind};
#[cfg(target_arch = "wasm32")]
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
    #[cfg(not(target_arch = "wasm32"))]
    (35, " Run ", Action::Quick),
];

mod components;
#[cfg(not(target_arch = "wasm32"))]
mod events;
mod files;
mod overlays;
mod pointer;
use files::ContextTarget;
mod field;
pub use field::Address;
pub fn dock_width(d: &Desk) -> u16 {
    (d.wm.area.width / d.wm.wins.len().max(1) as u16).clamp(1, 18)
}
pub fn selection(p: Position, q: Position) -> Rect {
    Rect::new(
        p.x.min(q.x),
        p.y.min(q.y),
        p.x.abs_diff(q.x) + 1,
        p.y.abs_diff(q.y) + 1,
    )
}
impl Desk {
    // The window stack follows focus. Dock slots follow creation order.
    pub fn dock_order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.wm.wins.len()).collect();
        order.sort_unstable_by_key(|i| self.wm.wins[*i].id);
        order
    }
    pub fn dock_close_at(&self, p: Position) -> Option<usize> {
        let dw = dock_width(self);
        let i = (p.x / dw) as usize;
        (p.y + 1 == self.wm.area.height && dw >= 3 && p.x % dw == 1 && i < self.wm.wins.len())
            .then(|| self.dock_order()[i])
    }
    pub fn key(&mut self, k: KeyEvent) -> Result<()> {
        use crate::event::KeyCode::*;
        use Action as A;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        #[cfg(not(target_arch = "wasm32"))]
        if k.code == F(12) && self.files.cancel() {
            if !self.files.changing() && self.files.queue.waiting() {
                return self.skip_transfer("Cancelled");
            }
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self.overlay, Overlay::Dialog(_) | Overlay::Quick(_)) {
            return self.overlay_key(k);
        }
        if ctrl && k.code == Char('f') && matches!(self.overlay, Overlay::Address(_)) {
            self.overlay = Overlay::None;
        }
        if !self.overlay.idle() || self.interaction.bar_focus.is_some() {
            return self.overlay_key(k);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ctrl
            && k.code == Char('k')
            && !self
                .wm
                .top()
                .is_some_and(|i| matches!(self.wm.wins[i].app, App::Terminal(_)))
        {
            return self.action(A::Quick);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ctrl
            && let Some(i) = self.wm.top()
            && let App::Terminal(sh) = &mut self.wm.wins[i].app
        {
            return sh.key(k);
        }
        if ctrl {
            match k.code {
                Char('q') => return self.action(A::Quit),
                Char('n') => return self.action(A::New),
                Char('w') => return self.action(A::CloseTab),
                _ => (),
            }
        }
        if let F(n) = k.code {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(action) = self.apps.settings.prefs.action(n) {
                if action == A::DesktopMenu {
                    self.interaction.bar_focus = Some((false, 0));
                    return Ok(());
                }
                return self.action(action);
            }
            #[cfg(not(target_arch = "wasm32"))]
            return self.component_key(k);
            #[cfg(target_arch = "wasm32")]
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
            #[cfg(target_arch = "wasm32")]
            return self.action(op);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(k.code, Tab | BackTab) && !ctrl && self.wm.switch_pane() {
            return Ok(());
        }
        self.component_key(k)
    }
    pub fn mouse(&mut self, m: MouseEvent) -> Result<()> {
        use crate::event::MouseButton::*;
        use MouseEventKind::*;
        if matches!(self.overlay, Overlay::Prompt(_))
            || self.wm.area.width < 48
            || self.wm.area.height < 12
        {
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self.overlay, Overlay::Dialog(_)) {
            return self.dialog_mouse(m);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self.overlay, Overlay::Quick(_)) {
            return self.quick_mouse(m);
        }
        if matches!(m.kind, Down(_)) {
            self.interaction.bar_focus = None;
            self.interaction.menu_row = 0;
        }
        let p = Position::new(m.column, m.row);
        self.interaction.pointer = p;

        if !self.overlay.idle() {
            if matches!(self.overlay, Overlay::Address(_)) && matches!(m.kind, Down(_)) {
                self.overlay = Overlay::None;
            } else {
                return self.overlay_mouse(m, p);
            }
        }
        let a = self.wm.desktop();
        if matches!(m.kind, Drag(Left) | Up(Left)) && self.interaction.drag.is_some() {
            return self.drag_pointer(m, p);
        }
        if m.kind == Down(Left) {
            self.interaction.drag = None;
            if p.y == 0 || p.y == a.bottom() {
                return self.bar_click(p);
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
            return self.scroll_window(i, m, p);
        }
        self.wm.bring(i);
        self.window_click(m, p)
    }
    fn hit(&self, p: Position) -> Option<usize> {
        self.wm
            .wins
            .iter()
            .rposition(|w| !w.hidden && w.rect.contains(p))
    }
}
