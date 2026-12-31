use anyhow::{Context, Result, ensure};
use russh_sftp::{
    client::{
        RawSftpSession,
        error::Error as SftpError,
        rawsession::{Limits, SftpResult},
    },
    protocol::{FileAttributes, OpenFlags, Packet, StatusCode},
};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    runtime::Runtime,
};

const POSIX_RENAME: &str = "posix-rename@openssh.com";
const ACK_TIMEOUT: Duration = Duration::from_secs(8);
const ERROR_TAIL: usize = 8192;

async fn diagnostic_tail(mut reader: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut tail = Vec::with_capacity(ERROR_TAIL);
    let mut buf = [0; 4096];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(tail);
        }
        tail.drain(..(tail.len() + n).saturating_sub(ERROR_TAIL));
        tail.extend_from_slice(&buf[..n]);
    }
}

pub struct Remote {
    pub profile: crate::remote::Profile,
    sftp: RawSftpSession,
    posix_rename: bool,
    fsync: bool,
    read_len: usize,
    write_len: usize,
    process: Mutex<Option<Child>>,
    rt: Runtime,
}
impl Remote {
    pub fn connect(profile: crate::remote::Profile) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (sftp, child, version, limits) = rt.block_on(async {
            let mut child = Command::from(profile.ssh(true)?)
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let stream = tokio::io::join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
            let errors = tokio::spawn(diagnostic_tail(child.stderr.take().unwrap()));
            // The high-level API cannot send posix-rename or mkdir attributes.
            let mut session = RawSftpSession::new(stream);
            let version = match session.init().await {
                Ok(version) => version,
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
                            .rev()
                            .find(|s| !s.trim().is_empty())
                            .map_or_else(|| e.to_string(), str::to_owned)
                    );
                }
            };
            let mut limits = Limits::default();
            if version
                .extensions
                .get("limits@openssh.com")
                .is_some_and(|v| v == "1")
            {
                limits = Limits::from(session.limits().await?);
                session.set_limits(limits);
            }
            Ok::<_, anyhow::Error>((session, child, version, limits))
        })?;
        let supported = |name: &str| version.extensions.get(name).is_some_and(|v| v == "1");
        let packet = limits
            .packet_len
            .unwrap_or(262144)
            .min(262144)
            .saturating_sub(256);
        let chunk = |max: Option<u64>| max.unwrap_or(32768).min(packet) as usize;
        ensure!(packet > 0, "Server packet limit too small");
        Ok(Self {
            profile,
            sftp,
            posix_rename: supported(POSIX_RENAME),
            fsync: supported("fsync@openssh.com"),
            read_len: chunk(limits.read_len),
            write_len: chunk(limits.write_len),
            process: Mutex::new(Some(child)),
            rt,
        })
    }
    fn request<T>(&self, op: impl Future<Output = SftpResult<T>>) -> SftpResult<T> {
        if self.process.lock().unwrap().is_none() {
            return Err(SftpError::IO("Session ended · reconnect".into()));
        }
        let result = self.rt.block_on(op);
        if matches!(result, Err(SftpError::Timeout)) {
            self.disconnect()
        }
        result
    }
    fn disconnect(&self) {
        let _ = self.sftp.close_session();
        self.process.lock().unwrap().take();
    }
    // Raw writes wait for a STATUS response. Bound both that wait and CLOSE
    // independently of russh-sftp's request timer, polling F12 during stalls.
    fn ack<T>(
        &self,
        op: impl Future<Output = SftpResult<T>>,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<T> {
        ensure!(
            self.process.lock().unwrap().is_some(),
            "Session ended · reconnect"
        );
        let response: Result<SftpResult<T>> = self.rt.block_on(async {
            let wait = tokio::time::timeout(ACK_TIMEOUT, op);
            tokio::pin!(wait);
            loop {
                match tokio::time::timeout(Duration::from_millis(150), &mut wait).await {
                    Ok(response) => return Ok(response.unwrap_or(Err(SftpError::Timeout))),
                    Err(_) => check()?,
                }
            }
        });
        match response {
            Ok(Err(SftpError::Timeout)) => {
                self.disconnect();
                anyhow::bail!("SFTP write or close timed out · reconnect")
            }
            Err(e) => {
                self.disconnect();
                Err(e.context("SFTP transfer interrupted · reconnect"))
            }
            Ok(r) => Ok(r?),
        }
    }
    fn exists(&self, path: &str) -> Result<bool> {
        match self.request(self.sftp.stat(path)) {
            Ok(_) => Ok(true),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    pub fn attachment_path(&self, path: &str) -> Result<PathBuf> {
        ensure!(self.exists(path)?, "Missing attachment");
        self.home(path)
    }
    pub fn home(&self, path: &str) -> Result<PathBuf> {
        let name = self.request(self.sftp.realpath(path))?;
        Ok(name
            .files
            .into_iter()
            .next()
            .context("Missing canonical path")?
            .filename
            .into())
    }
    fn visit(
        &self,
        loc: &Location,
        mut cancelled: impl FnMut() -> bool,
        mut visit: impl FnMut(String, FileAttributes) -> Result<()>,
    ) -> Result<()> {
        let handle = self.request(self.sftp.opendir(loc.address()))?.handle;
        let result = (|| {
            loop {
                ensure!(!cancelled(), "Directory request cancelled");
                match self.request(self.sftp.readdir(&handle)) {
                    Ok(batch) => {
                        for e in batch.files {
                            if !matches!(e.filename.as_str(), "." | "..") {
                                visit(e.filename, e.attrs)?;
                            }
                        }
                    }
                    Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                    Err(e) => return Err(e.into()),
                }
            }
            Ok::<_, anyhow::Error>(())
        })();
        let closed = self.request(self.sftp.close(handle));
        result?;
        closed?;
        Ok(())
    }
    fn replace(&self, from: &Location, to: &Location) -> Result<()> {
        let mut data = Vec::new();
        for path in [from.address(), to.address()] {
            data.extend_from_slice(&u32::try_from(path.len())?.to_be_bytes());
            data.extend_from_slice(path.as_bytes());
        }
        match self.request(self.sftp.extended(POSIX_RENAME, data))? {
            Packet::Status(s) if s.status_code == StatusCode::Ok => Ok(()),
            Packet::Status(s) => Err(SftpError::Status(s).into()),
            _ => anyhow::bail!("Unexpected response to atomic rename"),
        }
    }
    fn with_reader<T>(
        &self,
        loc: &Location,
        read: impl FnOnce(&mut RemoteReader<'_>) -> Result<T>,
    ) -> Result<T> {
        let handle = self
            .request(
                self.sftp
                    .open(loc.address(), OpenFlags::READ, FileAttributes::empty()),
            )?
            .handle;
        let result = read(&mut RemoteReader {
            remote: self,
            handle: &handle,
            pos: 0,
        });
        let closed = self.request(self.sftp.close(handle));
        let data = result?;
        closed?;
        Ok(data)
    }
}

struct RemoteReader<'a> {
    remote: &'a Remote,
    handle: &'a str,
    pos: u64,
}
impl Read for RemoteReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(self.remote.read_len);
        match self
            .remote
            .request(self.remote.sftp.read(self.handle, self.pos, len as u32))
        {
            Ok(packet) if packet.data.len() <= len => {
                let n = packet.data.len();
                buf[..n].copy_from_slice(&packet.data);
                self.pos += n as u64;
                Ok(n)
            }
            Ok(_) => Err(std::io::Error::other("SFTP data exceeded request size")),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => Ok(0),
            Err(e) => Err(std::io::Error::other(e)),
        }
    }
}

pub use crate::location::{Entry, Location};
#[derive(Clone)]
pub struct Store(pub Option<Arc<Remote>>);

fn permissions(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    }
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
    pub fn list_until(
        &self,
        loc: &Location,
        cancelled: impl FnMut() -> bool,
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
    pub fn folder_size(&self, root: Location, scan: &std::sync::Weak<()>) -> Result<u64> {
        let mut dirs = vec![root];
        let mut bytes = 0u64;
        while let Some(dir) = dirs.pop() {
            ensure!(scan.strong_count() > 0, "Scan cancelled");
            if dir.remote {
                let r = self.0.as_ref().unwrap();
                r.visit(
                    &dir,
                    || scan.strong_count() == 0,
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
        self.save(
            loc,
            new,
            &mut &data[..],
            data.len() as u64,
            0o600,
            &mut |_, _| Ok(()),
        )
    }
    fn save(
        &self,
        loc: &Location,
        new: bool,
        reader: &mut dyn Read,
        size: u64,
        mode: u32,
        progress: &mut impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<()> {
        let dir = loc.parent().context("Missing parent directory")?;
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
        let mut data = Vec::new();
        if loc.remote {
            let r = self.0.as_ref().unwrap();
            r.with_reader(loc, |input| {
                std::io::copy(&mut input.take(n as u64), &mut data)?;
                Ok(())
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
        let to = dir.join(&from.name())?;
        let mut transfer = |reader: &mut dyn Read, size: u64, mode: u32| -> Result<u64> {
            progress(0, size)?;
            // A copy may change owner and group. Never grant group/other access.
            self.save(&to, true, reader, size, mode & 0o700, &mut progress)?;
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

// Apply an owner-only DACL at creation, before any contents reach a shared folder.
#[cfg(windows)]
fn private_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE},
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut attr = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    // Both strings are NUL-terminated. CreateFile copies the descriptor, and
    // the returned File takes ownership of the newly created handle.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::core::w!("D:P(A;;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut attr.lpSecurityDescriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_DELETE,
            &attr,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let file = if handle == INVALID_HANDLE_VALUE {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(fs::File::from_raw_handle(handle))
        };
        LocalFree(attr.lpSecurityDescriptor);
        file
    }
}

// ReplaceFileW carries the destination DACL over to the new content.
#[cfg(windows)]
fn replace_windows(tmp: tempfile::NamedTempFile, dest: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let mut tmp = tmp.into_temp_path();
    let (old, new) = (wide(dest), wide(&tmp));
    if unsafe {
        ReplaceFileW(
            old.as_ptr(),
            new.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    tmp.disable_cleanup(true);
    Ok(())
}
