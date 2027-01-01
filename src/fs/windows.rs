use super::{Entry, Location};
use anyhow::Result;
use std::{fs, path::Path};
pub(super) fn drives() -> Result<Vec<Entry>> {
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
// Apply an owner-only DACL at creation, before any contents reach a shared folder.
pub(super) fn private_file(path: &Path) -> std::io::Result<fs::File> {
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
pub(super) fn replace_windows(tmp: tempfile::NamedTempFile, dest: &Path) -> Result<()> {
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

pub(super) fn rename(from: &super::Location, to: &super::Location) -> anyhow::Result<()> {
    use anyhow::ensure;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (old, new) = (wide(&from.path), wide(&to.path));
    ensure!(
        !old[..old.len() - 1].contains(&0) && !new[..new.len() - 1].contains(&0),
        "Invalid path"
    );
    // NUL-terminated paths remain live for the call. MoveFileW refuses existing destinations.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(old.as_ptr(), new.as_ptr()) }
        == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }

    Ok(())
}
