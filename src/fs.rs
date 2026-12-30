use anyhow::{Context, Result, ensure};
use russh_sftp::{client::SftpSession, protocol::OpenFlags};
use std::sync::Arc;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    runtime::Runtime,
};

pub struct Remote {
    pub profile: crate::remote::Profile,
    sftp: SftpSession,
    _process: Child,
    rt: Runtime,
}
impl Remote {
    pub fn connect(profile: crate::remote::Profile) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (sftp, child) = rt.block_on(async {
            let mut child = Command::from(profile.ssh(true)?)
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let stream = tokio::io::join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
            let mut stderr = child.stderr.take().unwrap();
            let errors = tokio::spawn(async move {
                let mut output = Vec::new();
                stderr.read_to_end(&mut output).await?;
                Ok::<_, std::io::Error>(output)
            });
            let session = match SftpSession::new(stream).await {
                Ok(session) => session,
                Err(e) => {
                    let _ = child.kill().await;
                    let error = errors.await??;
                    let reason = String::from_utf8_lossy(&error);
                    if reason.contains("Host key verification failed")
                        || reason.contains("No ED25519 host key")
                    {
                        anyhow::bail!("Host not verified · check the fingerprint with ssh first");
                    }
                    anyhow::bail!(
                        "SSH: {}",
                        reason
                            .lines()
                            .last()
                            .map_or_else(|| e.to_string(), str::to_owned)
                    );
                }
            };
            Ok::<_, anyhow::Error>((session, child))
        })?;
        Ok(Self {
            profile,
            sftp,
            _process: child,
            rt,
        })
    }
    pub fn attachment_path(&self, path: &str) -> Result<PathBuf> {
        // Some SFTP servers also return a canonical path for absent files.
        ensure!(
            self.rt.block_on(self.sftp.try_exists(path))?,
            "Missing attachment"
        );
        self.home(path)
    }
    pub fn home(&self, path: &str) -> Result<PathBuf> {
        Ok(self.rt.block_on(self.sftp.canonicalize(path))?.into())
    }
}

pub use crate::location::{Entry, Location};
#[derive(Clone)]
pub struct Store(pub Option<Arc<Remote>>);

fn unix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}
#[cfg(windows)]
fn drives() -> Result<Vec<Entry>> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        },
        System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE, DRIVE_REMOVABLE},
    };
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut drives = Vec::new();
    for n in 0..26 {
        if mask & (1 << n) == 0 {
            continue;
        }
        let letter = (b'A' + n) as char;
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        let mut size = 0;
        let mut available = 0;
        let mut volume = [0u16; 261];
        // Do not wake optical drives or wait for disconnected network shares.
        let free = if !matches!(kind, DRIVE_REMOTE | DRIVE_CDROM)
            && unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut size, null_mut()) }
                != 0
        {
            unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    volume.as_mut_ptr(),
                    volume.len() as u32,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    0,
                )
            };
            Some(available)
        } else {
            None
        };
        let label = match volume.iter().position(|v| *v == 0) {
            Some(n) if n > 0 => String::from_utf16_lossy(&volume[..n]),
            _ => match kind {
                DRIVE_REMOTE => "Network Drive",
                DRIVE_CDROM => "Optical Drive",
                DRIVE_REMOVABLE => "Removable Drive",
                _ => "Local Disk",
            }
            .to_string(),
        };
        drives.push(Entry {
            loc: Location {
                remote: false,
                path: format!("{letter}:\\").into(),
            },
            name: format!("{label} ({letter}:)"),
            dir: true,
            size,
            created: None,
            modified: None,
            free,
        });
    }
    Ok(drives)
}
impl Store {
    pub fn resolve_dir(&self, base: &Location, input: &str) -> Result<Location> {
        let input = input.trim();
        let raw = input
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(input);
        ensure!(
            !raw.is_empty() && !raw.contains('\0'),
            "Enter a directory path"
        );
        #[cfg(windows)]
        if !base.remote && raw.eq_ignore_ascii_case("This PC") {
            return Ok(Location::computer());
        }
        let path = if base.remote {
            let r = self.0.as_ref().unwrap();
            ensure!(!raw.contains('\\'), "Use / for paths on the server");
            let target = if raw.starts_with('/') {
                raw.to_owned()
            } else if raw == "~" || raw.starts_with("~/") {
                raw.strip_prefix("~/").unwrap_or(".").to_owned()
            } else {
                format!("{}/{}", base.address().trim_end_matches('/'), raw)
            };
            r.home(&target)?
        } else {
            let mut path =
                if raw == "~" || raw.starts_with("~/") || (cfg!(windows) && raw.starts_with("~\\"))
                {
                    let home = std::env::home_dir().context("Home directory unavailable")?;
                    home.join(raw.get(2..).unwrap_or_default())
                } else {
                    if base.is_pc() {
                        ensure!(
                            Path::new(raw).is_absolute() || (raw.len() == 2 && raw.ends_with(':')),
                            "Enter a drive or an absolute path"
                        );
                    }
                    base.path.join(raw)
                };
            #[cfg(windows)]
            if raw.len() == 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.ends_with(':') {
                path = PathBuf::from(format!("{raw}\\"));
            }
            if raw
                .split(['/', std::path::MAIN_SEPARATOR])
                .any(|part| part == "..")
            {
                #[cfg(unix)]
                {
                    path = path.canonicalize()?;
                }
            }
            std::path::absolute(path)?
        };
        Ok(Location {
            remote: base.remote,
            path,
        })
    }
    pub fn list(&self, loc: &Location) -> Result<Vec<Entry>> {
        #[cfg(windows)]
        if loc.is_pc() {
            return drives();
        }
        let mut out = Vec::new();
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            for e in r.rt.block_on(r.sftp.read_dir(unix(&loc.path)))? {
                let name = e.file_name();
                if matches!(name.as_str(), "." | "..") {
                    continue;
                }
                let m = e.metadata();
                out.push(Entry {
                    loc: loc.join(&name)?,
                    name,
                    dir: m.is_dir(),
                    size: m.len(),
                    created: None,
                    modified: m.modified().ok(),
                    #[cfg(windows)]
                    free: None,
                })
            }
        } else {
            for e in fs::read_dir(&loc.path)? {
                let e = e?;
                let loc = Location {
                    remote: false,
                    path: e.path(),
                };
                let m = e.metadata().and_then(|m| {
                    if m.is_symlink() {
                        loc.path.metadata()
                    } else {
                        Ok(m)
                    }
                });
                out.push(Entry {
                    name: loc.name(),
                    loc,
                    dir: m.as_ref().is_ok_and(|m| m.is_dir()),
                    created: m.as_ref().ok().and_then(|m| m.created().ok()),
                    modified: m.as_ref().ok().and_then(|m| m.modified().ok()),
                    size: m.map_or(0, |m| m.len()),
                    #[cfg(windows)]
                    free: None,
                });
            }
        }
        Ok(out)
    }
    pub fn properties(&self, loc: &Location) -> Result<crate::apps::Properties> {
        fn date(time: std::time::SystemTime) -> String {
            chrono::DateTime::<chrono::Local>::from(time)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        }
        let (dir, link, size, created, modified) = if loc.remote {
            let r = self.0.as_ref().unwrap();
            let m = r.rt.block_on(r.sftp.symlink_metadata(unix(&loc.path)))?;
            let kind = m.file_type();
            (
                kind.is_dir(),
                kind.is_symlink(),
                m.size,
                None,
                m.modified().ok(),
            )
        } else {
            let m = fs::symlink_metadata(&loc.path)?;
            (
                m.is_dir(),
                m.is_symlink(),
                Some(m.len()),
                m.created().ok(),
                m.modified().ok(),
            )
        };
        Ok(crate::apps::Properties {
            kind: if link {
                "Symbolic link"
            } else if dir {
                "Folder"
            } else {
                "File"
            },
            size: if dir { None } else { size },
            created: created.map(date),
            modified: modified.map(date),
            scan: dir.then(Arc::default),
            scroll: 0,
        })
    }

    pub fn archive_dir(&self, loc: &Location) -> Result<bool> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            let kind =
                r.rt.block_on(r.sftp.symlink_metadata(unix(&loc.path)))?
                    .file_type();
            ensure!(
                kind.is_file() || kind.is_dir(),
                "Cannot transfer link or special file"
            );
            Ok(kind.is_dir())
        } else {
            let m = loc.path.symlink_metadata()?;
            ensure!(
                m.is_file() || m.is_dir(),
                "Cannot transfer link or special file"
            );
            Ok(m.is_dir())
        }
    }
    pub fn folder_size(&self, root: Location, scan: &std::sync::Weak<()>) -> Result<u64> {
        let mut dirs = vec![root];
        let mut bytes = 0u64;
        while let Some(dir) = dirs.pop() {
            ensure!(scan.strong_count() > 0, "Scan cancelled");
            if dir.remote {
                let r = self.0.as_ref().unwrap();
                for entry in r.rt.block_on(r.sftp.read_dir(unix(&dir.path)))? {
                    let name = entry.file_name();
                    if matches!(name.as_str(), "." | "..") {
                        continue;
                    }
                    let m = entry.metadata();
                    let kind = m.file_type();
                    if kind.is_dir() {
                        dirs.push(dir.join(&name)?);
                    } else if kind.is_file() {
                        bytes += m.size.context("Server omitted file size")?;
                    }
                }
            } else {
                for entry in fs::read_dir(&dir.path)? {
                    ensure!(scan.strong_count() > 0, "Scan cancelled");
                    let entry = entry?;
                    let m = entry.metadata()?;
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                            continue;
                        }
                    }
                    if m.is_dir() {
                        dirs.push(Location {
                            remote: false,
                            path: entry.path(),
                        });
                    } else if m.is_file() {
                        bytes += m.len();
                    }
                }
            }
        }
        Ok(bytes)
    }
    pub fn read(&self, loc: &Location, limit: u64) -> Result<Vec<u8>> {
        let data = self.prefix(loc, (limit + 1) as usize)?;
        ensure!(
            data.len() as u64 <= limit,
            "File exceeds {} MiB limit",
            limit >> 20
        );
        Ok(data)
    }
    pub fn write(&self, loc: &Location, data: &[u8], new: bool) -> Result<()> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.rt.block_on(async {
                let flags = OpenFlags::WRITE
                    | if new {
                        OpenFlags::CREATE | OpenFlags::EXCLUDE
                    } else {
                        OpenFlags::TRUNCATE
                    };
                let mut f = r.sftp.open_with_flags(unix(&loc.path), flags).await?;
                f.write_all(data).await?;
                f.shutdown().await?;
                Ok::<_, anyhow::Error>(())
            })?;
        } else {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(new)
                .truncate(!new)
                .open(&loc.path)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        Ok(())
    }
    pub fn delete(&self, loc: &Location) -> Result<()> {
        ensure!(
            !loc.is_pc() && loc.path.parent().is_some(),
            "Cannot delete a filesystem root"
        );
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            let path = unix(&loc.path);
            r.rt.block_on(async {
                if r.sftp.symlink_metadata(&path).await?.is_dir() {
                    r.sftp.remove_dir(path).await?;
                } else {
                    r.sftp.remove_file(path).await?;
                }
                Ok::<_, anyhow::Error>(())
            })?;
        } else {
            trash::delete(&loc.path)?;
        }
        Ok(())
    }
    pub fn mkdir(&self, loc: &Location) -> Result<()> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.rt.block_on(r.sftp.create_dir(unix(&loc.path)))?
        } else {
            fs::create_dir(&loc.path)?
        }
        Ok(())
    }
    pub fn prefix(&self, loc: &Location, n: usize) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.rt.block_on(async {
                r.sftp
                    .open(unix(&loc.path))
                    .await?
                    .take(n as u64)
                    .read_to_end(&mut data)
                    .await?;
                Ok::<_, anyhow::Error>(())
            })?;
        } else {
            ensure!(loc.path.is_file(), "Not a regular file");
            fs::File::open(&loc.path)?
                .take(n as u64)
                .read_to_end(&mut data)?;
        }
        Ok(data)
    }
    pub fn rename(&self, from: &Location, to: &Location) -> Result<()> {
        if from.remote {
            let r = self.0.as_ref().unwrap();
            r.rt.block_on(r.sftp.rename(unix(&from.path), unix(&to.path)))?;
        } else {
            #[cfg(unix)]
            rustix::fs::renameat_with(
                rustix::fs::CWD,
                &from.path,
                rustix::fs::CWD,
                &to.path,
                rustix::fs::RenameFlags::NOREPLACE,
            )?;
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
                let (old, new) = (wide(&from.path), wide(&to.path));
                ensure!(
                    !old[..old.len() - 1].contains(&0) && !new[..new.len() - 1].contains(&0),
                    "Invalid path"
                );
                // NUL-terminated paths remain live for the call. MoveFileW refuses existing destinations.
                if unsafe {
                    windows_sys::Win32::Storage::FileSystem::MoveFileW(old.as_ptr(), new.as_ptr())
                } == 0
                {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
        }
        Ok(())
    }
    pub fn copy(
        &self,
        from: &Location,
        dir: &Location,
        mut progress: impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<u64> {
        let to = dir.join(&from.name())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let part = dir.join(&format!(".tdesk-{}-{stamp}.part", std::process::id()))?;
        let remote = || self.0.as_ref().unwrap();
        if to.remote {
            let r = remote();
            ensure!(
                !r.rt.block_on(r.sftp.try_exists(unix(&to.path)))?,
                "Destination already exists"
            );
        } else {
            ensure!(!to.path.try_exists()?, "Destination already exists")
        }
        let size;
        let mut source = if from.remote {
            let r = remote();
            let input = r.rt.block_on(r.sftp.open(unix(&from.path)))?;
            let metadata = r.rt.block_on(input.metadata())?;
            ensure!(!metadata.is_dir(), "Select regular files to copy");
            size = metadata.size.context("File size unavailable")?;
            Stream::Remote(r, input)
        } else {
            ensure!(from.path.is_file(), "Select regular files to copy");
            let input = fs::File::open(&from.path)?;
            size = input.metadata()?.len();
            Stream::Local(input)
        };
        progress(0, size)?;
        let mut dest = if to.remote {
            let r = remote();
            let output = r.rt.block_on(r.sftp.open_with_flags(
                unix(&part.path),
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
            ))?;
            Stream::Remote(r, output)
        } else {
            Stream::Local(fs::File::create_new(&part.path)?)
        };
        let result = (|| -> Result<()> {
            let mut buf = vec![0u8; 256 * 1024];
            let mut count = 0;
            loop {
                let n = match &mut source {
                    Stream::Local(f) => f.read(&mut buf)?,
                    Stream::Remote(r, f) => r.rt.block_on(f.read(&mut buf))?,
                };
                if n == 0 {
                    break;
                }
                count += n as u64;
                ensure!(count <= size, "Source grew while copying");
                match &mut dest {
                    Stream::Local(f) => f.write_all(&buf[..n])?,
                    Stream::Remote(r, f) => r.rt.block_on(f.write_all(&buf[..n]))?,
                }
                progress(count, size)?;
            }
            ensure!(count == size, "Source changed while copying");
            match &mut dest {
                Stream::Local(f) => f.sync_all()?,
                Stream::Remote(r, f) => r.rt.block_on(f.shutdown())?,
            }
            progress(count, size)
        })();
        drop(dest);
        if let Err(err) = result.and_then(|_| self.rename(&part, &to)) {
            if to.remote {
                let r = remote();
                r.rt.block_on(r.sftp.remove_file(unix(&part.path)))
                    .with_context(|| format!("{err} · could not clean up {}", part.name()))?;
            } else {
                fs::remove_file(&part.path)
                    .with_context(|| format!("{err} · could not clean up {}", part.name()))?
            }
            return Err(err);
        }
        Ok(size)
    }
}
enum Stream<'a> {
    Local(fs::File),
    Remote(&'a Remote, russh_sftp::client::fs::File),
}
