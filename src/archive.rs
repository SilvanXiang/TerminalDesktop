use crate::{
    Msg,
    desk::Desk,
    fs::{Location, Store},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

type Cancel = Arc<AtomicBool>;

pub fn supported(name: &str) -> bool {
    matches!(crate::apps::extension(name).as_str(), "zip" | "rar" | "7z")
}

struct Checked<'a, R>(R, &'a AtomicBool);
impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelled"));
        }
        self.0.read(buf)
    }
}

const MAX_ENTRIES: usize = 10_000;
const MAX_OUTPUT: u64 = 4 << 30;

fn space_budget(dir: &Path) -> Result<u64> {
    #[cfg(unix)]
    let free = {
        let stat = rustix::fs::statvfs(dir)?;
        stat.f_bavail.saturating_mul(stat.f_frsize)
    };
    #[cfg(windows)]
    let free = {
        use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let path: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0;
        // The path stays NUL-terminated and available is writable for this call.
        if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, null_mut(), null_mut()) }
            == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        available
    };
    // Leave room for directory entries, allocation rounding and other programs.
    let budget = free.saturating_sub(128 << 20).min(MAX_OUTPUT);
    ensure!(budget > 0, "Insufficient space for archive staging");
    Ok(budget)
}

fn check_entries(sizes: impl ExactSizeIterator<Item = u64>, mut budget: u64) -> Result<()> {
    ensure!(
        sizes.len() <= MAX_ENTRIES,
        "Archive exceeds {MAX_ENTRIES} entries"
    );
    for size in sizes {
        budget = budget
            .checked_sub(size)
            .context("Archive exceeds extraction budget")?;
    }
    Ok(())
}

fn copy_entry(reader: &mut dyn Read, out: &mut File, remaining: &mut u64) -> io::Result<()> {
    *remaining -= io::copy(&mut reader.take(*remaining), out)?;
    if *remaining == 0 && reader.read(&mut [0])? != 0 {
        return Err(io::Error::other("Archive exceeds extraction budget"));
    }
    Ok(())
}

fn extract(source: &Path, dest: &Path, cancel: &Cancel) -> Result<()> {
    let limit = space_budget(dest.parent().unwrap())?;
    extract_with_limit(source, dest, cancel, limit)
}

fn extract_with_limit(source: &Path, dest: &Path, cancel: &Cancel, limit: u64) -> Result<()> {
    fs::create_dir(dest)?;
    let mut remaining = limit;
    // Only regular files and directories in a fresh staging directory.
    let mut unpack = |name: &str, dir: bool, reader: &mut dyn Read| -> io::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelled"));
        }
        let mut path = dest.to_owned();
        for part in name.trim_end_matches(['/', '\\']).split(['/', '\\']) {
            if part == "." {
                continue;
            }
            if part.is_empty()
                || part.trim_end_matches([' ', '.']).is_empty()
                || part.contains([':', '\0'])
            {
                return Err(io::Error::other("Unsafe archive path"));
            }
            path.push(part);
        }
        if dir {
            return fs::create_dir_all(path);
        }
        fs::create_dir_all(path.parent().unwrap())?;
        copy_entry(
            &mut Checked(reader, cancel),
            &mut File::create_new(path)?,
            &mut remaining,
        )
    };
    match crate::apps::extension(source.to_str().context("Invalid archive name")?).as_str() {
        "zip" => {
            let mut zip = zip::ZipArchive::new(File::open(source)?)?;
            ensure!(
                zip.len() <= MAX_ENTRIES,
                "Archive exceeds {MAX_ENTRIES} entries"
            );
            let mut declared = limit;
            for i in 0..zip.len() {
                declared = declared
                    .checked_sub(zip.by_index_data(i)?.size())
                    .context("Archive exceeds extraction budget")?;
            }
            for i in 0..zip.len() {
                let mut f = zip.by_index(i)?;
                ensure!(
                    f.enclosed_name().is_some() && !f.is_symlink(),
                    "Unsafe ZIP entry"
                );
                let name = f.name()?.into_owned();
                unpack(&name, f.is_dir(), &mut f)?;
            }
        }
        "7z" => {
            let mut seven = sevenz_rust2::ArchiveReader::new_with_memory_limit(
                File::open(source)?,
                Default::default(),
                256 << 10,
            )?;
            check_entries(seven.archive().files.iter().map(|e| e.size()), limit)?;
            seven.for_each_entries(|entry, reader| {
                unpack(entry.name(), entry.is_directory(), reader)?;
                Ok(true)
            })?;
        }
        "rar" => {
            let mut rar = rar_rs::ArchiveReader::open(source)?;
            check_entries(rar.entries().map(|e| e.unpacked_size()), limit)?;
            rar.extract_all_with(
                dest,
                rar_rs::ExtractOptions::default()
                    .max_total_unpacked_bytes(Some(limit))
                    .max_disk_write_bytes(Some(limit))
                    .max_dict_size(Some(256 << 20))
                    .skip_links(true)
                    .with_cancel(cancel.clone()),
            )?;
        }
        _ => bail!("Expected ZIP, RAR or 7z"),
    }
    Ok(())
}

fn pack(files: &[Location], dest: &Path, cancel: &Cancel) -> Result<()> {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    let visit = |emit: &mut dyn FnMut(&Path, &str, bool) -> Result<()>| -> Result<()> {
        let mut paths: Vec<_> = files.iter().map(|f| (f.path.clone(), f.name())).collect();
        while let Some((path, name)) = paths.pop() {
            ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
            let m = path.symlink_metadata()?;
            ensure!(
                m.is_file() || m.is_dir(),
                "Cannot archive link or special file: {name}"
            );
            #[cfg(windows)]
            ensure!(
                std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 == 0,
                "Cannot archive reparse point: {name}"
            );
            emit(&path, &name, m.is_dir())?;
            if m.is_dir() {
                for e in fs::read_dir(&path)? {
                    let e = e?;
                    let part = e
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("Non-UTF8 file name"))?;
                    ensure!(!part.contains('\\'), "Unsupported file name");
                    paths.push((e.path(), format!("{name}/{part}")));
                }
            }
        }
        Ok(())
    };
    match crate::apps::extension(dest.to_str().context("Invalid archive name")?).as_str() {
        "zip" => {
            let mut zip = zip::ZipWriter::new(File::create_new(dest)?);
            visit(&mut |path, name, dir| {
                let opts = zip::write::SimpleFileOptions::default();
                if dir {
                    zip.add_directory(name, opts)?
                } else {
                    let mut input = File::open(path)?;
                    zip.start_file(
                        name,
                        opts.large_file(input.metadata()?.len() >= u32::MAX as u64),
                    )?;
                    io::copy(&mut Checked(&mut input, cancel), &mut zip)?;
                }
                Ok(())
            })?;
            zip.finish()?;
        }
        "7z" => {
            let mut seven = ArchiveWriter::create(dest)?;
            visit(&mut |path, name, dir| {
                let input = if dir {
                    None
                } else {
                    Some(Checked(File::open(path)?, cancel))
                };
                seven.push_archive_entry(ArchiveEntry::from_path(path, name.to_owned()), input)?;
                Ok(())
            })?;
            seven.finish()?;
        }
        "rar" => {
            let mut rar = rar_rs::ArchiveWriter::create_with(
                dest,
                rar_rs::WriterOptions::default().with_cancel(cancel.clone()),
            )?;
            visit(&mut |path, name, dir| {
                if dir {
                    rar.add_directory_as(path, name)?
                } else {
                    rar.add_path_as(path, name)?
                }
                Ok(())
            })?;
            rar.finish()?;
        }
        _ => bail!("Choose .zip, .rar or .7z"),
    }
    Ok(())
}

// The command contains only a byte count. The helper and JSON travel on stdin.
// Keep stdin open until success so the server can detect cancellation and disconnects.
fn remote_pack(
    store: &Store,
    dir: &Location,
    files: &[Location],
    name: &str,
    marker: &str,
    cancel: &Cancel,
) -> Result<bool> {
    let script = include_bytes!("pack.py");
    let params = serde_json::to_vec(&(
        dir.address(),
        marker,
        files.iter().map(Location::name).collect::<Vec<_>>(),
        name,
    ))?;
    let mut command = store.0.as_ref().unwrap().profile.ssh(false)?;
    command.arg(format!(
        "python3 -I -u -c 'import sys;exec(sys.stdin.buffer.read({}))'",
        script.len()
    ));
    run_helper(
        command,
        script,
        &params,
        cancel,
        Duration::from_secs(30 * 60),
    )
}

fn run_helper(
    command: std::process::Command,
    script: &[u8],
    params: &[u8],
    cancel: &Cancel,
    limit: Duration,
) -> Result<bool> {
    use std::process::Stdio;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        process::Command,
        time::timeout,
    };
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let mut child = Command::from(command)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap().take(8192);
        let mut response = String::new();
        let result = {
            let run = timeout(limit, async {
                // SFTP-only hosts may close the pipe before reading the script.
                let sent = async {
                    input.write_all(script).await?;
                    input.write_all(params).await?;
                    input.write_all(b"\n").await
                }
                .await;
                output.read_to_string(&mut response).await?;
                let status = child.wait().await?;
                if !status.success() && !response.lines().any(|s| s == "READY") {
                    return Ok(());
                }
                sent?;
                Ok::<_, anyhow::Error>(())
            });
            tokio::pin!(run);
            loop {
                if cancel.load(Ordering::Relaxed) {
                    break Err(anyhow::anyhow!("Cancelled"));
                }
                if let Ok(done) = timeout(Duration::from_millis(100), &mut run).await {
                    break done.context("Remote compression timed out").and_then(|v| v);
                }
            }
        };
        drop(input);
        if result.is_err()
            && timeout(Duration::from_millis(750), child.wait())
                .await
                .is_err()
        {
            child.start_kill()?;
            timeout(Duration::from_secs(2), child.wait()).await??;
        }
        result?;
        Ok::<_, anyhow::Error>(response)
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    let response = result?;
    if !response.lines().any(|s| s == "READY") {
        return Ok(false);
    }
    ensure!(
        response.lines().last() == Some("DONE"),
        "Remote archive: {}",
        response.lines().last().unwrap_or("interrupted")
    );
    Ok(true)
}

// SFTP-only servers can still use the local codecs.
fn copy_tree(
    store: &Store,
    source: &Location,
    dir: &Location,
    cancel: &Cancel,
    created: &mut Vec<Location>,
) -> Result<()> {
    let mut pending = vec![(source.clone(), dir.clone())];
    while let Some((item, parent)) = pending.pop() {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        let dest = parent.join(&item.name())?;
        if store.archive_dir(&item)? {
            store.mkdir_private(&dest)?;
            if dest.remote {
                created.push(dest.clone());
            }
            for child in store.list(&item)? {
                pending.push((child.loc, dest.clone()));
            }
        } else {
            store.copy(&item, &parent, |_, _| {
                ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
                Ok(())
            })?;
            if dest.remote {
                created.push(dest);
            }
        }
    }
    Ok(())
}

fn run(
    store: &Store,
    dir: &Location,
    mut files: Vec<Location>,
    name: &str,
    unpack: bool,
    cancel: &Cancel,
) -> Result<()> {
    let target = dir.join(name)?;
    let mut temp = tempfile::Builder::new();
    temp.prefix(".tdesk-").rand_bytes(16);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = if dir.remote {
        ensure!(
            !store.list(dir)?.iter().any(|e| e.name == name),
            "Destination already exists"
        );
        let tmp = temp.tempdir()?;
        if !unpack {
            // A chroot can give SFTP and SSH different meanings for the same path.
            let marker = dir.join(tmp.path().file_name().unwrap().to_str().unwrap())?;
            store.write(&marker, b"", true)?;
            let result = remote_pack(store, dir, &files, name, &marker.name(), cancel);
            store.delete(&marker)?;
            if result? {
                return Ok(());
            }
        }
        tmp
    } else {
        ensure!(!target.path.try_exists()?, "Destination already exists");
        temp.tempdir_in(&dir.path)?
    };
    let tmp = Location {
        remote: false,
        path: stage.path().to_owned(),
    };
    if dir.remote {
        let input = tmp.join("inputs")?;
        store.mkdir(&input)?;
        for file in &mut files {
            if unpack {
                ensure!(!store.archive_dir(file)?, "Expected a regular archive");
                let limit = space_budget(&input.path)?;
                store.copy(file, &input, |_, size| {
                    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
                    ensure!(size <= limit, "Archive exceeds staging budget");
                    Ok(())
                })?;
            } else {
                copy_tree(store, file, &input, cancel, &mut Vec::new())?;
            }
            *file = input.join(&file.name())?;
        }
    }
    let out = tmp.join("output")?;
    store.mkdir(&out)?;
    let result = out.join(name)?;
    if unpack {
        extract(&files[0].path, &result.path, cancel)?
    } else {
        pack(&files, &result.path, cancel)?
    }
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    if !dir.remote {
        return store.rename(&result, &target);
    }
    if !unpack {
        return copy_tree(store, &result, dir, cancel, &mut Vec::new());
    }
    let staging = dir.join(&tmp.name())?;
    store.mkdir_private(&staging)?;
    let mut created = Vec::new();
    let upload = copy_tree(store, &result, &staging, cancel, &mut created).and_then(|_| {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        store.rename(&staging.join(name)?, &target)
    });
    // Only delete paths created by this transfer, children before their parents.
    if let Err(err) = &upload {
        for path in created.iter().rev() {
            store
                .delete(path)
                .with_context(|| format!("{err} · could not clean up {}", staging.address()))?;
        }
    }
    store
        .delete(&staging)
        .with_context(|| format!("Could not clean up {}", staging.address()))?;
    upload
}
impl Desk {
    pub fn archive(
        &mut self,
        dir: Location,
        files: Vec<Location>,
        name: String,
        unpack: bool,
    ) -> Result<()> {
        ensure!(self.copying.is_none(), "One transfer is already running");
        dir.join(&name)?;
        ensure!(unpack || supported(&name), "Choose .zip, .rar or .7z");
        let cancel = Arc::new(AtomicBool::new(false));
        self.copying = Some(cancel.clone());
        let (store, tx) = (self.store.clone(), self.tx.clone());
        self.transfer = if unpack {
            "Extracting · F12 cancel"
        } else {
            "Compressing · F12 cancel"
        }
        .into();
        std::thread::spawn(move || {
            let result =
                run(&store, &dir, files, &name, unpack, &cancel).map(|_| format!("Created {name}"));
            let _ = tx.send(Msg::Archived(dir, result));
        });
        Ok(())
    }
}
