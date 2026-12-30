#[cfg(not(target_arch = "wasm32"))]
use crate::Msg;
use crate::{
    desk::{Browser, Desk},
    document,
    editor::Editor,
    fs::{Location, Store},
    media::{self, Media},
    shell::Shell,
};
#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use anyhow::{Result, ensure};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
#[cfg(not(target_arch = "wasm32"))]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
pub struct Properties {
    pub kind: &'static str,
    pub size: Option<u64>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub scan: Option<std::sync::Arc<()>>,
    pub scroll: usize,
}
pub enum App {
    Properties(Location, Box<Properties>),
    Files(Browser),
    Text(Location, Box<Editor>),
    Image(Location, Box<Media>),
    Terminal(Box<Shell>),
    Help(usize),
    Settings,
    About,
}
impl App {
    pub fn fixed_size(&self) -> Option<(u16, u16)> {
        match self {
            Self::Settings => Some((44, 12)),
            Self::About => Some((44, 11)),
            Self::Help(_) => Some((62, 24)),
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
        let mut choices = vec![
            ("Default viewer".into(), Handler::Auto),
            ("UTF-8 source".into(), Handler::Source),
            ("Hex · first 16 KiB".into(), Handler::Hex),
        ];
        #[cfg(not(target_arch = "wasm32"))]
        let ext = extension(&loc.name());
        #[cfg(not(target_arch = "wasm32"))]
        for (i, p) in self.plugins.iter().enumerate() {
            if p.extensions
                .iter()
                .any(|e| e == "*" || e.eq_ignore_ascii_case(&ext))
            {
                choices.push((format!("Plugin · {}", p.name), Handler::Plugin(i)))
            }
        }
        self.chooser = Some(OpenWith {
            loc,
            choices,
            index: 0,
        });
    }
    pub fn launch(&mut self, loc: Location, handler: Handler) -> Result<()> {
        let name = loc.name();
        let ext = extension(&name);
        let app = match handler {
            #[cfg(not(target_arch = "wasm32"))]
            Handler::Plugin(i) => {
                let plugin = self.plugins[i].clone();
                let session = self.session;
                let (tx, store) = (self.tx.clone(), self.store.clone());
                self.status = format!("Running {}", plugin.name);
                std::thread::spawn(move || {
                    let result = plugin.run(&store, &loc);
                    let _ = tx.send(Msg::Plugin(session, loc, result));
                });
                return Ok(());
            }
            Handler::Hex => {
                let bytes = self.store.prefix(&loc, 16384)?;
                hex_app(loc, &bytes)
            }
            Handler::Auto if photo(&name) => {
                let img = media::picture(self.store.read(&loc, 32 << 20)?)?;
                App::Image(loc, Box::new(Media::still(img)))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Handler::Auto
                if matches!(ext.as_str(), "mp4" | "webm" | "mkv" | "avi" | "mov" | "m4v") =>
            {
                let player = Media::video(
                    &loc,
                    &self.store,
                    self.serial + 1,
                    self.tx.clone(),
                    self.slow,
                )?;
                App::Image(loc, Box::new(player))
            }
            Handler::Auto if matches!(ext.as_str(), "docx" | "docm") => {
                let text = document::word(self.store.read(&loc, 32 << 20)?)?;
                text_app(loc, text, ext, true)
            }
            _ => {
                let bytes = self.store.prefix(&loc, (2 << 20) + 1)?;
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
        self.push(app);
        Ok(())
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    name: String,
    extensions: Vec<String>,
    command: Vec<String>,
    output: String,
    #[serde(skip)]
    dir: PathBuf,
}
#[cfg(not(target_arch = "wasm32"))]
impl Plugin {
    pub fn discover(dir: &Path) -> Result<Vec<Self>> {
        let mut plugins = Vec::new();
        if !dir.try_exists()? {
            return Ok(plugins);
        }
        for file in std::fs::read_dir(dir)? {
            let file = file?.path();
            if file.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let mut p: Self = serde_json::from_slice(&std::fs::read(&file)?)
                .with_context(|| file.display().to_string())?;
            ensure!(
                !p.command.is_empty()
                    && !p.command[0].is_empty()
                    && matches!(p.output.as_str(), "markdown" | "text"),
                "Invalid plugin {}",
                file.display()
            );
            p.dir = dir.canonicalize()?;
            plugins.push(p)
        }
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(plugins)
    }
    fn run(&self, store: &Store, loc: &Location) -> Result<App> {
        let bytes = store.read(loc, 8 << 20)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let text = rt.block_on(async {
            let mut child = tokio::process::Command::new(&self.command[0])
                .args(&self.command[1..])
                .current_dir(&self.dir)
                .env("TDESK_NAME", loc.name())
                .env("TDESK_API", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()?;
            let mut input = child.stdin.take().unwrap();
            let mut out = child.stdout.take().unwrap().take((2 << 20) + 1);
            tokio::time::timeout(Duration::from_secs(15), async move {
                let writer = tokio::spawn(async move { input.write_all(&bytes).await });
                let mut data = Vec::new();
                out.read_to_end(&mut data).await?;
                ensure!(data.len() <= 2 << 20, "Plugin output exceeds 2 MiB");
                let exit = child.wait().await?;
                ensure!(exit.success(), "Plugin exited with {exit}");
                writer.await??;
                Ok::<_, anyhow::Error>(String::from_utf8(data)?)
            })
            .await
            .context("Plugin timeout")?
        })?;
        Ok(text_app(
            loc.clone(),
            text,
            if self.output == "markdown" {
                "md"
            } else {
                "txt"
            }
            .into(),
            true,
        ))
    }
}
