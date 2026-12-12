//! Win32-specific primitives. Only change individually verified objects by handle.
use crate::Entry;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    mem::*,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::Diagnostics::ToolHelp::*};
pub const SKIP: u32 = 1 | 4 | 0x400 | 0x1000 | 0x40000 | 0x400000;
#[derive(Serialize, Clone)]
pub struct Disk {
    pub id: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub system: bool,
}
pub fn drives() -> Vec<Disk> {
    let mut out = vec![];
    let mask = unsafe { GetLogicalDrives() };
    for n in 0..26u8 {
        if mask & (1u32 << n) == 0 {
            continue;
        }
        let id = format!("{}:", (b'A' + n) as char);
        let root: Vec<u16> = format!("{id}\\\0").encode_utf16().collect();
        unsafe {
            if GetDriveTypeW(root.as_ptr()) != 3 {
                continue;
            }
            let (mut total, mut free) = (0, 0);
            if GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) == 0 {
                continue;
            }
            let mut label = [0u16; 261];
            GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                261,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                0,
            );
            let label = String::from_utf16_lossy(&label)
                .trim_matches('\0')
                .to_string();
            let system = std::env::var("SystemDrive")
                .unwrap_or("C:".into())
                .eq_ignore_ascii_case(&id);
            out.push(Disk {
                id,
                label,
                total,
                free,
                system,
            });
        }
    }
    out
}
pub fn processes() -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err("无法检查应用运行状态".into());
        }
        let mut p: PROCESSENTRY32W = zeroed();
        p.dwSize = size_of_val(&p) as u32;
        let mut ok = Process32FirstW(h, &mut p);
        while ok != 0 {
            out.insert(
                String::from_utf16_lossy(&p.szExeFile)
                    .trim_matches('\0')
                    .to_lowercase(),
            );
            ok = Process32NextW(h, &mut p);
        }
        CloseHandle(h);
    }
    if out.is_empty() {
        return Err("无法检查运行状态".into());
    }
    Ok(out)
}
pub fn clean_path(p: &Path) -> bool {
    p.is_absolute()
        && p.ancestors()
            .all(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_attributes() & 0x400 == 0))
}
pub fn fingerprint(p: &Path) -> Option<(u64, u32)> {
    let f = OpenOptions::new()
        .access_mode(0x80)
        .custom_flags(0x00200000)
        .open(p)
        .ok()?;
    let mut m: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut m) } == 0
        || m.nNumberOfLinks != 1
        || m.dwFileAttributes & (SKIP | 16) != 0
    {
        return None;
    }
    Some((
        ((m.nFileIndexHigh as u64) << 32) | m.nFileIndexLow as u64,
        m.dwVolumeSerialNumber,
    ))
}
fn valid_handle_path(h: HANDLE, p: &Path) -> bool {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    if n == 0 || n >= buf.len() {
        return false;
    }
    let actual = String::from_utf16_lossy(&buf[..n]);
    actual
        .trim_start_matches(r"\\?\")
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(
            p.to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\'),
        )
}
pub fn change(src: &Path, dest: Option<&Path>, file: &Entry) -> Result<(), String> {
    change_object(src, dest, file, false)
}
pub fn directory_identity(src: &Path) -> Option<(u64, u32)> {
    let f = OpenOptions::new()
        .access_mode(0x80)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(src)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & (16 | SKIP) != 16
        || !valid_handle_path(f.as_raw_handle(), src)
    {
        return None;
    }
    Some((
        (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
        info.dwVolumeSerialNumber,
    ))
}
pub fn change_object(
    src: &Path,
    dest: Option<&Path>,
    file: &Entry,
    directory: bool,
) -> Result<(), String> {
    if !clean_path(src) {
        return Err("路径已变化".into());
    }
    let f = OpenOptions::new()
        .access_mode(0x10000 | 0x80)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(src)
        .map_err(|_| "占用或无权限")?;
    let h = f.as_raw_handle();
    let mut m: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(h, &mut m) } == 0 || !valid_handle_path(h, src) {
        return Err("无法核实路径".into());
    }
    let meta = f.metadata().map_err(|_| "无法读取属性")?;
    if (!directory
        && (m.nNumberOfLinks != 1
            || meta.file_size() != file.size
            || meta.last_write_time() != file.modified))
        || (m.dwFileAttributes & 16 != 0) != directory
        || m.dwFileAttributes & SKIP != 0
        || meta.creation_time() != file.created
        || file.serial != m.dwVolumeSerialNumber
        || file.identity != ((m.nFileIndexHigh as u64) << 32 | m.nFileIndexLow as u64)
    {
        return Err("文件已变化".into());
    }
    let ok = if let Some(d) = dest {
        if !d.parent().is_some_and(clean_path) || d.try_exists().unwrap_or(true) {
            return Err("目录失效或同名冲突".into());
        }
        let raw: Vec<u16> = d.as_os_str().encode_wide().collect();
        let bytes = size_of::<FILE_RENAME_INFO>() + raw.len() * 2;
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        unsafe {
            let info = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
            (*info).FileNameLength = (raw.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                raw.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                raw.len(),
            );
            SetFileInformationByHandle(h, FileRenameInfo, info.cast(), bytes as u32)
        }
    } else {
        let yes = 1u32;
        unsafe {
            SetFileInformationByHandle(h, FileDispositionInfo, (&yes as *const u32).cast(), 4)
        }
    };
    if ok == 0 {
        return Err(format!(
            "系统拒绝操作 ({})",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    Ok(())
}
pub fn pick_dir() -> Option<String> {
    use windows_sys::Win32::{System::Com::*, UI::Shell::*};
    unsafe {
        let init = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
        if init < 0 {
            return None;
        }
        let title: Vec<u16> = "请选择文件夹\0".encode_utf16().collect();
        let mut bi: BROWSEINFOW = zeroed();
        bi.lpszTitle = title.as_ptr();
        bi.ulFlags = 0x41;
        let mut display = [0u16; 260];
        bi.pszDisplayName = display.as_mut_ptr();
        let item = SHBrowseForFolderW(&bi);
        let mut buf = [0u16; 260];
        let res = if !item.is_null() && SHGetPathFromIDListW(item, buf.as_mut_ptr()) != 0 {
            Some(String::from_utf16_lossy(&buf).trim_matches('\0').into())
        } else {
            None
        };
        if !item.is_null() {
            CoTaskMemFree(item.cast())
        }
        CoUninitialize();
        res
    }
}
