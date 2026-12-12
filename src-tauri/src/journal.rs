//! Read-only NTFS change broker. No path, file content or file name crosses the pipe.
use crate::volume;
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    os::windows::io::AsRawHandle,
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{Pipes::GetNamedPipeServerProcessId, Services::*},
};
pub const PIPE: &str = r"\\.\pipe\QingFeng.ChangeLog.v1";
pub const NAME: &str = "QingFengChangeLog";
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn server() -> Option<u32> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return None;
        }
        let svc = OpenServiceW(scm, wide(NAME).as_ptr(), SERVICE_QUERY_STATUS);
        CloseServiceHandle(scm);
        if svc.is_null() {
            return None;
        }
        let mut state = SERVICE_STATUS_PROCESS::default();
        let mut n = 0;
        let ok = QueryServiceStatusEx(
            svc,
            SC_STATUS_PROCESS_INFO,
            (&mut state as *mut SERVICE_STATUS_PROCESS).cast(),
            std::mem::size_of_val(&state) as u32,
            &mut n,
        );
        CloseServiceHandle(svc);
        (ok != 0 && state.dwCurrentState == SERVICE_RUNNING).then_some(state.dwProcessId)
    }
}
pub fn installed() -> bool {
    server().is_some()
}
type Delta = (i64, i64, Option<HashSet<i64>>);
pub fn changes(d: &str, id: i64, pos: i64) -> Option<Delta> {
    if let Some(j) = volume::Journal::open(d) {
        return Some((j.id, j.next, j.changed(id, pos)));
    }
    let pid = server()?;
    let mut f = (0..12).find_map(|n| {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS)
            .open(PIPE)
            .ok()
    })?;
    let mut actual = 0;
    if unsafe { GetNamedPipeServerProcessId(f.as_raw_handle(), &mut actual) } == 0 || actual != pid
    {
        return None;
    }
    let mut req = [0u8; 17];
    req[0] = d.as_bytes()[0];
    req[1..9].copy_from_slice(&id.to_le_bytes());
    req[9..].copy_from_slice(&pos.to_le_bytes());
    f.write_all(&req).ok()?;
    let mut size = [0; 4];
    f.read_exact(&mut size).ok()?;
    let n = u32::from_le_bytes(size);
    if n > 2_000_000 {
        return None;
    }
    let mut buf = vec![0; n as usize];
    f.read_exact(&mut buf).ok()?;
    let _ = f.write_all(&[1]);
    serde_json::from_slice(&buf).ok()
}
