use anyhow::{Result, ensure};
use std::path::PathBuf;
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    pub remote: bool,
    pub path: PathBuf,
}
#[derive(Clone)]
pub struct Entry {
    pub loc: Location,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub created: Option<std::time::SystemTime>,
    pub modified: Option<std::time::SystemTime>,
    #[cfg(windows)]
    pub free: Option<u64>,
}
impl Location {
    // Reserved Windows path, never passed to a filesystem operation.
    #[cfg(windows)]
    pub fn computer() -> Self {
        Self {
            remote: false,
            path: "::This PC".into(),
        }
    }
    pub fn is_pc(&self) -> bool {
        cfg!(windows) && !self.remote && self.path.as_os_str() == "::This PC"
    }
    pub fn name(&self) -> String {
        if self.is_pc() {
            return "This PC".into();
        }
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    pub fn address(&self) -> String {
        if self.is_pc() {
            return self.name();
        }
        if self.remote {
            self.path.to_string_lossy().replace('\\', "/")
        } else {
            self.path.display().to_string()
        }
    }
    pub fn display(&self) -> String {
        if self.remote {
            format!("sftp {}", self.address())
        } else {
            self.address()
        }
    }
    pub fn join(&self, name: &str) -> Result<Self> {
        ensure!(!self.is_pc(), "Open a drive first");
        ensure!(
            !name.is_empty()
                && !matches!(name, "." | "..")
                && !name.contains(['\\', '/', ':', '\0']),
            "Use a single file name"
        );
        Ok(Self {
            remote: self.remote,
            path: self.path.join(name),
        })
    }
}
