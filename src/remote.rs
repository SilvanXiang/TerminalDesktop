use crate::{
    Msg,
    desk::{App, Desk, Window, new_desk},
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

impl Desk {
    pub fn restart(&mut self, profile: Option<Profile>) -> Result<()> {
        ensure!(
            !self.wins.iter().any(Window::dirty),
            "Save or discard edits before switching desktops"
        );
        ensure!(
            self.copying.is_none(),
            "Transfer in progress · F12 to cancel"
        );
        let (tx, picker, area, theme) =
            (self.tx.clone(), self.picker.clone(), self.area, self.theme);
        self.connecting = true;
        std::thread::spawn(move || {
            let start = || -> Result<Box<Desk>> {
                let (store, base) = if let Some(settings) = profile.as_ref() {
                    let remote = Remote::connect(settings.clone())?;
                    let base = Location {
                        remote: true,
                        path: remote.home(".")?,
                    };
                    (Store(Some(Arc::new(remote))), base)
                } else {
                    (
                        Store(None),
                        Location {
                            remote: false,
                            path: env::current_dir()?,
                        },
                    )
                };
                let mut next = new_desk(base, store, tx.clone(), picker, area, theme)?;
                if let Some(settings) = profile
                    && let Err(err) = settings.save()
                {
                    next.status = format!("Connected · could not save profile: {err}");
                }
                Ok(Box::new(next))
            };
            let _ = tx.send(Msg::Restarted(start()));
        });
        Ok(())
    }
    pub fn copy_path(&mut self) -> Result<()> {
        let App::Properties(loc, _) = &self.wins[self.top().unwrap()].app else {
            unreachable!()
        };
        self.clip = loc.address();
        #[cfg(windows)]
        clipboard_win::set_clipboard_string(&self.clip)
            .map_err(|e| anyhow::anyhow!("Clipboard: {e}"))?;
        #[cfg(unix)]
        {
            use std::{
                io::Write,
                process::{Command, Stdio},
            };
            let (cmd, args) = if cfg!(target_os = "macos") {
                ("pbcopy", vec![])
            } else if env::var_os("WAYLAND_DISPLAY").is_some() {
                ("wl-copy", vec![])
            } else {
                ("xclip", vec!["-selection", "clipboard"])
            };
            let mut child = Command::new(cmd)
                .args(args)
                .stdin(Stdio::piped())
                .spawn()
                .with_context(|| format!("Copied in TDesk · install {cmd} for system clipboard"))?;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(self.clip.as_bytes())?;
            ensure!(child.wait()?.success(), "Copied in TDesk · {cmd} failed");
        }
        self.status = "Path copied".into();
        Ok(())
    }
}
