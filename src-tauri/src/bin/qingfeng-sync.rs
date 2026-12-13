#![windows_subsystem = "windows"]
#![allow(dead_code)]
#[path = "../journal.rs"]
mod journal;
#[path = "../volume.rs"]
mod volume;
use journal::{wide, NAME, PIPE};
use std::{
    io::{Read, Write},
    os::windows::io::FromRawHandle,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
    Storage::FileSystem::*,
    System::{Pipes::*, Services::*},
};
static STOP: AtomicBool = AtomicBool::new(false);
unsafe extern "system" fn control(
    code: u32,
    _: u32,
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) -> u32 {
    if code == SERVICE_CONTROL_STOP {
        STOP.store(true, Ordering::Release);
    }
    0
}
fn serve(mut file: std::fs::File) -> Option<()> {
    let mut b = [0; 17];
    for _ in 0..40 {
        if file.read(&mut b).ok() == Some(17) {
            if !b[0].is_ascii_uppercase() {
                return None;
            }
            let d = format!("{}:", b[0] as char);
            if unsafe { GetDriveTypeW(wide(&format!("{d}\\")).as_ptr()) } != 3 {
                return None;
            }
            let j = volume::Journal::open(&d)?;
            let id = i64::from_le_bytes(b[1..9].try_into().ok()?);
            let pos = i64::from_le_bytes(b[9..].try_into().ok()?);
            let out = serde_json::to_vec(&(j.id, j.next, j.changed(id, pos))).ok()?;
            file.write_all(&(out.len() as u32).to_le_bytes()).ok()?;
            file.write_all(&out).ok()?;
            for _ in 0..100 {
                let mut ack = [0];
                match file.read(&mut ack) {
                    Err(e) if e.raw_os_error() == Some(232) => {}
                    _ => break,
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            return Some(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}
unsafe extern "system" fn service(_: u32, _: *mut *mut u16) {
    let h = RegisterServiceCtrlHandlerExW(wide(NAME).as_ptr(), Some(control), std::ptr::null());
    if h.is_null() {
        return;
    }
    let mut status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: SERVICE_RUNNING,
        dwControlsAccepted: SERVICE_ACCEPT_STOP,
        ..Default::default()
    };
    let mut sd = null_mut();
    if ConvertStringSecurityDescriptorToSecurityDescriptorW(
        wide("D:P(A;;GA;;;SY)(A;;GRGW;;;IU)").as_ptr(),
        SDDL_REVISION_1,
        &mut sd,
        null_mut(),
    ) == 0
    {
        return;
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    SetServiceStatus(h, &status);
    while !STOP.load(Ordering::Acquire) {
        let pipe = CreateNamedPipeW(
            wide(PIPE).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            2_000_008,
            128,
            1000,
            &sa,
        );
        if pipe == INVALID_HANDLE_VALUE {
            break;
        }
        let file = std::fs::File::from_raw_handle(pipe);
        while !STOP.load(Ordering::Acquire) {
            if ConnectNamedPipe(pipe, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED {
                serve(file);
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    LocalFree(sd);
    status.dwCurrentState = SERVICE_STOPPED;
    status.dwControlsAccepted = 0;
    SetServiceStatus(h, &status);
}
fn install(add: bool) -> std::io::Result<()> {
    use std::{fs, os::windows::fs::MetadataExt, path::PathBuf};
    use windows_sys::Win32::UI::Shell::*;
    let mut path = [0; 260];
    if unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            path.as_mut_ptr(),
        )
    } != 0
    {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let base = PathBuf::from(String::from_utf16_lossy(
        &path[..path.iter().position(|c| *c == 0).unwrap()],
    ))
    .join("QingFengSync");
    let exe = base.join("qingfeng-sync.exe");
    if add {
        fs::create_dir(&base)?
    }
    if fs::symlink_metadata(&base)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    unsafe {
        let scm = OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        );
        if scm.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        if add {
            fs::copy(std::env::current_exe()?, &exe)?;
            let svc = CreateServiceW(
                scm,
                wide(NAME).as_ptr(),
                wide("清风空间同步").as_ptr(),
                SERVICE_START | 0x10000,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                wide(&format!("\"{}\"", exe.display())).as_ptr(),
                std::ptr::null(),
                null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if svc.is_null() {
                let err = std::io::Error::last_os_error();
                fs::remove_file(exe)?;
                fs::remove_dir(base)?;
                return Err(err);
            }
            if StartServiceW(svc, 0, std::ptr::null()) == 0 {
                let err = std::io::Error::last_os_error();
                DeleteService(svc);
                CloseServiceHandle(svc);
                fs::remove_file(exe)?;
                fs::remove_dir(base)?;
                return Err(err);
            }
            CloseServiceHandle(svc);
        } else {
            let svc = OpenServiceW(
                scm,
                wide(NAME).as_ptr(),
                SERVICE_STOP | SERVICE_QUERY_STATUS | 0x10000,
            );
            if svc.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let mut status = SERVICE_STATUS::default();
            ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
            for _ in 0..50 {
                if QueryServiceStatus(svc, &mut status) != 0
                    && status.dwCurrentState == SERVICE_STOPPED
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100))
            }
            if status.dwCurrentState != SERVICE_STOPPED {
                CloseServiceHandle(svc);
                CloseServiceHandle(scm);
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            if DeleteService(svc) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            CloseServiceHandle(svc);
            for _ in 0..50 {
                if fs::remove_file(&exe).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100))
            }
            fs::remove_dir(base)?;
        }
        CloseServiceHandle(scm);
    }
    Ok(())
}
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some(arg @ ("--install" | "--remove")) => {
            if install(arg == "--install").is_err() {
                std::process::exit(1)
            }
        }
        _ => unsafe {
            let mut name = wide(NAME);
            let table = [
                SERVICE_TABLE_ENTRYW {
                    lpServiceName: name.as_mut_ptr(),
                    lpServiceProc: Some(service),
                },
                Default::default(),
            ];
            StartServiceCtrlDispatcherW(table.as_ptr());
        },
    }
}
