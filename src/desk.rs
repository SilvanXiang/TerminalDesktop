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
    sync::Arc,
};

mod changes;
mod commands;
#[cfg(not(target_arch = "wasm32"))]
mod events;
mod files;
mod windows;
pub use crate::apps::{
    App,
    files::{Browser, SortBy, Tab},
    photo,
};
pub use commands::*;
#[cfg(not(target_arch = "wasm32"))]
pub use files::Directory;
pub use windows::*;
pub enum Drag {
    #[cfg(not(target_arch = "wasm32"))]
    Divider,
    Move(u16, u16),
    Resize,
    Pan(Position, crate::zoom::Zoom),
    Text,
    Select(Position),
    Copy(Position, Vec<Location>),
}
#[derive(Clone)]
pub enum Prompt {
    Rename(Location),
    Create {
        dir: Location,
        source: u64,
        file: bool,
    },
    SaveAs(u64),
    Discard(u64),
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
    pub desktop: bool,
    pub rect: Rect,
    pub actions: Vec<(&'static str, Action)>,
}

#[derive(Default)]
pub enum Overlay {
    #[default]
    None,
    Menu(Menu),
    Tiles(TilePicker),
    Delete(DeleteRequest),
    Quit,
    Prompt((Prompt, String)),
    Address(crate::input::Address),
    Chooser(crate::apps::OpenWith),
    #[cfg(not(target_arch = "wasm32"))]
    Dialog(crate::dialog::Dialog),
    #[cfg(not(target_arch = "wasm32"))]
    Quick(crate::quick::Quick),
}
impl Overlay {
    pub fn idle(&self) -> bool {
        matches!(self, Self::None)
    }
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}
#[derive(Default)]
pub struct Interaction {
    pub bar_focus: Option<(bool, usize)>,
    pub menu_row: usize,
    pub drag: Option<Drag>,
    pub pointer: Position,
    pub last: Option<(u64, Position, crate::input::ClickTime)>,
}
#[derive(Default)]
pub struct AppState {
    pub theme: theme::Theme,
    pub clip: String,
    #[cfg(not(target_arch = "wasm32"))]
    pub settings: crate::settings::Settings,
    #[cfg(not(target_arch = "wasm32"))]
    pub plugins: Vec<crate::apps::Plugin>,
}
#[derive(Default)]
pub struct FileOps {
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<changes::PendingChange>,
    pub clipboard: Vec<Location>,
    #[cfg(not(target_arch = "wasm32"))]
    pub queue: crate::transfer::Queue,
}
pub struct RenderState {
    pub picker: Picker,
    pub pixels: crate::media::Pixels,
    #[cfg(not(target_arch = "wasm32"))]
    pub mark: Option<(theme::Theme, Box<Media>)>,
    pub thumbs: HashMap<Location, Option<Media>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub thumbnails: crate::media::Thumbnails,
}
pub struct Session {
    pub store: Store,
    pub base: Location,
    pub slow: bool,
    #[cfg(not(target_arch = "wasm32"))]
    connecting: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub generation: u64,
}
impl Session {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn connecting(&self) -> bool {
        self.connecting
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn begin_connection(
        &mut self,
        profile: crate::remote::Profile,
        reconnect: bool,
        tx: SyncSender<Msg>,
    ) -> Result<()> {
        ensure!(!self.connecting, "Connection in progress");
        std::thread::Builder::new().spawn(move || {
            let _ = tx.send(Msg::Connected(crate::remote::Connection::open(
                profile, reconnect,
            )));
        })?;
        self.connecting = true;
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn host(&self) -> Option<&str> {
        self.store.0.as_ref().map(|s| s.profile.address.as_str())
    }

    pub fn mode(&self) -> &'static str {
        if cfg!(target_arch = "wasm32") {
            "DEMO"
        } else if self.store.0.is_some() {
            "SFTP"
        } else if self.slow {
            "SSH"
        } else {
            "LOCAL"
        }
    }
    pub fn title(&self, app: &App, title: String) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        if let (App::Files(b), Some(server)) = (app, self.host()) {
            let host = if b.tab().dir.remote { server } else { "Local" };
            return format!("{host} · {title}");
        }
        #[cfg(target_arch = "wasm32")]
        let _ = app;
        title
    }
}
pub struct Desk {
    pub wm: WindowManager,
    pub interaction: Interaction,
    pub connection: Session,
    pub apps: AppState,
    pub files: FileOps,
    pub render: RenderState,
    pub overlay: Overlay,
    #[cfg(not(target_arch = "wasm32"))]
    pub tx: SyncSender<Msg>,
    #[cfg(not(target_arch = "wasm32"))]
    pub workers: crate::jobs::Workers,
    pub status: String,
    pub quit: bool,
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
        wm: WindowManager {
            area,
            ..Default::default()
        },
        interaction: Default::default(),
        connection: Session {
            store,
            base,
            #[cfg(not(target_arch = "wasm32"))]
            connecting: false,
            #[cfg(not(target_arch = "wasm32"))]
            generation: 0,
            slow: !cfg!(target_arch = "wasm32")
                && (std::env::var_os("SSH_CONNECTION").is_some()
                    || std::env::var_os("SSH_TTY").is_some()),
        },
        apps: AppState {
            theme,
            ..Default::default()
        },
        files: Default::default(),
        render: RenderState {
            picker,
            pixels: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            mark: None,
            thumbs: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            thumbnails: Default::default(),
        },
        overlay: Overlay::None,
        #[cfg(not(target_arch = "wasm32"))]
        tx,
        #[cfg(not(target_arch = "wasm32"))]
        workers: Default::default(),
        status: String::new(),
        quit: false,
    };
    // CLI remote startup starts its request after settings are loaded.
    let tab = if d.connection.base.remote {
        Tab::new(d.connection.base.clone(), false, SortBy::Name, vec![])
    } else {
        d.read_tab(d.connection.base.clone(), false, SortBy::Name)?
    };
    d.wm.push(App::Files(Browser {
        tabs: vec![tab],
        current: 0,
    }));
    Ok(d)
}

impl Desk {
    pub fn resize(&mut self, w: u16, h: u16) {
        self.wm.resize(w, h);
        if matches!(self.overlay, Overlay::Menu(_)) {
            self.overlay = Overlay::None;
        }
        self.interaction.drag = None;
    }
}
