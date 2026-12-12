//! Read directory metadata in batches, including allocation and NTFS file IDs.
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{Ioctl::*, Power::*, IO::DeviceIoControl},
};
pub const UNSAFE: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
pub struct Row {
    pub name: String,
    pub id: i64,
    pub size: i64,
    pub used: i64,
    pub modified: i64,
    pub flags: u32,
}
pub fn battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) != 0 && status.ACLineStatus == 0 }
}
pub fn directory(p: &Path) -> io::Result<(i64, Vec<Row>)> {
    let f = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    let h = f.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(h, &mut info) } == 0
        || info.dwFileAttributes & UNSAFE != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let id = (i64::from(info.nFileIndexHigh) << 32) | i64::from(info.nFileIndexLow);
    let mut entries = Vec::new();
    let mut buffer = vec![0u64; 8192];
    loop {
        // Win32 requires aligned storage. Bounds-check offsets and UTF-16 lengths
        // before copying the variable-length name from the OS-owned record.
        let len = buffer.len() * 8;
        if unsafe {
            GetFileInformationByHandleEx(
                h,
                FileIdBothDirectoryInfo,
                buffer.as_mut_ptr().cast(),
                len as u32,
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(18) {
                break;
            }
            return Err(e);
        }
        let base = buffer.as_ptr().cast::<u8>();
        let mut cursor = 0;
        loop {
            if cursor + size_of::<FILE_ID_BOTH_DIR_INFO>() > len || !cursor.is_multiple_of(8) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let rec = unsafe { &*base.add(cursor).cast::<FILE_ID_BOTH_DIR_INFO>() };
            let start = cursor + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let bytes = rec.FileNameLength as usize;
            if start + bytes > len || !bytes.is_multiple_of(2) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let chars =
                unsafe { std::slice::from_raw_parts(base.add(start).cast::<u16>(), bytes / 2) };
            if let Ok(name) = String::from_utf16(chars) {
                if name != "." && name != ".." && !name.contains(['\\', '/', ':', '\0']) {
                    entries.push(Row {
                        name,
                        id: rec.FileId,
                        size: rec.EndOfFile.max(0),
                        used: rec.AllocationSize.max(0),
                        modified: rec.LastWriteTime,
                        flags: rec.FileAttributes,
                    });
                }
            }
            if rec.NextEntryOffset == 0 {
                break;
            }
            cursor += rec.NextEntryOffset as usize;
        }
    }
    Ok((id, entries))
}
pub fn serial(d: &str) -> u32 {
    let path: Vec<u16> = format!("{d}\\\0").encode_utf16().collect();
    let mut n = 0;
    unsafe {
        GetVolumeInformationW(
            path.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut n,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        );
    }
    n
}

// Read an existing journal only. Missing permissions, rollover and unsupported
// record versions cause a fresh walk. We never create or reconfigure a journal.
pub struct Journal {
    file: File,
    pub id: i64,
    pub next: i64,
    first: i64,
}
impl Journal {
    pub fn open(d: &str) -> Option<Self> {
        let file = OpenOptions::new()
            .access_mode(0x80000000)
            .open(format!(r"\\.\{d}"))
            .ok()?;
        let mut data = USN_JOURNAL_DATA_V0::default();
        let mut bytes = 0;
        if unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_QUERY_USN_JOURNAL,
                std::ptr::null(),
                0,
                (&mut data as *mut USN_JOURNAL_DATA_V0).cast(),
                size_of::<USN_JOURNAL_DATA_V0>() as u32,
                &mut bytes,
                std::ptr::null_mut(),
            )
        } == 0
            || bytes < size_of::<USN_JOURNAL_DATA_V0>() as u32
        {
            return None;
        }
        Some(Self {
            file,
            id: data.UsnJournalID as i64,
            next: data.NextUsn,
            first: data.FirstUsn,
        })
    }
    pub fn changed(&self, id: i64, mut pos: i64) -> Option<HashSet<i64>> {
        if self.id != id
            || pos < self.first
            || pos > self.next
            || self.next - pos > 64 * 1024 * 1024
        {
            return None;
        }
        let mut dirs = HashSet::new();
        let mut buf = vec![0u8; 65536];
        while pos < self.next {
            let req = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: pos,
                ReasonMask: 0x7fff_ffff,
                UsnJournalID: id as u64,
                ..Default::default()
            };
            let mut n = 0;
            if unsafe {
                DeviceIoControl(
                    self.file.as_raw_handle(),
                    FSCTL_READ_USN_JOURNAL,
                    (&req as *const READ_USN_JOURNAL_DATA_V0).cast(),
                    size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut n,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return None;
            }
            let data = buf.get(..n as usize)?;
            let end = i64::from_le_bytes(data.get(..8)?.try_into().ok()?);
            if end <= pos {
                return None;
            }
            pos = end;
            let mut records = &data[8..];
            while !records.is_empty() {
                let len = u32::from_le_bytes(records.get(..4)?.try_into().ok()?) as usize;
                if len < 60 || records.get(4..6)? != [2, 0] || dirs.len() > 65535 {
                    return None;
                }
                dirs.insert(i64::from_le_bytes(records.get(16..24)?.try_into().ok()?));
                records = records.get(len..)?;
            }
        }
        Some(dirs)
    }
}
