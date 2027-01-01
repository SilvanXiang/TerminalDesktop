use crate::{App, Desk};
use anyhow::Result;
#[cfg(unix)]
use anyhow::{Context, ensure};
#[cfg(unix)]
use std::env;
impl Desk {
    pub fn copy_path(&mut self) -> Result<()> {
        let App::Properties(loc, _) = &self.wm.wins[self.wm.top().unwrap()].app else {
            unreachable!()
        };
        self.copy_string(loc.address(), "Path copied")
    }
    pub fn copy_string(&mut self, value: String, label: &str) -> Result<()> {
        self.apps.clip = value;
        #[cfg(windows)]
        clipboard_win::set_clipboard_string(&self.apps.clip)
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
                .write_all(self.apps.clip.as_bytes())?;
            ensure!(child.wait()?.success(), "Copied in TDesk · {cmd} failed");
        }
        self.status = label.into();
        Ok(())
    }
}
