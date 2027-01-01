use crate::{
    App, Desk, Location,
    desk::{Action, WindowManager},
};
use anyhow::Result;
use ratatui::layout::Rect;

// Only the pane hidden by layout may be restored automatically.
pub struct Pair {
    pub ids: [u64; 2],
    width: u16,
    single: bool,
    collapsed: Option<u64>,
}
impl WindowManager {
    pub fn paired(&self, id: u64) -> bool {
        self.pair.as_ref().is_some_and(|p| p.ids.contains(&id))
    }
    pub fn pair_files(&mut self, left: u64, right: u64) {
        if let Some(p) = &self.pair {
            self.detach(p.ids[0]);
        }
        for id in [left, right] {
            self.bring(self.index(id).unwrap());
        }
        self.pair = Some(Pair {
            ids: [left, right],
            width: 500,
            single: false,
            collapsed: None,
        });
        self.layout_pair();
    }
    pub fn layout_pair(&mut self) {
        let area = self.desktop();
        let Some(pair) = &mut self.pair else { return };
        let previous = pair.collapsed.take();
        let mut visible = self
            .wins
            .iter()
            .rev()
            .filter(|w| pair.ids.contains(&w.id) && (!w.hidden || previous == Some(w.id)));
        let front = visible.next().map(|w| w.id);
        let second = visible.next().map(|w| w.id);
        let split = area.width >= 64 && !pair.single && second.is_some();
        if !split {
            pair.collapsed = second;
        }
        let width = if split {
            ((area.width as u32 * pair.width as u32 / 1000) as u16).clamp(32, area.width - 32)
        } else {
            area.width
        };
        for w in self.wins.iter_mut().filter(|w| pair.ids.contains(&w.id)) {
            w.restore = None;
            w.hidden = Some(w.id) != front && !(split && Some(w.id) == second);
            w.rect = if !split {
                area
            } else if w.id == pair.ids[0] {
                Rect::new(0, 1, width, area.height)
            } else {
                Rect::new(width, 1, area.width - width, area.height)
            };
        }
    }
    pub fn detach(&mut self, id: u64) {
        if !self.paired(id) {
            return;
        }
        let pair = self.pair.take().unwrap();
        let area = self.desktop();
        if let Some(w) = self
            .wins
            .iter_mut()
            .find(|w| w.id != id && pair.ids.contains(&w.id))
        {
            if pair.collapsed == Some(w.id) {
                w.hidden = false;
            }
            w.rect = area;
        }
    }
    pub fn toggle_layout(&mut self, id: u64) -> bool {
        if let Some(p) = &mut self.pair
            && p.ids.contains(&id)
        {
            p.single = !p.single;
            self.layout_pair();
            return true;
        }
        false
    }
    pub fn divider(&mut self, x: u16) {
        let w = self.desktop().width;
        if let Some(p) = &mut self.pair
            && w >= 64
        {
            p.width = (u32::from(x.clamp(32, w - 32)) * 1000).div_ceil(u32::from(w)) as u16;
            self.layout_pair();
        }
    }
    pub fn switch_pane(&mut self) -> bool {
        let Some(p) = &self.pair else { return false };
        let Some(i) = self.top() else { return false };
        let id = self.wins[i].id;
        if !p.ids.contains(&id) {
            return false;
        }
        let other = p.ids[usize::from(p.ids[0] == id)];
        self.bring(self.index(other).unwrap());
        true
    }
}
impl Desk {
    pub fn toggle_pair(&mut self) -> Result<()> {
        let Some(i) = self
            .wm
            .top()
            .filter(|i| matches!(self.wm.wins[*i].app, App::Files(_)))
        else {
            self.action(Action::New)?;
            return self.toggle_pair();
        };
        let current = self.wm.wins[i].id;
        if self.wm.toggle_layout(current) {
            return Ok(());
        }
        let dir = self.dir();
        let other = self
            .wm
            .wins
            .iter()
            .rev()
            .find(|w| {
                w.id != current && matches!(&w.app,App::Files(b) if b.tab().dir.remote!=dir.remote)
            })
            .map(|w| w.id);
        let other = if let Some(id) = other {
            id
        } else {
            let target = if dir.remote {
                Location {
                    remote: false,
                    path: std::env::current_dir()?,
                }
            } else if self.connection.base.remote {
                self.connection.base.clone()
            } else {
                dir.clone()
            };
            self.open_files(target)?;
            self.wm.serial
        };
        if dir.remote {
            self.wm.pair_files(other, current)
        } else {
            self.wm.pair_files(current, other)
        }
        Ok(())
    }
}
