use super::Location;
use anyhow::{Context, Result, ensure};
use russh_sftp::{
    client::{
        RawSftpSession,
        error::Error as SftpError,
        rawsession::{Limits, SftpResult},
    },
    protocol::{FileAttributes, OpenFlags, Packet, StatusCode},
};
use std::{io::Read, path::PathBuf, process::Stdio, sync::Mutex, time::Duration};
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
    pub(super) sftp: RawSftpSession,
    pub(super) posix_rename: bool,
    pub(super) fsync: bool,
    pub(super) read_len: usize,
    pub(super) write_len: usize,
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
    pub(super) fn request<T>(&self, op: impl Future<Output = SftpResult<T>>) -> SftpResult<T> {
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
    pub(super) fn ack<T>(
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
    pub(super) fn exists(&self, path: &str) -> Result<bool> {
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
    pub(super) fn visit(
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
    pub(super) fn replace(&self, from: &Location, to: &Location) -> Result<()> {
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
    pub(super) fn with_reader<T>(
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

pub(super) struct RemoteReader<'a> {
    remote: &'a Remote,
    pub(super) handle: &'a str,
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
