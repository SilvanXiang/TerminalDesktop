use super::*;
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
    CloseTab,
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
    #[cfg(not(target_arch = "wasm32"))]
    Quick,
    #[cfg(not(target_arch = "wasm32"))]
    Tasks,
    #[cfg(not(target_arch = "wasm32"))]
    Transfers,
    About,
    ConfirmQuit,
    Quit,
    Help,
    Other,
    Refresh,
    Rename,
    SaveAs,
    OpenWith,
    Properties,
    Delete,
}

pub enum Command {
    Action(Action),
    Address(String),
    CloseWindow(usize),
    Transfer(Vec<Location>, Location),
    Save,
    Submit(Prompt, String),
}
impl Desk {
    pub fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Action(op) => self.action(op),
            Command::Address(value) => {
                self.overlay = Overlay::Address(crate::input::Address::new(value));
                Ok(())
            }
            Command::CloseWindow(i) => self.close_window(i),
            Command::Transfer(files, dest) => {
                #[cfg(not(target_arch = "wasm32"))]
                return self.transfer_to(files, dest);
                #[cfg(target_arch = "wasm32")]
                return self.copy(files, dest);
            }
            Command::Save => self.save_editor(self.wm.top(), None),
            Command::Submit(op, value) => self.submit(op, value),
        }
    }
    pub fn action(&mut self, op: Action) -> Result<()> {
        use Action::*;
        if matches!(self.overlay, Overlay::Menu(_)) {
            self.overlay = Overlay::None;
        }
        self.interaction.bar_focus = None;
        self.interaction.menu_row = 0;
        self.interaction.drag = None;
        match op {
            #[cfg(not(target_arch = "wasm32"))]
            Other => return self.toggle_pair(),
            #[cfg(target_arch = "wasm32")]
            Other => return self.open_files(self.dir()),
            New => self.open_files(self.dir())?,
            Shell => {
                let dir = self.dir();
                ensure!(!dir.is_pc(), "Open a drive first");
                #[cfg(target_arch = "wasm32")]
                let shell = crate::shell::Shell::new(dir, self.connection.store.clone());
                #[cfg(not(target_arch = "wasm32"))]
                let shell = {
                    let host = if dir.remote {
                        Some(self.connection.store.0.as_ref().unwrap().profile.clone())
                    } else {
                        None
                    };
                    crate::shell::Shell::spawn(
                        self.wm.serial + 1,
                        dir.path,
                        host,
                        self.tx.clone(),
                        &self.workers,
                    )?
                };
                self.wm.push(App::Terminal(Box::new(shell)))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Remote => {
                self.overlay =
                    Overlay::Dialog(crate::dialog::Dialog::remote(self.connection.host())?)
            }
            DesktopMenu => {
                let actions = vec![
                    #[cfg(target_arch = "wasm32")]
                    ("Theme         F6", Settings),
                    #[cfg(not(target_arch = "wasm32"))]
                    ("Settings", Settings),
                    ("Help", Help),
                    ("About", About),
                    #[cfg(not(target_arch = "wasm32"))]
                    ("Quick Actions", Quick),
                    #[cfg(not(target_arch = "wasm32"))]
                    ("Task Manager", Tasks),
                    #[cfg(not(target_arch = "wasm32"))]
                    ("Transfers", Transfers),
                    ("Quit", ConfirmQuit),
                ];
                self.overlay = Overlay::Menu(Menu {
                    desktop: true,
                    rect: Rect::new(0, 1, 22, actions.len() as u16),
                    actions,
                });
            }
            About => self.wm.push(App::About),
            Help => self.wm.push(App::Help(0)),
            Settings => self.wm.push(App::Settings),
            #[cfg(not(target_arch = "wasm32"))]
            Quick => self.open_quick(),
            #[cfg(not(target_arch = "wasm32"))]
            Tasks => self.wm.push(App::Tasks(Box::default())),
            #[cfg(not(target_arch = "wasm32"))]
            Transfers => self.wm.push(App::Transfers),
            ConfirmQuit => self.overlay = Overlay::Quit,
            CloseTab => {
                if let Some(i) = self.wm.top()
                    && let App::Files(b) = &mut self.wm.wins[i].app
                    && b.tabs.len() > 1
                {
                    b.close_tab(b.current);
                    return Ok(());
                }
                return self.action(Action::Close);
            }
            Quit => {
                #[cfg(not(target_arch = "wasm32"))]
                self.files.ensure_idle()?;
                ensure!(
                    !self.wm.wins.iter().any(Window::dirty),
                    "Unsaved edits · save or discard before quitting"
                );
                self.quit = true
            }
            Tile | ChooseTiles => {
                let ids: Vec<_> = self
                    .wm
                    .wins
                    .iter()
                    .rev()
                    .filter(|w| !w.hidden && w.app.fixed_size().is_none())
                    .map(|w| w.id)
                    .collect();
                let selected: Vec<_> = ids.iter().take(2).copied().collect();
                if op == ChooseTiles && ids.len() > 2 {
                    self.overlay = Overlay::Tiles(TilePicker {
                        ids,
                        selected,
                        cursor: 0,
                    });
                } else {
                    self.wm.tile(&selected)?;
                }
            }
            Max | Min | Close => return self.window_action(op),
            Open | Parent | Sort(_) | Grid | Tab | Copy | Paste | Refresh | Delete | Properties
            | OpenWith | Rename | Folder | File => return self.file_action(op),
            #[cfg(not(target_arch = "wasm32"))]
            Download | Compress | Extract => return self.file_action(op),
            SaveAs => {
                #[cfg(not(target_arch = "wasm32"))]
                ensure!(
                    !self.files.changing(),
                    "File operation in progress · F12 cancel"
                );
                if let Some(i) = self.wm.top()
                    && let App::Text(loc, ed) = &self.wm.wins[i].app
                {
                    self.overlay = Overlay::Prompt((
                        Prompt::SaveAs(self.wm.wins[i].id),
                        if ed.readonly {
                            format!("{}.txt", loc.name())
                        } else {
                            String::new()
                        },
                    ));
                }
            }
        }
        Ok(())
    }
    fn window_action(&mut self, op: Action) -> Result<()> {
        use Action::*;
        let Some(i) = self.wm.top() else {
            return Ok(());
        };
        match op {
            Max => self.wm.maximize(i),
            Min => self.wm.minimize(i),
            Close => return self.close_window(i),
            _ => unreachable!(),
        }
        Ok(())
    }
    fn close_window(&mut self, i: usize) -> Result<()> {
        if self.wm.wins[i].dirty() {
            let id = self.wm.wins[i].id;
            self.wm.bring(i);
            self.overlay = Overlay::Prompt((Prompt::Discard(id), String::new()));
            return Ok(());
        }
        self.remove_window(i);
        Ok(())
    }
    pub(crate) fn remove_window(&mut self, i: usize) {
        if self.wm.top() == Some(i) {
            self.interaction.drag = None;
            self.interaction.last = None;
            if matches!(self.overlay, Overlay::Menu(_) | Overlay::Address(_)) {
                self.overlay = Overlay::None;
            }
        }
        let id = self.wm.remove(i);
        if matches!(&self.overlay,Overlay::Tiles(picker) if picker.ids.contains(&id)) {
            self.overlay = Overlay::None;
        }
    }
}
