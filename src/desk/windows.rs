use super::*;
pub fn window_controls(width: u16, right: bool) -> [(u16, Action); 3] {
    use Action::{Close, Max, Min};
    if right {
        [(width - 10, Min), (width - 7, Max), (width - 4, Close)]
    } else {
        [(1, Close), (4, Min), (7, Max)]
    }
}

pub struct Window {
    pub id: u64,
    pub rect: Rect,
    pub restore: Option<Rect>,
    pub hidden: bool,
    pub app: App,
}
impl Window {
    pub fn title(&self) -> String {
        self.app.title(self.id)
    }
    pub fn close_button(&self) -> Rect {
        Rect::new(self.rect.right() - 11, self.rect.bottom() - 2, 9, 1)
    }
    pub fn dirty(&self) -> bool {
        matches!(&self.app, App::Text(_,e) if e.saved!=e.text)
    }
    pub fn body(&self) -> Rect {
        let top = if matches!(self.app, App::Files(_)) {
            3
        } else {
            1
        };
        let r = self.rect;
        Rect::new(r.x + 1, r.y + top, r.width - 2, r.height - top - 1)
    }
}
fn centered(area: Rect, (width, height): (u16, u16)) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

pub fn fit(mut r: Rect, a: Rect) -> Rect {
    r.width = r.width.clamp(32, a.width);
    r.height = r.height.clamp(10, a.height);
    r.x = r.x.min(a.right() - r.width);
    r.y = r.y.clamp(a.y, a.bottom() - r.height);
    r
}

#[derive(Default)]
pub struct WindowManager {
    pub wins: Vec<Window>,
    pub area: Rect,
    pub serial: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub pair: Option<crate::pair::Pair>,
}
impl WindowManager {
    pub fn desktop(&self) -> Rect {
        Rect::new(
            0,
            1,
            self.area.width.max(32),
            self.area.height.saturating_sub(2).max(10),
        )
    }
    pub fn index(&self, id: u64) -> Option<usize> {
        self.wins.iter().position(|w| w.id == id)
    }
    pub fn top(&self) -> Option<usize> {
        self.wins.iter().rposition(|w| !w.hidden)
    }
    pub fn bring(&mut self, i: usize) {
        let mut w = self.wins.remove(i);
        #[cfg(not(target_arch = "wasm32"))]
        let paired = self.paired(w.id);
        w.hidden = false;
        self.wins.push(w);
        #[cfg(not(target_arch = "wasm32"))]
        if paired {
            self.layout_pair();
        }
    }
    pub fn minimize(&mut self, i: usize) {
        self.wins[i].hidden = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.layout_pair();
    }
    pub fn remove(&mut self, i: usize) -> u64 {
        let id = self.wins.remove(i).id;
        #[cfg(not(target_arch = "wasm32"))]
        self.detach(id);
        id
    }
    pub fn maximize(&mut self, i: usize) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.toggle_layout(self.wins[i].id) {
            return;
        }
        let area = self.desktop();
        let w = &mut self.wins[i];
        if w.app.fixed_size().is_none() {
            w.rect = if let Some(r) = w.restore.take() {
                fit(r, area)
            } else {
                w.restore = Some(w.rect);
                area
            };
        }
    }
    pub fn push(&mut self, app: App) {
        let a = self.desktop();

        if app.singleton()
            && let Some(i) = self
                .wins
                .iter()
                .position(|w| std::mem::discriminant(&w.app) == std::mem::discriminant(&app))
        {
            if let Some(size) = app.fixed_size() {
                self.wins[i].rect = centered(a, size);
            }
            self.bring(i);
            return;
        }
        let rect = if let Some(size) = app.fixed_size() {
            centered(a, size)
        } else {
            let n = self.wins.len() as u16 % 5;
            let (w, h) = app.initial_size(a);
            fit(
                Rect::new(
                    a.width.saturating_sub(w) / 3 + n * 3,
                    1 + a.height.saturating_sub(h) / 3 + n,
                    w,
                    h,
                ),
                a,
            )
        };
        self.serial += 1;
        self.wins.push(Window {
            id: self.serial,
            rect,
            restore: None,
            hidden: false,
            app,
        })
    }
    pub fn resize(&mut self, w: u16, h: u16) {
        let previous = self.desktop();
        self.area = Rect::new(0, 0, w, h);
        let a = self.desktop();
        for win in &mut self.wins {
            win.rect = if let Some((width, height)) = win.app.fixed_size() {
                if win.rect == centered(previous, (width, height)) {
                    centered(a, (width, height))
                } else {
                    fit(Rect::new(win.rect.x, win.rect.y, width, height), a)
                }
            } else if win.restore.is_some() {
                a
            } else {
                fit(win.rect, a)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.layout_pair();
    }
    pub fn tile(&mut self, ids: &[u64]) -> Result<()> {
        let a = self.desktop();
        let n = ids.len() as u16;
        ensure!((2..=4).contains(&n), "Select 2 to 4 windows");
        ensure!(
            ids.iter().all(|id| self
                .wins
                .iter()
                .any(|w| w.id == *id && w.app.fixed_size().is_none())),
            "Window closed · choose again"
        );
        let cols = if a.width >= 96 || a.height < n * 10 {
            2
        } else {
            1
        };
        let rows = n.div_ceil(cols);
        ensure!(
            a.width >= cols * 32 && a.height >= rows * 10,
            "More space needed to tile these windows"
        );
        #[cfg(not(target_arch = "wasm32"))]
        for id in ids {
            self.detach(*id);
        }
        // Raise only the chosen windows, keeping the most recent one focused.
        for (i, id) in ids.iter().enumerate().rev() {
            let index = self.wins.iter().position(|w| w.id == *id).unwrap();
            self.bring(index);
            let w = self.wins.last_mut().unwrap();
            let i = i as u16;
            let (col, row, count) = if n == 3 && cols == 2 {
                if i == 0 { (0, 0, 1) } else { (1, i - 1, 2) }
            } else {
                (i % cols, i / cols, rows)
            };
            let x = col * (a.width / cols);
            let y = row * (a.height / count);
            w.restore = None;
            w.rect = Rect::new(
                x,
                a.y + y,
                if col + 1 == cols {
                    a.width - x
                } else {
                    a.width / cols
                },
                if row + 1 == count {
                    a.height - y
                } else {
                    a.height / count
                },
            );
        }
        Ok(())
    }
}
