use super::*;
#[cfg(not(target_arch = "wasm32"))]
const QUICK_LIMIT: usize = 256;
type Snapshots = HashMap<SortBy, Arc<Vec<Entry>>>;
fn snapshots(dir: &Location, items: Vec<Entry>, orders: Vec<SortBy>) -> Snapshots {
    let mut map = Snapshots::new();
    let mut orders = orders.into_iter();
    let first = orders.next().unwrap();
    for order in orders {
        let mut batch = items.clone();
        order.apply(&mut batch);
        map.insert(order, Arc::new(batch));
    }
    let mut items = items;
    if !dir.is_pc() {
        first.apply(&mut items);
    }
    map.insert(first, Arc::new(items));
    map
}
#[cfg(not(target_arch = "wasm32"))]
enum Listing {
    Read {
        address: Option<String>,
        orders: Vec<SortBy>,
    },
    Sort(Arc<Vec<Entry>>, SortBy),
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Directory {
    token: std::sync::Weak<()>,
    result: Result<(Location, Snapshots)>,
    reorder: Option<SortBy>,
    renamed: Option<(Location, Location)>,
}
#[cfg(not(target_arch = "wasm32"))]
impl Directory {
    fn request(
        workers: &crate::jobs::Workers,
        store: &Store,
        tx: &SyncSender<Msg>,
        dir: Location,
        listing: Listing,
        renamed: Option<(&Location, &Location)>,
    ) -> Result<Arc<()>> {
        // The last tab losing its token cancels obsolete directory batches.
        let pending = Arc::new(());
        let token = Arc::downgrade(&pending);
        let (store, tx) = (store.clone(), tx.clone());
        let reorder = match &listing {
            Listing::Sort(_, order) => Some(*order),
            _ => None,
        };
        let renamed = renamed.map(|(a, b)| (a.clone(), b.clone()));
        workers.submit(
            &pending,
            std::time::Duration::from_secs(90),
            move |task| {
                let (target, items, orders) = match listing {
                    Listing::Read { address, orders } => {
                        let target = match address {
                            Some(input) => store.resolve_dir(&dir, &input)?,
                            None => dir,
                        };
                        let items = store.list_until(&target, || task.check().is_err());
                        task.check()?;
                        (target, items?, orders)
                    }
                    Listing::Sort(items, order) => (dir, Arc::unwrap_or_clone(items), vec![order]),
                };
                let sorted = snapshots(&target, items, orders);
                task.check()?;
                Ok((target, sorted))
            },
            move |result| {
                let _ = tx.send(Msg::Directory(Self {
                    token,
                    reorder,
                    result,
                    renamed,
                }));
            },
        )?;
        Ok(pending)
    }
}

impl Desk {
    pub fn dir(&self) -> Location {
        if let Some(i) = self.wm.top()
            && let App::Files(b) = &self.wm.wins[i].app
        {
            return b.tab().dir.clone();
        }
        self.connection.base.clone()
    }
    pub fn navigate_address(&mut self, input: String) -> Result<()> {
        let dir = self.dir();
        #[cfg(not(target_arch = "wasm32"))]
        if dir.remote {
            let i = self.wm.top().unwrap();
            if let App::Files(b) = &mut self.wm.wins[i].app {
                b.active().loading = Some(Directory::request(
                    &self.workers,
                    &self.connection.store,
                    &self.tx,
                    dir,
                    Listing::Read {
                        address: Some(input),
                        orders: vec![b.tab().sort],
                    },
                    None,
                )?);
            }
            return Ok(());
        }
        let target = self.connection.store.resolve_dir(&dir, &input)?;
        self.navigate(target)
    }
    pub(super) fn read_tab(&self, dir: Location, grid: bool, sort: SortBy) -> Result<Tab> {
        #[cfg(target_arch = "wasm32")]
        let mut items = self.connection.store.list(&dir)?;
        #[cfg(not(target_arch = "wasm32"))]
        let Some(mut items) = self.connection.store.quick_list(&dir, QUICK_LIMIT)? else {
            let mut tab = Tab::new(dir, grid, sort, Vec::new());
            tab.loading = Some(Directory::request(
                &self.workers,
                &self.connection.store,
                &self.tx,
                tab.dir.clone(),
                Listing::Read {
                    address: None,
                    orders: vec![sort],
                },
                None,
            )?);
            return Ok(tab);
        };
        if !dir.is_pc() {
            sort.apply(&mut items);
        }
        Ok(Tab::new(dir, grid, sort, items))
    }
    pub fn navigate(&mut self, loc: Location) -> Result<()> {
        let i = self.wm.top().unwrap();
        let body = self.wm.wins[i].body();
        if let App::Files(b) = &self.wm.wins[i].app {
            let mut next = self.read_tab(loc, b.tab().grid, b.tab().sort)?;
            if next.dir.is_pc() {
                next.focus = next
                    .items
                    .iter()
                    .position(|e| b.tab().dir.path.starts_with(&e.loc.path))
                    .unwrap_or(0);
                next.reveal(body);
            }
            if let App::Files(b) = &mut self.wm.wins[i].app {
                *b.active() = next;
            }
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
        self.render
            .thumbs
            .retain(|loc, _| loc.parent().as_ref() != Some(dir));
        let mut orders = Vec::new();
        for w in &self.wm.wins {
            if let App::Files(b) = &w.app {
                for t in &b.tabs {
                    if t.dir == *dir && !orders.contains(&t.sort) {
                        orders.push(t.sort);
                    }
                }
            }
        }
        if orders.is_empty() {
            return Ok(());
        }
        #[cfg(target_arch = "wasm32")]
        let items = self.connection.store.list(dir)?;
        #[cfg(not(target_arch = "wasm32"))]
        let Some(items) = self.connection.store.quick_list(dir, QUICK_LIMIT)? else {
            let token = Directory::request(
                &self.workers,
                &self.connection.store,
                &self.tx,
                dir.clone(),
                Listing::Read {
                    address: None,
                    orders,
                },
                renamed,
            )?;
            for win in &mut self.wm.wins {
                if let App::Files(b) = &mut win.app {
                    for tab in &mut b.tabs {
                        if tab.dir == *dir {
                            tab.loading = Some(token.clone());
                        }
                    }
                }
            }
            return Ok(());
        };
        self.apply_directory(dir, renamed, None, snapshots(dir, items, orders), None);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn directory_ready(&mut self, load: Directory) -> Result<bool> {
        let Some(token) = load.token.upgrade() else {
            return Ok(false);
        };
        match load.result {
            Ok((dir, items)) => {
                let renamed = load.renamed.as_ref().map(|(a, b)| (a, b));
                self.apply_directory(&dir, renamed, Some(&token), items, load.reorder);
                Ok(true)
            }
            Err(err) => {
                for win in &mut self.wm.wins {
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
        snapshots: Snapshots,
        reorder: Option<SortBy>,
    ) {
        let top = self.wm.top().map(|i| self.wm.wins[i].id);
        for win in &mut self.wm.wins {
            let body = win.body();
            if let App::Files(b) = &mut win.app {
                for tab in &mut b.tabs {
                    let matched = match token {
                        Some(token) => tab.loading.as_ref().is_some_and(|p| Arc::ptr_eq(p, token)),
                        None => tab.dir == *dir,
                    };
                    if matched {
                        tab.loading = None;
                        if top == Some(win.id)
                            && matches!(&self.overlay,Overlay::Menu(m) if !m.desktop)
                        {
                            self.overlay = Overlay::None;
                        }
                        if let Some(order) = reorder {
                            tab.install_order(order, snapshots[&order].clone());
                            continue;
                        }
                        if tab.dir != *dir {
                            *tab = Tab::new(dir.clone(), tab.grid, tab.sort, Vec::new());
                        }
                        tab.install_snapshot(snapshots[&tab.sort].clone(), body, renamed);
                    }
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn copy(&mut self, files: Vec<Location>, dir: Location) -> Result<()> {
        ensure!(!files.is_empty(), "Select files first");
        for file in &files {
            self.connection.store.copy(file, &dir)?;
        }
        self.refresh(&dir)?;
        self.status = format!("Copied {} file(s)", files.len());
        Ok(())
    }
    pub fn open_files(&mut self, dir: Location) -> Result<()> {
        let tab = self.read_tab(dir, false, SortBy::Name)?;
        self.wm.push(App::Files(Browser {
            tabs: vec![tab],
            current: 0,
        }));
        Ok(())
    }

    pub(super) fn file_action(&mut self, op: Action) -> Result<()> {
        use Action::*;
        let Some(i) = self.wm.top() else {
            return Ok(());
        };
        let w = &mut self.wm.wins[i];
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
            Sort(order) if order == t.sort => (),
            Sort(order) => {
                t.check_sort(order)?;
                #[cfg(not(target_arch = "wasm32"))]
                if t.items.len() > QUICK_LIMIT {
                    let token = Directory::request(
                        &self.workers,
                        &self.connection.store,
                        &self.tx,
                        t.dir.clone(),
                        Listing::Sort(t.items.clone(), order),
                        None,
                    )?;
                    b.active().loading = Some(token);
                    return Ok(());
                }
                let mut items = t.items.as_ref().clone();
                order.apply(&mut items);
                b.active().install_order(order, Arc::new(items));
            }
            Grid => {
                let r = w.rect;
                let t = b.active();
                t.grid = !t.grid;
                t.reveal(Rect::new(0, 0, r.width - 2, r.height - 4))
            }
            Tab => {
                let (focus, offset) = t.find.as_ref().map_or((t.focus, t.offset), |f| f.origin);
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
                self.files.clipboard = t.files();
                self.status = format!(
                    "{} selected · Ctrl+V to copy here",
                    self.files.clipboard.len()
                )
            }
            Paste => {
                let dir = t.dir.clone();
                self.command(Command::Transfer(self.files.clipboard.clone(), dir))?
            }
            Refresh => {
                let d = t.dir.clone();
                self.refresh(&d)?
            }
            #[cfg(not(target_arch = "wasm32"))]
            Download | Compress | Extract => {
                self.overlay = Overlay::Dialog(crate::dialog::Dialog::files(op, t)?);
            }
            Delete => {
                let targets = t.files();
                if targets.is_empty() {
                    return Ok(());
                }
                let folder = t.dir.clone();
                for win in &self.wm.wins {
                    if let App::Text(path, _) = &win.app
                        && win.dirty()
                        && targets.iter().any(|loc| path.starts_with(loc))
                    {
                        anyhow::bail!("Save or discard edits to {} first", path.name())
                    }
                }
                self.overlay = Overlay::Delete(DeleteRequest { folder, targets });
            }
            Properties => {
                if let Some(item) = t.item(t.focus) {
                    let loc = item.loc.clone();
                    #[cfg(not(target_arch = "wasm32"))]
                    return self.launch(loc, crate::apps::Handler::Properties);
                    #[cfg(target_arch = "wasm32")]
                    {
                        let info = self.connection.store.properties(&loc)?;
                        self.wm.push(App::Properties(loc, Box::new(info)));
                    }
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
                    self.overlay =
                        Overlay::Prompt((Prompt::Rename(item.loc.clone()), item.name.clone()));
                }
            }
            Folder | File => {
                self.overlay = Overlay::Prompt((
                    Prompt::Create {
                        dir: t.dir.clone(),
                        source: w.id,
                        file: op == File,
                    },
                    String::new(),
                ))
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
