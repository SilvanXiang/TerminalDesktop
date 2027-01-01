use super::*;
impl Desk {
    pub(super) fn draw_desktop(&self, f: &mut Frame, mode: &str, hover: Option<usize>) {
        let a = f.area();
        let p = self.apps.theme.palette();
        let bottom = a.bottom() - 1;
        for y in [0, bottom] {
            paint(f, Rect::new(0, y, a.width, 1), p.bar)
        }
        for (i, &(x, s, _)) in BAR.iter().enumerate() {
            if self.interaction.bar_focus == Some((false, i)) {
                text(f, x, 0, s.len() as u16, s, p.panel, p.gold);
                continue;
            }
            text(
                f,
                x,
                0,
                s.len() as u16,
                s,
                if x == 0 { p.base } else { p.ink },
                if x == 0 { p.accent } else { p.bar },
            )
        }
        let label = format!("{mode}  ·  {:?}  ", self.render.picker.protocol_type());
        let &(last_x, last_label, _) = BAR.last().unwrap();
        if a.width > label.len() as u16 + last_x + last_label.len() as u16 {
            text(
                f,
                a.width - label.len() as u16,
                0,
                28,
                &label,
                p.accent,
                p.bar,
            )
        }
        let top = self.wm.top();
        let dw = dock_width(self);
        if top.is_none() {
            let hint = "F2  Files    F3  Shell    F1  Help";
            #[cfg(not(target_arch = "wasm32"))]
            let hint = &self.apps.settings.prefs.hint(hint);
            middle(f, a, a.height / 2, hint, p.dim, p.base)
        }
        let mut dock_x = vec![0; self.wm.wins.len()];
        for (slot, i) in self.dock_order().into_iter().enumerate() {
            dock_x[i] = slot as u16 * dw;
        }
        for (i, w) in self.wm.wins.iter().enumerate() {
            let title = w.title();
            let title = self.connection.title(&w.app, title);
            let active = top == Some(i);
            let focused =
                self.interaction.bar_focus == Some((true, (dock_x[i] / dw.max(1)) as usize));
            let bg = if focused {
                p.gold
            } else if active {
                p.sel
            } else {
                p.bar
            };
            let marker = if w.hidden {
                "-"
            } else if active {
                "●"
            } else {
                "·"
            };
            let dock_title = if dw < 12 && matches!(w.app, App::Terminal(_)) {
                format!("#{}", w.id)
            } else {
                title.clone()
            };
            text(
                f,
                dock_x[i],
                bottom,
                dw,
                &format!(" {marker} {dock_title:<16}"),
                if focused {
                    p.panel
                } else if active {
                    p.accent
                } else {
                    p.ink
                },
                bg,
            );
            if hover == Some(i) {
                text(f, dock_x[i] + 1, bottom, 1, "×", p.hot, bg);
            }
        }
    }
}
