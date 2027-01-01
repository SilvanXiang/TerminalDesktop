#[cfg(not(target_arch = "wasm32"))]
use crate::Msg;
pub mod files;
use crate::desk::Overlay;
use crate::{
    desk::{Browser, Desk},
    document,
    editor::Editor,
    fs::Location,
    media::{self, Media},
    shell::Shell,
};
use anyhow::{Result, ensure};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
mod plugin;
#[cfg(not(target_arch = "wasm32"))]
pub use plugin::Plugin;
#[derive(Default)]
pub struct Properties {
    pub kind: &'static str,
    pub size: Option<u64>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub scan: Option<std::sync::Arc<()>>,
    pub scroll: usize,
}
#[cfg(not(target_arch = "wasm32"))]
pub struct Pending {
    pub label: String,
    pub properties: bool,
    _owner: std::sync::Arc<()>,
}
pub enum App {
    #[cfg(not(target_arch = "wasm32"))]
    Loading(Location, Pending),
    Properties(Location, Box<Properties>),
    Files(Browser),
    Text(Location, Box<Editor>),
    Image(Location, Box<Media>),
    Terminal(Box<Shell>),
    Help(usize),
    Settings,
    #[cfg(not(target_arch = "wasm32"))]
    Tasks(Box<crate::tasks::Manager>),
    #[cfg(not(target_arch = "wasm32"))]
    Transfers,
    About,
}
impl App {
    pub fn prepare(
        &mut self,
        body: ratatui::layout::Rect,
        store: &crate::fs::Store,
        picker: &crate::media::Picker,
        theme: crate::theme::Theme,
        #[cfg(not(target_arch = "wasm32"))] workers: &crate::jobs::Workers,
        #[cfg(not(target_arch = "wasm32"))] tx: &std::sync::mpsc::SyncSender<Msg>,
    ) -> Result<()> {
        let Self::Text(loc, editor) = self else {
            return Ok(());
        };
        if !editor.readonly
            && crate::preview::markdown(&crate::apps::extension(&loc.name()))
            && let Some(preview) = &mut editor.preview
        {
            preview.prepare_images(loc, &editor.text, store, body, picker, theme);
            #[cfg(not(target_arch = "wasm32"))]
            preview.request_attachment(loc, store, body, workers, tx)?;
        }
        Ok(())
    }

    pub fn title(&self, id: u64) -> String {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            App::Loading(loc, _) => loc.name(),
            App::Properties(..) => "Properties".into(),
            App::Files(b) => b.tab().dir.name(),
            App::Text(loc, e) => format!(
                "{}{}",
                if e.saved != e.text { "* " } else { "" },
                loc.name()
            ),
            App::Image(loc, _) => loc.name(),
            App::Terminal(_) => format!("Shell #{}", id),
            App::Settings => if cfg!(target_arch = "wasm32") {
                "Theme"
            } else {
                "Settings"
            }
            .into(),
            #[cfg(not(target_arch = "wasm32"))]
            App::Tasks(_) => "Task Manager".into(),
            #[cfg(not(target_arch = "wasm32"))]
            App::Transfers => "Transfers".into(),
            App::About => "About".into(),
            App::Help(_) => "Keyboard guide".into(),
        }
    }
    pub fn initial_size(&self, a: ratatui::layout::Rect) -> (u16, u16) {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            App::Loading(_, task) if task.properties => (68, 13),
            App::Properties(..) => (68, 13),
            _ => (
                (a.width * 4 / 5).clamp(50, 104),
                (a.height * 4 / 5).clamp(14, 35),
            ),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn remote(&self) -> bool {
        match self {
            Self::Files(b) => b.tab().dir.remote,
            Self::Loading(l, _) | Self::Text(l, _) | Self::Image(l, _) | Self::Properties(l, _) => {
                l.remote
            }
            Self::Terminal(sh) => sh.remote,
            _ => false,
        }
    }

    pub fn singleton(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(self, Self::Settings | Self::Tasks(_) | Self::Transfers) {
            return true;
        }
        self.fixed_size().is_some()
    }
    pub fn fixed_size(&self) -> Option<(u16, u16)> {
        match self {
            #[cfg(target_arch = "wasm32")]
            Self::Settings => Some((44, 12)),
            Self::About => Some((44, 11)),
            Self::Help(_) => Some((80, 31)),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Handler {
    Auto,
    Source,
    Hex,
    #[cfg(not(target_arch = "wasm32"))]
    Plugin(usize),
    #[cfg(not(target_arch = "wasm32"))]
    Properties,
}
pub struct OpenWith {
    pub loc: Location,
    pub choices: Vec<(String, Handler)>,
    pub index: usize,
}
impl OpenWith {
    pub fn rect(&self, a: ratatui::layout::Rect) -> ratatui::layout::Rect {
        let h = (self.choices.len() + 2).min(a.height as usize) as u16;
        ratatui::layout::Rect::new((a.width - 42) / 2, (a.height - h) / 2, 42, h)
    }
    pub fn offset(&self, h: u16) -> usize {
        (self.index + 1).saturating_sub(h as usize - 2)
    }
}
pub fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}
pub fn photo(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "png" | "jpeg" | "jpg" | "bmp" | "gif" | "webp"
    )
}
pub fn video(ext: &str) -> bool {
    matches!(ext, "mp4" | "webm" | "mkv" | "avi" | "mov" | "m4v")
}
pub fn word_document(ext: &str) -> bool {
    matches!(ext, "docx" | "docm")
}
fn text_app(loc: Location, text: String, ext: String, readonly: bool) -> App {
    let mut ed = Editor::new(text, ext);
    ed.readonly = readonly;
    App::Text(loc, Box::new(ed))
}
fn hex_app(loc: Location, bytes: &[u8]) -> App {
    text_app(
        loc,
        document::hex(&bytes[..bytes.len().min(16384)]),
        "hex ≤16KiB".into(),
        true,
    )
}
impl Desk {
    pub fn open(&mut self, loc: Location, dir: bool) -> Result<()> {
        if dir {
            return self.navigate(loc);
        }
        self.launch(loc, Handler::Auto)
    }
    pub fn choose_app(&mut self, loc: Location) {
        let choices = vec![
            ("Default viewer".into(), Handler::Auto),
            ("UTF-8 source".into(), Handler::Source),
            ("Hex · first 16 KiB".into(), Handler::Hex),
        ];
        #[cfg(not(target_arch = "wasm32"))]
        let mut choices = choices;
        #[cfg(not(target_arch = "wasm32"))]
        let ext = extension(&loc.name());
        #[cfg(not(target_arch = "wasm32"))]
        for (i, p) in self.apps.plugins.iter().enumerate() {
            if p.extensions
                .iter()
                .any(|e| e == "*" || e.eq_ignore_ascii_case(&ext))
            {
                choices.push((format!("Plugin · {}", p.name), Handler::Plugin(i)))
            }
        }
        self.overlay = Overlay::Chooser(OpenWith {
            loc,
            choices,
            index: 0,
        });
    }
    pub fn launch(&mut self, loc: Location, handler: Handler) -> Result<()> {
        #[cfg(target_arch = "wasm32")]
        {
            let n = read_limit(&loc, handler);
            let bytes = self.connection.store.prefix(&loc, n)?;
            self.wm.push(decode(loc, handler, bytes)?);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ext = extension(&loc.name());
            let id = self.wm.serial + 1;
            if handler == Handler::Auto && video(&ext) {
                let player = Media::video(
                    &loc,
                    &self.connection.store,
                    id,
                    self.tx.clone(),
                    self.connection.slow,
                )?;
                self.wm.push(App::Image(loc, Box::new(player)));
                return Ok(());
            }
            let plugin = if let Handler::Plugin(i) = handler {
                Some(self.apps.plugins[i].clone())
            } else {
                None
            };
            let pending = Pending {
                label: plugin
                    .as_ref()
                    .map_or_else(|| "Opening…".into(), |p| format!("Running {}", p.name)),
                properties: handler == Handler::Properties,
                _owner: Default::default(),
            };
            let (store, tx, path) = (self.connection.store.clone(), self.tx.clone(), loc.clone());
            let progress = tx.clone();
            self.workers.submit(
                &pending._owner,
                Duration::from_secs(90),
                move |task| {
                    if handler == Handler::Properties {
                        return Ok(App::Properties(
                            path.clone(),
                            Box::new(store.properties(&path)?),
                        ));
                    }
                    let mut last = std::time::Instant::now();
                    let bytes = store.prefix_until(&path, read_limit(&path, handler), |n| {
                        task.check()?;
                        if last.elapsed() >= Duration::from_millis(120) {
                            let _ = progress
                                .try_send(Msg::Loading(id, format!("Reading · {} KiB", n / 1024)));
                            last = std::time::Instant::now();
                        }
                        Ok(())
                    })?;
                    task.check()?;
                    if let Some(plugin) = plugin {
                        return plugin.run(&path, bytes, task);
                    }
                    let app = decode(path, handler, bytes)?;
                    task.check()?;
                    Ok(app)
                },
                move |result| {
                    let _ = tx.send(Msg::Loaded(id, result));
                },
            )?;
            self.wm.push(App::Loading(loc, pending));
        }
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn loaded(&mut self, id: u64, result: Result<App>) -> Result<bool> {
        let Some(i) = self
            .wm
            .wins
            .iter()
            .position(|w| w.id == id && matches!(w.app, App::Loading(..)))
        else {
            return Ok(false);
        };
        let app = match result {
            Ok(app) => app,
            Err(error) => {
                let name = self.wm.wins[i].title();
                self.remove_window(i);
                return Err(error.context(name));
            }
        };
        let win = &mut self.wm.wins[i];
        win.app = app;
        if let App::Properties(loc, info) = &mut win.app
            && let Some(scan) = &info.scan
        {
            let (tx, store, folder) = (self.tx.clone(), self.connection.store.clone(), loc.clone());
            if let Err(err) = self.workers.submit(
                scan,
                Duration::from_secs(120),
                move |task| store.folder_size(folder, || task.check()),
                move |result| {
                    let _ = tx.send(Msg::FolderSize(id, result));
                },
            ) {
                info.scan = None;
                return Err(err);
            }
        }
        Ok(!win.hidden)
    }
}
fn read_limit(loc: &Location, handler: Handler) -> usize {
    match handler {
        Handler::Hex => 16384,
        #[cfg(not(target_arch = "wasm32"))]
        Handler::Plugin(_) => (8 << 20) + 1,
        Handler::Auto if photo(&loc.name()) || word_document(&extension(&loc.name())) => {
            (32 << 20) + 1
        }
        _ => (2 << 20) + 1,
    }
}
fn decode(loc: Location, handler: Handler, bytes: Vec<u8>) -> Result<App> {
    ensure!(bytes.len() <= 32 << 20, "File exceeds 32 MiB limit");
    let name = loc.name();
    let ext = extension(&name);
    let app = match handler {
        Handler::Hex => hex_app(loc, &bytes),
        Handler::Auto if photo(&name) => {
            let img = media::picture(bytes)?;
            App::Image(loc, Box::new(Media::still(img)))
        }
        Handler::Auto if word_document(&ext) => {
            let text = document::word(bytes)?;
            text_app(loc, text, ext, true)
        }
        _ => {
            if handler == Handler::Auto
                && (bytes.contains(&0)
                    || std::str::from_utf8(&bytes).is_err()
                    || bytes.len() > 2 << 20)
            {
                hex_app(loc, &bytes)
            } else {
                ensure!(
                    bytes.len() <= 2 << 20 && !bytes.contains(&0),
                    "Open UTF-8 files up to 2 MiB"
                );
                let mut ed = Editor::new(String::from_utf8(bytes)?, ext);
                if handler == Handler::Source {
                    ed.preview = None
                }
                App::Text(loc, Box::new(ed))
            }
        }
    };

    Ok(app)
}

#[cfg(target_arch = "wasm32")]
impl Desk {
    pub fn load_thumbnail(&mut self, jobs: Vec<Location>) -> Result<()> {
        for loc in jobs {
            let img = self
                .connection
                .store
                .read(&loc, 8 << 20)
                .and_then(media::picture)
                .ok()
                .map(media::Media::still);
            self.render.thumbs.insert(loc, img);
        }
        Ok(())
    }
}
