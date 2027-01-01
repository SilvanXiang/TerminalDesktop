mod sftp;
pub use sftp::Remote;
#[cfg(windows)]
mod windows;
use anyhow::{Context, Result, ensure};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
#[cfg(windows)]
use windows::{drives, private_file, replace_windows};

pub use crate::location::{Entry, Location};
#[derive(Clone)]
pub struct Store(pub Option<Arc<Remote>>);

fn permissions(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Stamp {
    size: u64,
    modified: std::time::SystemTime,
}
#[derive(Clone, Copy)]
enum Publish<'a> {
    Create,
    Replace,
    Overwrite(Stamp),
    Edited(&'a [u8]),
}
impl Store {
    pub fn save_editor(
        &self,
        loc: &Location,
        data: &[u8],
        expected: Option<&[u8]>,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        self.save(
            loc,
            expected.map_or(Publish::Create, Publish::Edited),
            &mut &data[..],
            data.len() as u64,
            0o600,
            &mut |_, _| check(),
        )
    }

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
        self.list_until(loc, || false)
    }
    pub fn quick_list(&self, loc: &Location, limit: usize) -> Result<Option<Vec<Entry>>> {
        if loc.remote {
            return Ok(None);
        }
        let items = self.read_entries(loc, || false, limit)?;
        Ok((items.len() <= limit).then_some(items))
    }
    pub fn list_until(
        &self,
        loc: &Location,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Entry>> {
        self.read_entries(loc, cancelled, usize::MAX)
    }
    fn read_entries(
        &self,
        loc: &Location,
        mut cancelled: impl FnMut() -> bool,
        limit: usize,
    ) -> Result<Vec<Entry>> {
        #[cfg(windows)]
        if loc.is_pc() {
            return drives();
        }
        let mut out = Vec::new();
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.visit(loc, cancelled, |name, m| {
                out.push(Entry {
                    loc: loc.join(&name)?,
                    name,
                    dir: m.file_type().is_dir(),
                    size: m.len(),
                    created: None,
                    modified: m.modified().ok(),
                    #[cfg(windows)]
                    free: None,
                });
                Ok(())
            })?;
        } else {
            for e in fs::read_dir(&loc.path)? {
                if out.len() > limit {
                    break;
                }
                if out.len() % 128 == 0 {
                    ensure!(!cancelled(), "Directory loading cancelled");
                }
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
            let m = r.request(r.sftp.lstat(loc.address()))?.attrs;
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
            let kind = r.request(r.sftp.lstat(loc.address()))?.attrs.file_type();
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
    pub fn folder_size(&self, root: Location, check: impl Fn() -> Result<()>) -> Result<u64> {
        let mut dirs = vec![root];
        let mut bytes = 0u64;
        while let Some(dir) = dirs.pop() {
            check()?;
            if dir.remote {
                let r = self.0.as_ref().unwrap();
                r.visit(
                    &dir,
                    || check().is_err(),
                    |name, m| {
                        let kind = m.file_type();
                        if kind.is_dir() {
                            dirs.push(dir.join(&name)?);
                        } else if kind.is_file() {
                            bytes += m.size.context("Server omitted file size")?;
                        }
                        Ok(())
                    },
                )?;
            } else {
                for entry in fs::read_dir(&dir.path)? {
                    check()?;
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
        self.save(
            loc,
            if new {
                Publish::Create
            } else {
                Publish::Replace
            },
            &mut &data[..],
            data.len() as u64,
            0o600,
            &mut |_, _| Ok(()),
        )
    }
    fn save(
        &self,
        loc: &Location,
        publish: Publish,
        reader: &mut dyn Read,
        size: u64,
        mode: u32,
        progress: &mut impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<()> {
        let dir = loc.parent().context("Missing parent directory")?;
        let new = matches!(publish, Publish::Create);
        // Check the editor contents or approved transfer target after staging.
        let validate = || -> Result<()> {
            if let Publish::Overwrite(expected) = publish {
                ensure!(
                    self.overwrite_stamp(loc)? == Some(expected),
                    "Destination changed · overwrite cancelled"
                );
            }
            if let Publish::Edited(expected) = publish {
                ensure!(
                    self.prefix(loc, expected.len() + 1)? == expected,
                    "File changed on disk · save cancelled"
                );
            }
            Ok(())
        };
        let mut buf = vec![0; size.clamp(1, 256 * 1024) as usize];
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            let mode = if new {
                ensure!(!r.exists(&loc.address())?, "Destination already exists");
                mode
            } else {
                ensure!(
                    r.posix_rename,
                    "Server lacks atomic replacement (posix-rename) · use Save As"
                );
                let old = r.request(r.sftp.lstat(loc.address()))?.attrs;
                ensure!(
                    old.file_type().is_file(),
                    "Cannot replace a link or special file"
                );
                old.permissions.context("Server omitted file permissions")? & 0o777
            };
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let part = dir.join(&format!(".tdesk-{}-{stamp}.part", std::process::id()))?;
            let handle = r
                .request(r.sftp.open(
                    part.address(),
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
                    permissions(0o600),
                ))?
                .handle;
            let mut count = 0;
            let written = (|| -> Result<()> {
                loop {
                    let len = r.write_len.min(buf.len());
                    let n = reader.read(&mut buf[..len])?;
                    if n == 0 {
                        break;
                    }
                    ensure!(count + n as u64 <= size, "Source grew while copying");
                    r.ack(r.sftp.write(&handle, count, buf[..n].to_vec()), || {
                        progress(count, size)
                    })?;
                    count += n as u64;
                    progress(count, size)?;
                }
                ensure!(count == size, "Source changed while copying");
                if mode != 0o600 || !new {
                    r.ack(r.sftp.fsetstat(&handle, permissions(mode)), || {
                        progress(count, size)
                    })?;
                }
                if r.fsync {
                    r.ack(r.sftp.fsync(&handle), || progress(count, size))?;
                }
                Ok(())
            })();
            let closed = r.ack(r.sftp.close(handle), || progress(count, size));
            let result = written.and(closed).and_then(|_| {
                validate()?;
                progress(count, size)?;
                if new {
                    self.rename(&part, loc)
                } else {
                    r.replace(&part, loc)
                }
            });
            if let Err(err) = result {
                r.request(r.sftp.remove(part.address()))
                    .with_context(|| format!("{err:#} · could not clean up {}", part.name()))?;
                return Err(err);
            }
        } else {
            let mode = if new {
                ensure!(!loc.path.try_exists()?, "Destination already exists");
                mode
            } else {
                let meta = loc.path.symlink_metadata()?;
                ensure!(meta.is_file(), "Cannot replace a link or special file");
                fs::OpenOptions::new().write(true).open(&loc.path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o777
                }
                #[cfg(windows)]
                {
                    mode
                }
            };
            let mut staging = tempfile::Builder::new();
            staging.prefix(".tdesk-").suffix(".part");
            #[cfg(unix)]
            let mut tmp = staging.tempfile_in(&dir.path)?;
            #[cfg(windows)]
            let mut tmp = staging.make_in(&dir.path, private_file)?;
            let mut count = 0;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                count += n as u64;
                ensure!(count <= size, "Source grew while copying");
                tmp.write_all(&buf[..n])?;
                progress(count, size)?;
            }
            ensure!(count == size, "Source changed while copying");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(mode))?;
            }
            #[cfg(windows)]
            let _ = mode;
            tmp.as_file().sync_all()?;
            validate()?;
            progress(count, size)?;
            if new {
                tmp.into_temp_path().persist_noclobber(&loc.path)?;
            } else {
                #[cfg(unix)]
                tmp.persist(&loc.path)?;
                #[cfg(windows)]
                replace_windows(tmp, &loc.path)?;
            }
        }
        Ok(())
    }
    pub fn delete(&self, loc: &Location) -> Result<()> {
        ensure!(
            !loc.is_pc() && loc.parent().is_some(),
            "Cannot delete a filesystem root"
        );
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            let path = loc.address();
            if r.request(r.sftp.lstat(&path))?.attrs.file_type().is_dir() {
                r.request(r.sftp.rmdir(path))?;
            } else {
                r.request(r.sftp.remove(path))?;
            }
        } else {
            trash::delete(&loc.path)?;
        }
        Ok(())
    }
    pub fn mkdir_private(&self, loc: &Location) -> Result<()> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.request(r.sftp.mkdir(loc.address(), permissions(0o700)))?;
        } else {
            #[cfg(not(unix))]
            let dir = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(&loc.path)?;
            }
            #[cfg(not(unix))]
            dir.create(&loc.path)?;
        }
        Ok(())
    }
    pub fn mkdir(&self, loc: &Location) -> Result<()> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.request(r.sftp.mkdir(loc.address(), FileAttributes::empty()))?;
        } else {
            fs::create_dir(&loc.path)?
        }
        Ok(())
    }
    pub fn prefix(&self, loc: &Location, n: usize) -> Result<Vec<u8>> {
        self.prefix_until(loc, n, |_| Ok(()))
    }
    pub fn prefix_until(
        &self,
        loc: &Location,
        n: usize,
        mut progress: impl FnMut(usize) -> Result<()>,
    ) -> Result<Vec<u8>> {
        let mut read = |input: &mut dyn Read| -> Result<Vec<u8>> {
            let mut data = Vec::new();
            let mut buf = vec![0; n.min(128 << 10)];
            while data.len() < n {
                let len = buf.len().min(n - data.len());
                let size = input.read(&mut buf[..len])?;
                if size == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..size]);
                progress(data.len())?;
            }
            Ok(data)
        };
        if loc.remote {
            self.0
                .as_ref()
                .unwrap()
                .with_reader(loc, |input| read(input))
        } else {
            ensure!(loc.path.is_file(), "Not a regular file");
            read(&mut fs::File::open(&loc.path)?)
        }
    }
    pub fn rename(&self, from: &Location, to: &Location) -> Result<()> {
        if from.remote {
            let r = self.0.as_ref().unwrap();
            r.request(r.sftp.rename(from.address(), to.address()))?;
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
                windows::rename(from, to)?;
            }
        }
        Ok(())
    }
    pub fn download(
        &self,
        loc: &Location,
        sink: &mut impl Write,
        limit: u64,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        let r = self.0.as_ref().unwrap();
        r.with_reader(loc, |input| {
            let attrs = r.request(r.sftp.fstat(input.handle))?.attrs;
            let size = attrs.size.context("Missing file size")?;
            ensure!(size <= limit, "File exceeds {} MiB limit", limit >> 20);
            let mut buf = vec![0; r.read_len];
            let mut count = 0;
            loop {
                ensure!(!cancelled(), "Download cancelled");
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                count += n as u64;
                ensure!(count <= size, "Source grew while downloading");
                sink.write_all(&buf[..n])?;
            }
            ensure!(count == size, "Source changed while downloading");
            Ok(())
        })
    }
    pub fn copy(
        &self,
        from: &Location,
        dir: &Location,
        mut progress: impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<u64> {
        self.copy_to(from, &dir.join(&from.name())?, None, &mut progress)
    }
    pub fn target_exists(&self, loc: &Location) -> Result<bool> {
        if loc.remote {
            self.0.as_ref().unwrap().exists(&loc.address())
        } else {
            Ok(loc.path.try_exists()?)
        }
    }
    pub fn canonical_dir(&self, loc: &Location) -> Result<Location> {
        let path = if loc.remote {
            self.0.as_ref().unwrap().home(&loc.address())?
        } else {
            loc.path.canonicalize()?
        };
        Ok(Location {
            remote: loc.remote,
            path,
        })
    }
    pub fn overwrite_stamp(&self, loc: &Location) -> Result<Option<Stamp>> {
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            if !r.posix_rename {
                return Ok(None);
            }
            let m = r.request(r.sftp.lstat(loc.address()))?.attrs;
            if m.file_type().is_file()
                && let (Some(size), Ok(modified)) = (m.size, m.modified())
            {
                return Ok(Some(Stamp { size, modified }));
            }
            Ok(None)
        } else {
            let m = loc.path.symlink_metadata()?;
            if !m.is_file() {
                return Ok(None);
            }
            Ok(Some(Stamp {
                size: m.len(),
                modified: m.modified()?,
            }))
        }
    }
    pub fn copy_to(
        &self,
        from: &Location,
        to: &Location,
        replace: Option<Stamp>,
        mut progress: impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<u64> {
        let mut transfer = |reader: &mut dyn Read, size: u64, mode: u32| -> Result<u64> {
            progress(0, size)?;
            // A copy may change owner and group. Never grant group/other access.
            self.save(
                to,
                replace.map_or(Publish::Create, Publish::Overwrite),
                reader,
                size,
                mode & 0o700,
                &mut progress,
            )?;
            Ok(size)
        };
        if from.remote {
            let r = self.0.as_ref().unwrap();
            r.with_reader(from, |input| {
                let meta = r.request(r.sftp.fstat(input.handle))?.attrs;
                ensure!(!meta.is_dir(), "Select regular files to copy");
                transfer(
                    input,
                    meta.size.context("File size unavailable")?,
                    meta.permissions.unwrap_or(0o600),
                )
            })
        } else {
            ensure!(from.path.is_file(), "Select regular files to copy");
            let mut input = fs::File::open(&from.path)?;
            let meta = input.metadata()?;
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode()
            };
            #[cfg(windows)]
            let mode = 0o600;
            transfer(&mut input, meta.len(), mode)
        }
    }
}
