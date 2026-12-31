use anyhow::{Result, ensure};
use std::path::PathBuf;
#[derive(Clone, Debug, Eq)]
pub struct Location {
    pub remote: bool,
    pub path: PathBuf,
}
// Path normalizes backslashes on Windows. SFTP treats them as literal name bytes.
impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        self.remote == other.remote
            && if self.remote {
                self.path.as_os_str() == other.path.as_os_str()
            } else {
                self.path == other.path
            }
    }
}
impl std::hash::Hash for Location {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.remote.hash(state);
        if self.remote {
            self.path.as_os_str().hash(state)
        } else {
            self.path.hash(state)
        }
    }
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
        if self.remote {
            let path = self.address();
            return path
                .rsplit_once('/')
                .filter(|(_, name)| !name.is_empty())
                .map_or_else(|| path.clone(), |(_, name)| name.to_owned());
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
        self.path.display().to_string()
    }
    pub fn display(&self) -> String {
        if self.remote {
            format!("sftp {}", self.address())
        } else {
            self.address()
        }
    }
    pub fn parent(&self) -> Option<Self> {
        let path = if self.remote {
            let path = self.path.to_str()?.trim_end_matches('/');
            let (parent, _) = path.rsplit_once('/')?;
            PathBuf::from(if parent.is_empty() { "/" } else { parent })
        } else {
            self.path.parent()?.to_owned()
        };
        Some(Self {
            remote: self.remote,
            path,
        })
    }
    pub fn starts_with(&self, base: &Self) -> bool {
        if self.remote != base.remote {
            return false;
        }
        if !self.remote {
            return self.path.starts_with(&base.path);
        }
        self.address()
            .strip_prefix(base.address().trim_end_matches('/'))
            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
    }
    pub fn join(&self, name: &str) -> Result<Self> {
        ensure!(!self.is_pc(), "Open a drive first");
        ensure!(
            !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\0']),
            "Use a single file name"
        );
        if self.remote {
            return Ok(Self {
                remote: true,
                path: format!("{}/{}", self.address().trim_end_matches('/'), name).into(),
            });
        }
        #[cfg(windows)]
        ensure!(
            !name.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
                && !name.ends_with([' ', '.'])
                && !name.chars().any(char::is_control),
            "Invalid Windows file name: {name}"
        );
        Ok(Self {
            remote: false,
            path: self.path.join(name),
        })
    }
}
