//! Optional local Everything IPC v1. A failed, incomplete, or timed-out response
//! is never treated as an empty drive. Only the drive letter and size are queried.
//! Protocol: https://www.voidtools.com/support/everything/sdk/ipc/
use std::{
    cell::RefCell,
    path::{Component, Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const REPLY: usize = 0x5146;
const MAX_ITEMS: u32 = 100_000;
const QUERY_UNICODE: usize = 2;
const DB_READY: usize = 401;
const FILE_INFO_INDEXED: usize = 411;
const FILE_SIZE: isize = 1;
#[repr(C)]
struct Packet {
    kind: usize,
    len: u32,
    data: *const u8,
}
struct Receiver(HWND);
impl Drop for Receiver {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.0, Some(receive), REPLY);
            DestroyWindow(self.0);
        }
    }
}
thread_local! {static RESPONSE:RefCell<Option<Vec<u8>>>=const {RefCell::new(None)};}

// WM_COPYDATA owns the bytes only until we return. Copy them before parsing,
// and keep the receiving window and its inbox on the calling worker thread.
unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    server: usize,
) -> isize {
    if msg != WM_COPYDATA {
        return DefSubclassProc(hwnd, msg, wp, lp);
    }
    if lp == 0 || (wp != 0 && wp != server) {
        return 0;
    }
    let packet = &*(lp as *const Packet);
    if packet.kind != REPLY
        || packet.data.is_null()
        || !(28..=32 * 1024 * 1024).contains(&packet.len)
    {
        return 0;
    }
    let bytes = std::slice::from_raw_parts(packet.data, packet.len as usize);
    RESPONSE.set(Some(bytes.to_vec()));
    1
}
fn number(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn string(b: &[u8], offset: usize) -> Option<String> {
    let mut v = Vec::new();
    for &x in b.get(offset..)?.as_chunks::<2>().0.iter().take(32768) {
        let ch = u16::from_le_bytes(x);
        if ch == 0 {
            return String::from_utf16(&v).ok();
        }
        v.push(ch);
    }
    None
}
fn parse(b: &[u8], root: &Path) -> Option<Vec<PathBuf>> {
    // LISTW: seven 32-bit fields followed by 12-byte ITEMW records.
    let count = number(b, 20)?;
    if count == 0 || count > MAX_ITEMS || count != number(b, 8)? || number(b, 24)? != 0 {
        return None;
    }
    let end = 28 + 12 * count as usize;
    b.get(..end)?;
    let mut out = Vec::with_capacity(count as usize);
    for at in (28..end).step_by(12) {
        if number(b, at)? != 0 {
            return None;
        }
        let name = number(b, at + 4)? as usize;
        let dir = number(b, at + 8)? as usize;
        if name < end || dir < end {
            return None;
        }
        let name = string(b, name)?;
        let dir = string(b, dir)?;
        if name.is_empty() || name.contains(['\\', '/', ':']) || name == "." || name == ".." {
            return None;
        }
        let mut p = if dir.len() == 2 && root.to_str()?.starts_with(&dir) {
            root.to_path_buf()
        } else {
            PathBuf::from(dir)
        };
        p.push(name);
        let relative = p.strip_prefix(root).ok()?;
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
            || relative.to_str()?.contains(':')
        {
            return None;
        }
        out.push(p);
    }
    Some(out)
}
fn send(server: HWND, msg: u32, w: usize, l: isize) -> bool {
    let mut value = 0;
    unsafe {
        let r = SendMessageTimeoutW(server, msg, w, l, SMTO_ABORTIFHUNG, 500, &mut value);
        r != 0 && value != 0
    }
}
// Everything supports named instances, e.g. a desktop search integration.
unsafe extern "system" fn named(hwnd: HWND, data: isize) -> i32 {
    let mut name = [0u16; 256];
    let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
    if len > 0
        && String::from_utf16_lossy(&name[..len as usize])
            .starts_with("EVERYTHING_TASKBAR_NOTIFICATION_(")
    {
        *(data as *mut HWND) = hwnd;
        return 0;
    }
    1
}
fn local_instance() -> HWND {
    let mut server = unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), null()) };
    if server.is_null() {
        unsafe {
            EnumWindows(Some(named), &mut server as *mut _ as isize);
        }
    }
    server
}
pub fn query(root: &Path, min: u64, stop: &AtomicBool) -> Option<Vec<PathBuf>> {
    let disk = root.to_str()?;
    if disk.len() != 3 || !disk.as_bytes()[0].is_ascii_uppercase() || !disk.ends_with(":\\") {
        return None;
    }
    let server = local_instance();
    if server.is_null()
        || !send(server, WM_USER, DB_READY, 0)
        || !send(server, WM_USER, FILE_INFO_INDEXED, FILE_SIZE)
    {
        return None;
    }
    RESPONSE.set(None);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    let _receiver = Receiver(hwnd);
    if unsafe { SetWindowSubclass(hwnd, Some(receive), REPLY, server as usize) } == 0 {
        return None;
    }
    let mut request = Vec::new();
    for word in [hwnd as u32, REPLY as u32, 0, 0, MAX_ITEMS] {
        request.extend(word.to_le_bytes());
    }
    request.extend(
        format!("file: {disk} size:>={min}\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    let packet = Packet {
        kind: QUERY_UNICODE,
        len: request.len() as u32,
        data: request.as_ptr(),
    };
    if !send(
        server,
        WM_COPYDATA,
        hwnd as usize,
        &packet as *const _ as isize,
    ) {
        return None;
    }
    let started = Instant::now();
    while !stop.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(2) {
        // PeekMessage dispatches synchronous cross-thread sends, including WM_COPYDATA.
        unsafe {
            let mut msg = std::mem::zeroed();
            PeekMessageW(&mut msg, hwnd, 0, 0, PM_NOREMOVE);
        }
        if let Some(b) = RESPONSE.take() {
            return parse(&b, root);
        }
        unsafe {
            MsgWaitForMultipleObjectsEx(0, null(), 40, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_or_incomplete_reply_is_not_a_scan() {
        let mut b = vec![0; 40];
        let root = Path::new(r"C:\");
        b[8] = 2;
        b[20] = 1;
        b[32] = 40;
        b[36] = 44;
        b.extend("a\0C:\\test\0".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(parse(&b, root).is_none());
        b[8] = 1;
        assert_eq!(parse(&b, root).unwrap()[0], Path::new(r"C:\test\a"));
        assert!(parse(&b, Path::new(r"D:\")).is_none());
        for i in 0..b.len() {
            assert!(parse(&b[..i], root).is_none())
        }
    }
    #[test]
    #[ignore]
    fn local_index() {
        for d in crate::native::drives() {
            let start = Instant::now();
            let hits = query(
                &PathBuf::from(format!("{}\\", d.id)),
                50 * 1024 * 1024,
                &AtomicBool::new(false),
            );
            println!(
                "{} index candidates {:?} in {:?}",
                d.id,
                hits.as_ref().map(Vec::len),
                start.elapsed()
            );
        }
    }
}
