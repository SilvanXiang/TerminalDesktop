#[cfg(not(target_arch = "wasm32"))]
use crate::Msg;
use crate::{
    fs::{Entry, Location, Store},
    media::Media,
};
use anyhow::{Result, ensure};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::SyncSender;

use crate::media::Picker;
use crate::theme;
use ratatui::layout::{Position, Rect};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub enum SortBy {
    #[default]
    Name,
    Descending,
    Created,
    Modified,
}
impl SortBy {
    fn date(self, e: &Entry) -> Option<std::time::SystemTime> {
        match self {
            Self::Created => e.created,
            Self::Modified => e.modified,
            _ => None,
        }
    }
    fn apply(self, items: &mut [Entry]) {
        use std::cmp::Reverse;
        if self == Self::Descending {
            items.sort_by_cached_key(|e| (!e.dir, Reverse(e.name.to_lowercase())));
        } else {
            items.sort_by_cached_key(|e| (!e.dir, Reverse(self.date(e)), e.name.to_lowercase()));
        }
    }
    fn insertion_point(self, items: &[Entry], old: &Entry) -> usize {
        let name = old.name.to_lowercase();
        items.partition_point(|e| {
            if e.dir != old.dir {
                return e.dir;
            }
            if self.date(e) != self.date(old) {
                return self.date(e) > self.date(old);
            }
            if self == Self::Descending {
                e.name.to_lowercase() > name
            } else {
                e.name.to_lowercase() < name
            }
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Directory {
    token: std::sync::Weak<()>,
    result: Result<(Location, Vec<Entry>)>,
    renamed: Option<(Location, Location)>,
}
#[cfg(not(target_arch = "wasm32"))]
impl Directory {
    fn request(
        store: &Store,
        tx: &SyncSender<Msg>,
        dir: Location,
        address: Option<String>,
        renamed: Option<(&Location, &Location)>,
    ) -> Arc<()> {
        // The last tab losing its token cancels obsolete directory batches.
        let pending = Arc::new(());
        let token = Arc::downgrade(&pending);
        let (store, tx) = (store.clone(), tx.clone());
        let renamed = renamed.map(|(a, b)| (a.clone(), b.clone()));
        std::thread::spawn(move || {
            let result = (|| {
                let target = match address {
                    Some(input) => store.resolve_dir(&dir, &input)?,
                    None => dir,
                };
                let items = store.list_until(&target, || token.strong_count() == 0)?;
                Ok((target, items))
            })();
            if token.strong_count() != 0 {
                let _ = tx.send(Msg::Directory(Self {
                    token,
                    result,
                    renamed,
                }));
            }
        });
        pending
    }
}

pub struct Tab {
    pub loading: Option<Arc<()>>,
    pub dir: Location,
    pub items: Arc<Vec<Entry>>,
    pub focus: usize,
    pub offset: usize,
    pub selected: BTreeSet<usize>,
    pub grid: bool,
    pub sort: SortBy,
    pub find: Option<crate::input::FileSearch>,
}
impl Tab {
    pub fn load(store: &Store, dir: Location, grid: bool, sort: SortBy) -> Result<Self> {
        let mut items = if dir.remote {
            Vec::new()
        } else {
            store.list(&dir)?
        };
        if !dir.is_pc() {
            sort.apply(&mut items);
        }
        Ok(Self {
            dir,
            items: Arc::new(items),
            loading: None,
            focus: 0,
            offset: 0,
            selected: BTreeSet::new(),
            grid,
            sort,
            find: None,
        })
    }
    fn reorder(&mut self, sort: SortBy) -> Result<()> {
        if sort == self.sort {
            return Ok(());
        }
        if matches!(sort, SortBy::Created | SortBy::Modified) && !self.items.is_empty() {
            ensure!(
                self.items.iter().any(|e| sort.date(e).is_some()),
                "{sort:?} time is unavailable here"
            );
        }
        let marked: std::collections::HashSet<_> = self
            .selected
            .iter()
            .map(|&i| self.item(i).unwrap().loc.clone())
            .collect();
        sort.apply(Arc::make_mut(&mut self.items).as_mut_slice());
        self.sort = sort;
        if let Some(find) = &mut self.find {
            find.update(&self.items);
            find.origin = (0, 0);
        }
        self.focus = 0;
        self.offset = 0;
        if !marked.is_empty() {
            self.selected = (0..self.len())
                .filter(|&i| marked.contains(&self.item(i).unwrap().loc))
                .collect();
        }
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.find
            .as_ref()
            .map_or(self.items.len(), |f| f.hits.len())
    }
    pub fn item(&self, index: usize) -> Option<&Entry> {
        let index = match &self.find {
            Some(f) => *f.hits.get(index)?,
            None => index,
        };
        self.items.get(index)
    }
    pub fn layout(&self, r: Rect) -> (usize, usize, usize) {
        if self.dir.is_pc() {
            (
                (r.width as usize / 39).max(1),
                (r.height as usize / 5).max(1),
                5,
            )
        } else if self.grid {
            (
                (r.width as usize / 18).max(1),
                ((r.height as usize + 1) / 6).max(1),
                6,
            )
        } else {
            (1, r.height as usize, 1)
        }
    }
    pub fn cell(&self, i: usize, r: Rect) -> Rect {
        let (cols, _, h) = self.layout(r);
        let width = r.width / cols as u16;
        let n = i - self.offset;
        Rect::new(
            r.x + (n % cols) as u16 * width,
            r.y + (n / cols * h) as u16,
            width,
            h as u16,
        )
        .intersection(r)
    }
    pub fn range(&self, r: Rect) -> std::ops::Range<usize> {
        let (cols, rows, _) = self.layout(r);
        self.offset..(self.offset + rows * cols).min(self.len())
    }
    pub fn reveal(&mut self, r: Rect) {
        let (cols, rows, _) = self.layout(r);
        let row = self.focus / cols;
        self.offset = (self.offset / cols)
            .min(row)
            .max((row + 1).saturating_sub(rows))
            * cols;
    }
    pub fn files(&self) -> Vec<Location> {
        if self.selected.is_empty() {
            self.item(self.focus)
                .map(|i| i.loc.clone())
                .into_iter()
                .collect()
        } else {
            self.selected
                .iter()
                .map(|i| self.item(*i).unwrap().loc.clone())
                .collect()
        }
    }
}
pub struct Browser {
    pub tabs: Vec<Tab>,
    pub current: usize,
}
impl Browser {
    pub fn close_tab(&mut self, index: usize) {
        self.tabs.remove(index);
        if index < self.current || self.current == self.tabs.len() {
            self.current -= 1;
        }
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.current]
    }
    pub fn active(&mut self) -> &mut Tab {
        &mut self.tabs[self.current]
    }
}
pub use crate::apps::{App, photo};
pub struct Window {
    pub id: u64,
    pub rect: Rect,
    pub restore: Option<Rect>,
    pub hidden: bool,
    pub app: App,
}
impl Window {
    pub fn title(&self) -> String {
        match &self.app {
            App::Properties(..) => "Properties".into(),
            App::Files(b) => b.tab().dir.name(),
            App::Text(loc, e) => format!(
                "{}{}",
                if e.saved != e.text { "* " } else { "" },
                loc.name()
            ),
            App::Image(loc, _) => loc.name(),
            App::Terminal(_) => format!("Shell #{}", self.id),
            App::Settings => "Theme".into(),
            App::About => "About".into(),
            App::Help(_) => "Keyboard guide".into(),
        }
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
pub enum Drag {
    Move(u16, u16),
    Resize,
    Pan(Position, crate::zoom::Zoom),
    Text,
    Select(Position),
    Copy(Position, Vec<Location>),
}
pub struct DeleteRequest {
    pub folder: Location,
    pub targets: Vec<Location>,
}
pub fn confirmation_rects(area: Rect) -> (Rect, Rect, Rect) {
    let w = area.width.clamp(44, 66) - 4;
    let dialog = Rect::new(
        area.width.saturating_sub(w) / 2,
        area.height.saturating_sub(7) / 2,
        w,
        7,
    );
    let cancel = Rect::new(dialog.right() - 24, dialog.y + 4, 10, 1);
    let confirm = Rect::new(dialog.right() - 12, dialog.y + 4, 10, 1);
    (dialog, cancel, confirm)
}
pub struct TilePicker {
    pub ids: Vec<u64>,
    pub selected: Vec<u64>,
    pub cursor: usize,
}
impl TilePicker {
    pub fn layout(&self, area: Rect) -> (Rect, usize) {
        let rows = self.ids.len().min(area.height.saturating_sub(6) as usize);
        let rect = Rect::new(
            21.min(area.width.saturating_sub(40)),
            1,
            40,
            rows as u16 + 4,
        );
        (rect, (self.cursor + 1).saturating_sub(rows))
    }
    pub fn toggle(&mut self) {
        let id = self.ids[self.cursor];
        if let Some(i) = self.selected.iter().position(|v| *v == id) {
            self.selected.remove(i);
        } else if self.selected.len() < 4 {
            self.selected.push(id);
        }
    }
}
pub struct Menu {
    pub rect: Rect,
    pub actions: Vec<(&'static str, Action)>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Open,
    Parent,
    New,
    Shell,
    Copy,
    Paste,
    File,
    Folder,
    Grid,
    Sort(SortBy),
    Tab,
    Close,
    Tile,
    ChooseTiles,
    Max,
    Min,
    #[cfg(not(target_arch = "wasm32"))]
    Remote,
    #[cfg(not(target_arch = "wasm32"))]
    Download,
    #[cfg(not(target_arch = "wasm32"))]
    Compress,
    #[cfg(not(target_arch = "wasm32"))]
    Extract,
    DesktopMenu,
    Settings,
    About,
    ConfirmQuit,
    Quit,
    Help,
    Other,
    Refresh,
    Discard,
    Rename,
    SaveAs,
    OpenWith,
    Properties,
    Delete,
}
pub struct Desk {
    pub wins: Vec<Window>,
    pub area: Rect,
    pub store: Store,
    pub base: Location,
    #[cfg(not(target_arch = "wasm32"))]
    pub tx: SyncSender<Msg>,
    #[cfg(not(target_arch = "wasm32"))]
    pub dialog: Option<crate::dialog::Dialog>,
    #[cfg(not(target_arch = "wasm32"))]
    pub connecting: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub session: u64,
    pub status: String,
    pub menu: Option<Menu>,
    pub tiling: Option<TilePicker>,
    pub deleting: Option<DeleteRequest>,
    pub prompt: Option<(Action, String)>,
    pub address: Option<crate::input::Address>,
    pub drag: Option<Drag>,
    pub pointer: Position,
    pub copying: Option<Arc<AtomicBool>>,
    pub transfer: String,
    pub clip: String,
    pub clipboard: Vec<Location>,
    pub theme: crate::theme::Theme,
    #[cfg(not(target_arch = "wasm32"))]
    pub plugins: Vec<crate::apps::Plugin>,
    pub chooser: Option<crate::apps::OpenWith>,
    pub slow: bool,
    pub confirm_quit: bool,
    pub quit: bool,
    pub picker: Picker,
    pub pixels: crate::media::Pixels,
    pub thumbs: HashMap<Location, Option<Media>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub thumbnails: crate::media::Thumbnails,
    pub serial: u64,
    pub last: Option<(u64, Position, crate::input::ClickTime)>,
}
pub fn new_desk(
    base: Location,
    store: Store,
    #[cfg(not(target_arch = "wasm32"))] tx: SyncSender<Msg>,
    picker: Picker,
    area: Rect,
    theme: theme::Theme,
) -> Result<Desk> {
    let mut d = Desk {
        wins: Vec::new(),
        area,
        store,
        base,
        #[cfg(not(target_arch = "wasm32"))]
        tx,
        #[cfg(not(target_arch = "wasm32"))]
        dialog: None,
        #[cfg(not(target_arch = "wasm32"))]
        connecting: false,
        #[cfg(not(target_arch = "wasm32"))]
        session: 0,
        status: "F1 Help".into(),
        menu: None,
        tiling: None,
        deleting: None,
        prompt: None,
        address: None,
        drag: None,
        pointer: Position::default(),
        clipboard: vec![],
        theme,
        #[cfg(not(target_arch = "wasm32"))]
        plugins: Vec::new(),
        chooser: None,
        slow: !cfg!(target_arch = "wasm32")
            && (std::env::var_os("SSH_CONNECTION").is_some()
                || std::env::var_os("SSH_TTY").is_some()),
        confirm_quit: false,
        quit: false,
        picker,
        pixels: Default::default(),
        thumbs: Default::default(),
        #[cfg(not(target_arch = "wasm32"))]
        thumbnails: Default::default(),
        copying: None,
        transfer: String::new(),
        clip: String::new(),
        serial: 0,
        last: None,
    };
    // A remote listing must start after Msg::Restarted installs this desk.
    let tab = Tab::load(&d.store, d.base.clone(), false, SortBy::Name)?;
    d.push(App::Files(Browser {
        tabs: vec![tab],
        current: 0,
    }));
    Ok(d)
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
impl Desk {
    pub fn desktop(&self) -> Rect {
        Rect::new(
            0,
            1,
            self.area.width.max(32),
            self.area.height.saturating_sub(2).max(10),
        )
    }
    pub fn top(&self) -> Option<usize> {
        self.wins.iter().rposition(|w| !w.hidden)
    }
    pub fn bring(&mut self, i: usize) {
        let mut w = self.wins.remove(i);
        w.hidden = false;
        self.wins.push(w);
    }
    pub fn push(&mut self, app: App) {
        let a = self.desktop();
        let rect = if let Some(size) = app.fixed_size() {
            let rect = centered(a, size);
            if let Some(i) = self
                .wins
                .iter()
                .position(|w| std::mem::discriminant(&w.app) == std::mem::discriminant(&app))
            {
                self.wins[i].rect = rect;
                self.bring(i);
                return;
            }
            rect
        } else {
            let n = self.wins.len() as u16 % 5;
            let (w, h) = match app {
                App::Properties(..) => (68, 13),
                _ => (
                    (a.width * 4 / 5).clamp(50, 104),
                    (a.height * 4 / 5).clamp(14, 35),
                ),
            };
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
        self.menu = None;
        self.drag = None;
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
    pub fn dir(&self) -> Location {
        if let Some(i) = self.top()
            && let App::Files(b) = &self.wins[i].app
        {
            return b.tab().dir.clone();
        }
        self.base.clone()
    }
    pub fn navigate_address(&mut self, input: String) -> Result<()> {
        let dir = self.dir();
        #[cfg(not(target_arch = "wasm32"))]
        if dir.remote {
            let i = self.top().unwrap();
            if let App::Files(b) = &mut self.wins[i].app {
                b.active().loading = Some(Directory::request(
                    &self.store,
                    &self.tx,
                    dir,
                    Some(input),
                    None,
                ));
            }
            return Ok(());
        }
        let target = self.store.resolve_dir(&dir, &input)?;
        self.navigate(target)
    }
    pub fn navigate(&mut self, loc: Location) -> Result<()> {
        let i = self.top().unwrap();
        let body = self.wins[i].body();
        if let App::Files(b) = &mut self.wins[i].app {
            let mut next = Tab::load(&self.store, loc, b.tab().grid, b.tab().sort)?;
            #[cfg(not(target_arch = "wasm32"))]
            if next.dir.remote {
                next.loading = Some(Directory::request(
                    &self.store,
                    &self.tx,
                    next.dir.clone(),
                    None,
                    None,
                ));
            }
            if next.dir.is_pc() {
                next.focus = next
                    .items
                    .iter()
                    .position(|e| b.tab().dir.path.starts_with(&e.loc.path))
                    .unwrap_or(0);
                next.reveal(body);
            }
            *b.active() = next;
        }
        Ok(())
    }
    pub fn refresh(&mut self, dir: &Location) -> Result<()> {
        self.refresh_dir(dir, None)
    }
    pub fn refresh_dir(
        &mut self,
        dir: &Location,
        renamed: Option<(&Location, &Location)>,
    ) -> Result<()> {
        self.thumbs
            .retain(|loc, _| loc.parent().as_ref() != Some(dir));
        #[cfg(not(target_arch = "wasm32"))]
        if dir.remote {
            let mut token = None;
            for win in &mut self.wins {
                if let App::Files(b) = &mut win.app {
                    for tab in &mut b.tabs {
                        if tab.dir == *dir {
                            tab.loading = Some(
                                token
                                    .get_or_insert_with(|| {
                                        Directory::request(
                                            &self.store,
                                            &self.tx,
                                            dir.clone(),
                                            None,
                                            renamed,
                                        )
                                    })
                                    .clone(),
                            );
                        }
                    }
                }
            }
            return Ok(());
        }
        self.apply_directory(dir, renamed, None, None)
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn directory_ready(&mut self, load: Directory) -> Result<bool> {
        let Some(token) = load.token.upgrade() else {
            return Ok(false);
        };
        match load.result {
            Ok((dir, items)) => {
                let renamed = load.renamed.as_ref().map(|(a, b)| (a, b));
                self.apply_directory(&dir, renamed, Some(&token), Some(items))?;
                Ok(true)
            }
            Err(err) => {
                for win in &mut self.wins {
                    if let App::Files(b) = &mut win.app {
                        for tab in &mut b.tabs {
                            if tab.loading.as_ref().is_some_and(|p| Arc::ptr_eq(p, &token)) {
                                tab.loading = None;
                            }
                        }
                    }
                }
                Err(err)
            }
        }
    }
    fn apply_directory(
        &mut self,
        dir: &Location,
        renamed: Option<(&Location, &Location)>,
        token: Option<&Arc<()>>,
        mut results: Option<Vec<Entry>>,
    ) -> Result<()> {
        let mut snapshots: HashMap<SortBy, Arc<Vec<Entry>>> = HashMap::new();
        for win in &mut self.wins {
            let body = win.body();
            if let App::Files(b) = &mut win.app {
                for tab in &mut b.tabs {
                    let matched = match token {
                        Some(token) => tab.loading.as_ref().is_some_and(|p| Arc::ptr_eq(p, token)),
                        None => tab.dir == *dir,
                    };
                    if matched {
                        tab.loading = None;
                        if tab.dir != *dir {
                            *tab = Tab::load(&self.store, dir.clone(), tab.grid, tab.sort)?;
                        }
                        if !snapshots.contains_key(&tab.sort) {
                            let mut items = match snapshots.values().next() {
                                Some(prior) => prior.as_ref().clone(),
                                None => match results.take() {
                                    Some(items) => items,
                                    None => self.store.list(dir)?,
                                },
                            };
                            if !dir.is_pc() {
                                tab.sort.apply(&mut items);
                            }
                            snapshots.insert(tab.sort, Arc::new(items));
                        }
                        let visible = tab.range(body).contains(&tab.focus);
                        let items = snapshots[&tab.sort].clone();
                        if let Some(old) = tab.item(tab.focus) {
                            let target = match renamed {
                                Some((from, to)) if *from == old.loc => to,
                                _ => &old.loc,
                            };
                            tab.focus =
                                items
                                    .iter()
                                    .position(|e| e.loc == *target)
                                    .unwrap_or_else(|| {
                                        // The deleted entry's insertion point is its next surviving neighbour.
                                        tab.sort
                                            .insertion_point(&items, old)
                                            .min(items.len().saturating_sub(1))
                                    });
                        }
                        tab.items = items;
                        if let Some(find) = &mut tab.find {
                            find.update(&tab.items);
                            tab.focus = find
                                .hits
                                .partition_point(|&index| index < tab.focus)
                                .min(find.hits.len().saturating_sub(1));
                        }
                        let (cols, rows, _) = tab.layout(body);
                        let last = tab.len().div_ceil(cols).saturating_sub(rows);
                        tab.offset = (tab.offset / cols).min(last) * cols;
                        if visible {
                            tab.reveal(body);
                        }
                        tab.selected.clear();
                    }
                }
            }
        }
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    pub fn copy(&mut self, files: Vec<Location>, dir: Location) -> Result<()> {
        ensure!(!files.is_empty(), "Select files first");
        for file in &files {
            self.store.copy(file, &dir)?;
        }
        self.refresh(&dir)?;
        self.status = format!("Copied {} file(s)", files.len());
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn copy(&mut self, files: Vec<Location>, dir: Location) -> Result<()> {
        ensure!(!files.is_empty(), "Select files first");
        ensure!(self.copying.is_none(), "One transfer is already running");
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, store) = (self.tx.clone(), self.store.clone());
        self.transfer = "Copying · F12 cancel".into();
        self.copying = Some(cancel.clone());
        std::thread::spawn(move || {
            let mut last = std::time::Instant::now();
            let result = files.iter().enumerate().try_for_each(|(i, file)| {
                store
                    .copy(file, &dir, |done, size| {
                        ensure!(
                            !cancel.load(std::sync::atomic::Ordering::Relaxed),
                            "Cancelled"
                        );
                        if last.elapsed().as_millis() >= 120 {
                            tx.send(Msg::Progress(format!(
                                "Copy {}/{} · {:.0}% · F12 cancel",
                                i + 1,
                                files.len(),
                                100. * done as f64 / size.max(1) as f64
                            )))
                            .map_err(|_| anyhow::anyhow!("Desktop closed"))?;
                            last = std::time::Instant::now();
                        }
                        Ok(())
                    })
                    .map(|_| ())
                    .map_err(|e| anyhow::anyhow!("{} · {e:#} · {i} copied", file.name()))
            });
            let _ = tx.send(Msg::Copied(dir, result.map(|_| files.len())));
        });
        Ok(())
    }
    pub fn finish_delete(&mut self, confirm: bool) -> Result<()> {
        let request = self.deleting.take().unwrap();
        if !confirm {
            return Ok(());
        }
        let mut removed = 0;
        for loc in &request.targets {
            if let Err(e) = self.store.delete(loc) {
                self.refresh(&request.folder)?;
                anyhow::bail!("{} · {e:#} · {removed} deleted", loc.name())
            }
            removed += 1;
            self.clipboard.retain(|c| !c.starts_with(loc));
        }
        self.refresh(&request.folder)?;
        self.status = format!("Deleted {removed} item(s)");
        Ok(())
    }
    pub fn action(&mut self, op: Action) -> Result<()> {
        use Action::*;
        self.menu = None;
        self.drag = None;
        match op {
            New | Other => {
                let mut dir = self.dir();
                if op == Other {
                    dir = if dir.remote {
                        Location {
                            remote: false,
                            path: std::env::current_dir()?,
                        }
                    } else if self.store.0.is_some() {
                        self.base.clone()
                    } else {
                        self.status = "Use --remote to connect an SFTP host".into();
                        return Ok(());
                    }
                }
                let tab = crate::desk::Tab::load(&self.store, dir, false, SortBy::Name)?;
                #[cfg(not(target_arch = "wasm32"))]
                let tab = if tab.dir.remote {
                    let loading = Some(Directory::request(
                        &self.store,
                        &self.tx,
                        tab.dir.clone(),
                        None,
                        None,
                    ));
                    crate::desk::Tab { loading, ..tab }
                } else {
                    tab
                };
                self.push(App::Files(Browser {
                    tabs: vec![tab],
                    current: 0,
                }));
            }
            Shell => {
                let dir = self.dir();
                ensure!(!dir.is_pc(), "Open a drive first");
                #[cfg(target_arch = "wasm32")]
                let shell = crate::shell::Shell::new(dir, self.store.clone());
                #[cfg(not(target_arch = "wasm32"))]
                let shell = {
                    let host = if dir.remote {
                        Some(&self.store.0.as_ref().unwrap().profile)
                    } else {
                        None
                    };
                    crate::shell::Shell::spawn(self.serial + 1, &dir.path, host, self.tx.clone())?
                };
                self.push(App::Terminal(Box::new(shell)))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Remote => {
                self.dialog = Some(crate::dialog::Dialog::remote(
                    self.store.0.as_ref().map(|r| r.profile.address.as_str()),
                )?)
            }
            DesktopMenu => {
                let actions = vec![
                    ("Theme         F6", Settings),
                    ("Help          F1", Help),
                    ("About", About),
                    ("Quit", ConfirmQuit),
                ];
                self.menu = Some(Menu {
                    rect: Rect::new(0, 1, 18, actions.len() as u16),
                    actions,
                });
            }
            About => self.push(App::About),
            Help => self.push(App::Help(0)),
            Settings => self.push(App::Settings),
            ConfirmQuit => self.confirm_quit = true,
            Quit => {
                ensure!(
                    !self.wins.iter().any(Window::dirty),
                    "Unsaved edits · save or discard before quitting"
                );
                ensure!(
                    self.copying.is_none(),
                    "Transfer in progress · F12 to cancel"
                );
                self.quit = true
            }
            Tile | ChooseTiles => {
                let ids: Vec<_> = self
                    .wins
                    .iter()
                    .rev()
                    .filter(|w| !w.hidden && w.app.fixed_size().is_none())
                    .map(|w| w.id)
                    .collect();
                let selected: Vec<_> = ids.iter().take(2).copied().collect();
                if op == ChooseTiles && ids.len() > 2 {
                    self.tiling = Some(TilePicker {
                        ids,
                        selected,
                        cursor: 0,
                    });
                } else {
                    self.tile(&selected)?;
                }
            }
            _ => {
                let Some(i) = self.top() else { return Ok(()) };
                let a = self.desktop();
                let w = &mut self.wins[i];
                match op {
                    Max if w.app.fixed_size().is_some() => (),
                    Max => {
                        w.rect = if let Some(r) = w.restore.take() {
                            fit(r, a)
                        } else {
                            w.restore = Some(w.rect);
                            a
                        }
                    }
                    Min => w.hidden = true,
                    Close | Discard => {
                        if op == Close && w.dirty() {
                            self.prompt = Some((Discard, String::new()));
                            return Ok(());
                        }
                        self.wins.remove(i);
                    }
                    _ => {
                        let App::Files(b) = &mut w.app else {
                            return Ok(());
                        };
                        let t = b.tab();
                        if t.dir.is_pc() && !matches!(op, Open | Tab | Refresh) {
                            return Ok(());
                        }
                        match op {
                            Open => {
                                if let Some(e) = t.item(t.focus) {
                                    let loc = e.loc.clone();
                                    let dir = e.dir;
                                    self.open(loc, dir)?
                                }
                            }
                            Parent => {
                                if let Some(parent) = t.dir.parent() {
                                    return self.navigate(parent);
                                }
                                #[cfg(windows)]
                                if !t.dir.remote && t.dir.path.has_root() {
                                    self.navigate(Location::computer())?;
                                }
                            }
                            Sort(order) => b.active().reorder(order)?,
                            Grid => {
                                let r = w.rect;
                                let t = b.active();
                                t.grid = !t.grid;
                                t.reveal(Rect::new(0, 0, r.width - 2, r.height - 4))
                            }
                            Tab => {
                                let (focus, offset) =
                                    t.find.as_ref().map_or((t.focus, t.offset), |f| f.origin);
                                let t = crate::desk::Tab {
                                    dir: t.dir.clone(),
                                    items: t.items.clone(),
                                    loading: t.loading.clone(),
                                    grid: t.grid,
                                    sort: t.sort,
                                    find: None,
                                    offset,
                                    focus,
                                    selected: BTreeSet::new(),
                                };
                                b.tabs.push(t);
                                b.current = b.tabs.len() - 1
                            }
                            Copy => {
                                self.clipboard = t.files();
                                self.status = format!(
                                    "{} selected · Ctrl+V to copy here",
                                    self.clipboard.len()
                                )
                            }
                            Paste => {
                                let dir = t.dir.clone();
                                self.copy(self.clipboard.clone(), dir)?
                            }
                            Refresh => {
                                let d = t.dir.clone();
                                self.refresh(&d)?
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            Download | Compress | Extract => {
                                self.dialog = Some(crate::dialog::Dialog::files(op, t)?);
                            }
                            Delete => {
                                let targets = t.files();
                                if targets.is_empty() {
                                    return Ok(());
                                }
                                let folder = t.dir.clone();
                                for win in &self.wins {
                                    if let App::Text(path, _) = &win.app
                                        && win.dirty()
                                        && targets.iter().any(|loc| path.starts_with(loc))
                                    {
                                        anyhow::bail!(
                                            "Save or discard edits to {} first",
                                            path.name()
                                        )
                                    }
                                }
                                self.deleting = Some(DeleteRequest { folder, targets });
                            }
                            Properties => {
                                if let Some(item) = t.item(t.focus) {
                                    let loc = item.loc.clone();
                                    let info = self.store.properties(&loc)?;
                                    #[cfg(not(target_arch = "wasm32"))]
                                    if let Some(scan) = &info.scan {
                                        let token = Arc::downgrade(scan);
                                        let (tx, store, folder, id) = (
                                            self.tx.clone(),
                                            self.store.clone(),
                                            loc.clone(),
                                            self.serial + 1,
                                        );
                                        std::thread::spawn(move || {
                                            let result = store.folder_size(folder, &token);
                                            if token.strong_count() > 0 {
                                                let _ = tx.send(Msg::FolderSize(id, result));
                                            }
                                        });
                                    }
                                    self.push(App::Properties(loc, Box::new(info)));
                                }
                            }
                            OpenWith => {
                                if let Some(item) = t.item(t.focus)
                                    && !item.dir
                                {
                                    let loc = item.loc.clone();
                                    self.choose_app(loc)
                                }
                            }
                            Rename => {
                                if let Some(item) = t.item(t.focus) {
                                    ensure!(!item.dir, "Rename regular files here");
                                    self.prompt = Some((op, item.name.clone()));
                                }
                            }
                            Folder | File => self.prompt = Some((op, String::new())),
                            _ => (),
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
