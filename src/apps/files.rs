//! Explorer data and geometry shared by keyboard, pointer and terminal rendering.
use crate::{
    fs::{Entry, Location},
    input::Address,
};
use anyhow::{Result, ensure};
use ratatui::layout::Rect;
use std::{collections::BTreeSet, sync::Arc};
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
    pub(crate) fn apply(self, items: &mut [Entry]) {
        use std::cmp::Reverse;
        if self == Self::Descending {
            items.sort_by_cached_key(|e| (!e.dir, Reverse(e.name.to_lowercase())));
        } else {
            items.sort_by_cached_key(|e| (!e.dir, Reverse(self.date(e)), e.name.to_lowercase()));
        }
    }
    pub(crate) fn insertion_point(self, items: &[Entry], old: &Entry) -> usize {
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

pub struct Tab {
    pub loading: Option<Arc<()>>,
    pub dir: Location,
    pub items: Arc<Vec<Entry>>,
    pub focus: usize,
    pub offset: usize,
    pub selected: BTreeSet<usize>,
    pub grid: bool,
    pub sort: SortBy,
    pub find: Option<FileSearch>,
}
impl Tab {
    pub fn new(dir: Location, grid: bool, sort: SortBy, items: Vec<Entry>) -> Self {
        Self {
            dir,
            items: Arc::new(items),
            loading: None,
            focus: 0,
            offset: 0,
            selected: BTreeSet::new(),
            grid,
            sort,
            find: None,
        }
    }
    pub(crate) fn install_snapshot(
        &mut self,
        items: Arc<Vec<Entry>>,
        body: Rect,
        renamed: Option<(&Location, &Location)>,
    ) {
        let visible = self.range(body).contains(&self.focus);

        if let Some(old) = self.item(self.focus) {
            let target = match renamed {
                Some((from, to)) if *from == old.loc => to,
                _ => &old.loc,
            };
            self.focus = items
                .iter()
                .position(|e| e.loc == *target)
                .unwrap_or_else(|| {
                    // The deleted entry's insertion point is its next surviving neighbour.
                    self.sort
                        .insertion_point(&items, old)
                        .min(items.len().saturating_sub(1))
                });
        }
        self.items = items;
        if let Some(find) = &mut self.find {
            find.update(&self.items);
            self.focus = find
                .hits
                .partition_point(|&index| index < self.focus)
                .min(find.hits.len().saturating_sub(1));
        }
        let (cols, rows, _) = self.layout(body);
        let last = self.len().div_ceil(cols).saturating_sub(rows);
        self.offset = (self.offset / cols).min(last) * cols;
        if visible {
            self.reveal(body);
        }
        self.selected.clear();
    }
    pub(crate) fn check_sort(&self, sort: SortBy) -> Result<()> {
        ensure!(self.loading.is_none(), "Directory is loading");
        if matches!(sort, SortBy::Created | SortBy::Modified) && !self.items.is_empty() {
            ensure!(
                self.items.iter().any(|e| sort.date(e).is_some()),
                "{sort:?} time is unavailable here"
            );
        }
        Ok(())
    }
    pub(crate) fn install_order(&mut self, sort: SortBy, items: Arc<Vec<Entry>>) {
        let marked: std::collections::HashSet<_> = self
            .selected
            .iter()
            .map(|&i| self.item(i).unwrap().loc.clone())
            .collect();
        self.items = items;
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
    #[cfg(not(target_arch = "wasm32"))]
    pub fn can_extract(&self) -> bool {
        self.selected.len() <= 1
            && self
                .item(self.focus)
                .is_some_and(|e| !e.dir && crate::archive::supported(&e.name))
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
pub struct FileSearch {
    pub field: Address,
    pub editing: bool,
    pub hits: Vec<usize>,
    pub origin: (usize, usize),
}
pub fn name_matches(name: &str, lower: &str) -> bool {
    if lower.is_empty() {
        return true;
    }
    if name.is_ascii() && lower.len() <= 16 {
        return name
            .as_bytes()
            .windows(lower.len())
            .any(|s| s.eq_ignore_ascii_case(lower.as_bytes()));
    }
    name.to_lowercase().contains(lower)
}
impl FileSearch {
    pub fn update(&mut self, items: &[crate::fs::Entry]) {
        let needle = self.field.text.to_lowercase();
        self.hits.clear();
        self.hits.extend(
            items
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| name_matches(&entry.name, &needle).then_some(i)),
        );
        self.origin.0 = self.origin.0.min(items.len().saturating_sub(1));
        self.origin.1 = self.origin.1.min(items.len().saturating_sub(1));
    }
}
pub struct TabStrip {
    pub first: usize,
    pub count: usize,
    pub width: u16,
    pub plus: u16,
}
impl TabStrip {
    pub fn new(b: &Browser, r: Rect) -> Self {
        let available = r.width - 5;
        let width = (available as usize / b.tabs.len()).clamp(8, 19) as u16;
        let capacity = (available / width) as usize;
        let first = b.current / capacity * capacity;
        let count = (b.tabs.len() - first).min(capacity);
        Self {
            first,
            count,
            width,
            plus: r.x + 1 + width * count as u16,
        }
    }
}
pub struct FileBar {
    pub view: Rect,
    pub sort: Rect,
    pub find: Rect,
    pub find_label: &'static str,
    pub view_label: &'static str,
    pub sort_label: &'static str,
}
impl FileBar {
    pub fn new(r: Rect, tab: &Tab) -> Self {
        use unicode_width::UnicodeWidthStr;
        let view_label = match (tab.dir.is_pc(), tab.grid, r.width < 46) {
            (true, _, _) => " Refresh",
            (_, true, true) => " ≡ ",
            (_, false, true) => " ▦ ",
            (_, true, false) => " ≡ List ",
            _ => " ▦ Grid ",
        };
        let sort_label = if tab.dir.is_pc() {
            ""
        } else {
            match tab.sort {
                SortBy::Name => " ▼ A-Z ",
                SortBy::Descending => " ▼ Z-A ",
                SortBy::Created => " ▼ Created ",
                SortBy::Modified => " ▼ Modified ",
            }
        };
        let mut end = r.right() - 1;
        let mut place = |width: u16| {
            end -= width;
            Rect::new(end, r.y + 2, width, 1)
        };
        let find_label = match (tab.find.is_some(), r.width < 46) {
            (true, _) => " × ",
            (_, true) => " ⌕ ",
            _ => " ⌕ Find ",
        };
        let view = place(view_label.width() as u16);
        let sort = place(sort_label.width() as u16);
        let find = place(find_label.width() as u16);
        Self {
            view,
            sort,
            find,
            find_label,
            view_label,
            sort_label,
        }
    }
}
