use crate::{
    desk::{Action, App, Desk},
    fs::{Location, Remote, Store},
};
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::PathBuf, sync::Arc};

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub address: String,
    pub key: String,
    #[serde(skip)]
    pub password: String,
}

impl Profile {
    fn file() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context("No user configuration directory")?
            .join("tdesk/remote.json"))
    }
    pub fn load() -> Result<Self> {
        match fs::read(Self::file()?) {
            Ok(data) => {
                let profile: Self = serde_json::from_slice(&data)?;
                #[cfg(windows)]
                let profile = Self {
                    password: vault::load(&profile)?,
                    ..profile
                };
                Ok(profile)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    fn save(&self) -> Result<()> {
        let path = Self::file()?;
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(temp.as_file_mut(), self)?;
        temp.persist(path)?;
        #[cfg(windows)]
        vault::save(self)?;
        Ok(())
    }
    pub fn ssh(&self, sftp: bool) -> Result<std::process::Command> {
        let (options, host) = self.options()?;
        let mut cmd = std::process::Command::new("ssh");
        cmd.args(options);
        if self.password.is_empty() {
            cmd.arg("-oBatchMode=yes");
        } else {
            cmd.env("SSH_ASKPASS", env::current_exe()?)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("TDESK_ASKPASS", &self.password);
            if !self.key.is_empty() {
                cmd.arg("-oPreferredAuthentications=publickey");
            }
        }
        cmd.arg("-T");
        if sftp {
            cmd.arg("-s");
        }
        cmd.arg(host);
        if sftp {
            cmd.arg("sftp");
        }
        Ok(cmd)
    }
    pub fn options(&self) -> Result<(Vec<String>, String)> {
        let mut host = self.address.trim();
        let mut args = vec![
            "-oStrictHostKeyChecking=yes".into(),
            "-oConnectTimeout=12".into(),
            "-oNumberOfPasswordPrompts=1".into(),
        ];
        let target = host.rsplit('@').next().unwrap();
        if let Some((server, port)) = target.rsplit_once(':')
            && (!server.contains(':') || server.ends_with(']'))
        {
            ensure!(port.parse::<u16>().is_ok_and(|p| p > 0), "Invalid SSH port");
            args.extend(["-p".into(), port.into()]);
            host = &host[..host.len() - port.len() - 1];
        }
        ensure!(
            !host.starts_with('-')
                && !host.is_empty()
                && !host.ends_with('@')
                && !host.contains(char::is_whitespace)
                && !host.contains(char::is_control),
            "Use user@host or user@host:port"
        );
        if !self.key.is_empty() {
            let path = self.key.trim().trim_matches('"');
            let file =
                if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
                    env::home_dir().context("No home directory")?.join(rest)
                } else {
                    PathBuf::from(path)
                };
            ensure!(
                file.is_absolute() && file.is_file(),
                "Choose an absolute SSH private key path"
            );
            args.extend([
                "-oIdentitiesOnly=yes".into(),
                "-i".into(),
                file.display().to_string(),
            ]);
        }
        Ok((args, host.to_owned()))
    }
}

// OpenSSH invokes this executable as its askpass helper. Nothing secret goes
// into ssh's command line, the profile JSON or the terminal.
pub fn askpass() -> bool {
    let Ok(secret) = env::var("TDESK_ASKPASS") else {
        return false;
    };
    if env::var_os("SSH_ASKPASS_PROMPT").is_none() {
        println!("{secret}");
    }
    true
}

#[cfg(windows)]
mod vault {
    use super::*;
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};
    fn name(p: &Profile) -> Vec<u16> {
        format!("TerminalDesktop/SSH/{}/{}", p.address, p.key)
            .encode_utf16()
            .chain([0])
            .collect()
    }
    pub fn load(p: &Profile) -> Result<String> {
        let mut ptr = std::ptr::null_mut();
        // The OS owns the blob until CredFree. Copy it before releasing the record.
        unsafe {
            if CredReadW(name(p).as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                    return Ok(String::new());
                }
                return Err(err.into());
            }
            let c = &*ptr;
            let data = if c.CredentialBlobSize == 0 {
                vec![]
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(ptr.cast());
            Ok(String::from_utf8(data)?)
        }
    }
    pub fn save(p: &Profile) -> Result<()> {
        let mut target = name(p);
        let mut bytes = p.password.as_bytes().to_vec();
        // Both buffers remain valid for the synchronous call.
        unsafe {
            if bytes.is_empty() {
                if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
                    let err = std::io::Error::last_os_error();
                    if err.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
                        return Err(err.into());
                    }
                }
            } else {
                let entry = CREDENTIALW {
                    Type: CRED_TYPE_GENERIC,
                    TargetName: target.as_mut_ptr(),
                    CredentialBlobSize: bytes.len() as u32,
                    CredentialBlob: bytes.as_mut_ptr(),
                    Persist: CRED_PERSIST_LOCAL_MACHINE,
                    ..Default::default()
                };
                if CredWriteW(&entry, 0) == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
        }
        Ok(())
    }
}

pub struct Connection {
    pub remote: Arc<Remote>,
    pub home: Location,
    pub warning: String,
}
use crate::desk::{Overlay, Session};
impl Connection {
    pub(crate) fn open(profile: Profile, reconnect: bool) -> Result<Self> {
        let remote = Remote::connect(profile.clone())?;
        let home = Location {
            remote: true,
            path: remote.home(".")?,
        };
        let warning = if reconnect {
            String::new()
        } else {
            match profile.save() {
                Ok(()) => String::new(),
                Err(e) => format!("Connected · could not save profile: {e}"),
            }
        };
        Ok(Connection {
            remote: Arc::new(remote),
            home,
            warning,
        })
    }
}
impl Session {
    pub fn ensure_ready(&self) -> Result<()> {
        ensure!(
            !self.connecting() || self.host().is_none(),
            "Reconnecting · wait for SSH"
        );
        Ok(())
    }
    fn replace(&mut self, store: Store, base: Location) {
        self.store = store;
        self.base = base;
        self.generation += 1;
    }
}

impl Desk {
    pub fn connect(&mut self, profile: Profile) -> Result<()> {
        ensure!(self.connection.host().is_none(), "Already connected");
        self.connection
            .begin_connection(profile, false, self.tx.clone())
    }
    pub fn reconnect(&mut self) -> Result<()> {
        self.files.ensure_idle()?;
        let remote = self.connection.store.0.as_ref().context("No SSH session")?;
        self.connection
            .begin_connection(remote.profile.clone(), true, self.tx.clone())
    }
    pub fn attach(&mut self, c: Connection) -> Result<()> {
        if let Some(host) = self.connection.host() {
            ensure!(
                host == c.remote.profile.address,
                "Cannot switch servers with open windows"
            );
            return self.resume_session(c.remote);
        }
        self.overlay = Overlay::None;
        let local_base = self.connection.base.clone();
        self.connection.replace(Store(Some(c.remote)), c.home);
        self.clear_session_images();
        self.status = c.warning;
        let local = self
            .wm
            .wins
            .iter()
            .rev()
            .find(|w| !w.hidden && matches!(&w.app,App::Files(b) if !b.tab().dir.remote))
            .map(|w| w.id);
        if let Err(err) = self.open_files(self.connection.base.clone()) {
            self.connection.replace(Store(None), local_base);
            return Err(err);
        }
        if let Some(left) = local {
            self.wm.pair_files(left, self.wm.serial);
        }
        Ok(())
    }
    // Never replay writes after a dropped acknowledgement. Refresh listings
    // and retain editor snapshots for the next explicit save comparison.
    fn resume_session(&mut self, remote: Arc<Remote>) -> Result<()> {
        self.connection
            .replace(Store(Some(remote)), self.connection.base.clone());
        self.clear_session_images();
        self.overlay = Overlay::None;
        let mut dirs = std::collections::HashSet::new();
        for i in (0..self.wm.wins.len()).rev() {
            let app = &mut self.wm.wins[i].app;
            if !app.remote() {
                continue;
            }
            match app {
                App::Files(b) => {
                    for tab in &mut b.tabs {
                        tab.loading = None;
                        dirs.insert(tab.dir.clone());
                    }
                }
                App::Text(_, editor) => {
                    if let Some(preview) = &mut editor.preview {
                        preview.reset_attachments()
                    }
                }
                App::Loading(..) | App::Properties(..) => self.remove_window(i),
                App::Image(_, media) if media.opening.is_some() => self.remove_window(i),
                _ => (),
            }
        }
        self.status = "SFTP reconnected · no writes retried".into();
        let mut failed = None;
        for dir in dirs {
            if let Err(e) = self.refresh(&dir) {
                failed = Some(e);
            }
        }
        if let Some(e) = failed {
            return Err(e.context("Connected · some folders need refreshing"));
        }
        Ok(())
    }
    fn clear_session_images(&mut self) {
        self.render.thumbnails = Default::default();
        self.render
            .thumbs
            .retain(|loc, v| !loc.remote && v.is_some());
    }
    pub fn disconnect(&mut self) -> Result<()> {
        self.files.ensure_idle()?;
        self.connection.ensure_ready()?;
        ensure!(
            !self
                .wm
                .wins
                .iter()
                .any(|w| matches!(&w.app,App::Text(l,_) if l.remote && w.dirty())),
            "Save remote edits before disconnecting"
        );
        let local = Location {
            remote: false,
            path: env::current_dir()?,
        };
        self.overlay = Overlay::None;
        self.files.queue.clear_remote();
        self.files.clipboard.retain(|l| !l.remote);
        self.clear_session_images();
        self.connection.replace(Store(None), local);
        for i in (0..self.wm.wins.len()).rev() {
            if self.wm.wins[i].app.remote() {
                self.remove_window(i);
            }
        }
        if self.wm.top().is_none() {
            self.action(Action::New)?
        }
        self.status = "Disconnected".into();
        Ok(())
    }
}
