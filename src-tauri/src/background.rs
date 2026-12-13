use crate::{bridge, journal, native, now, query::Args, store, volume, State};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        Mutex,
    },
    time::Duration,
};
use store::Result;
use tauri::{Emitter, Manager};
use windows_sys::Win32::{
    Foundation::*,
    System::{Ioctl::*, SystemInformation::GetTickCount, Threading::*, IO::DeviceIoControl},
    UI::{Input::KeyboardAndMouse::*, Shell::*},
};
use winreg::{enums::*, RegKey};
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Policy {
    protect: Vec<String>,
    chat: Vec<String>,
    manual: Vec<String>,
    pub off: bool,
    pub until: u64,
}
#[derive(Default)]
pub struct Background {
    pub running: AtomicBool,
    pub waiting: AtomicBool,
    pub generation: AtomicU64,
    pub policy: Mutex<Policy>,
    pub page: Mutex<Option<u8>>,
    service_change: Mutex<()>,
}
fn file() -> std::path::PathBuf {
    store::home().with_file_name("background-v1.json")
}
pub fn save(p: &Policy) -> Result<()> {
    let path = file();
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(p)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}
pub fn config(state: &State, a: &Args) -> Result<()> {
    let mut p = state.bg.policy.lock().unwrap();
    if p.protect != a.protect || p.chat != a.chat || p.manual != a.manual {
        if p.manual != a.manual {
            state.monitor.roots.lock().unwrap().clear();
        }
        p.protect.clone_from(&a.protect);
        p.chat.clone_from(&a.chat);
        p.manual.clone_from(&a.manual);
        save(&p)?;
        state.bg.generation.fetch_add(1, SeqCst);
        if state.bg.running.load(SeqCst) {
            state.monitor.stop.store(true, SeqCst)
        }
    }
    Ok(())
}
fn check_startup_owner(current: Option<&str>, expected: &str) -> Result<()> {
    if current.is_some_and(|cmd| !cmd.eq_ignore_ascii_case(expected)) {
        return Err("登录启动项已由另一份清风使用，请先在原程序中关闭登录自启。".into());
    }
    Ok(())
}
pub fn auto(value: Option<bool>) -> Result<bool> {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let command = format!("\"{}\" --background", std::env::current_exe()?.display());
    if let Some(enable) = value {
        let (reg, _) = root.create_subkey(path)?;
        let current = match reg.get_value::<String, _>("QingFeng") {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        check_startup_owner(current.as_deref(), &command)?;
        if enable {
            reg.set_value("QingFeng", &command)?
        } else if current.is_some() {
            reg.delete_value("QingFeng")?
        }
    }
    Ok(root
        .open_subkey(path)?
        .get_value::<String, _>("QingFeng")
        .is_ok_and(|cmd| cmd.eq_ignore_ascii_case(&command)))
}
pub fn control(state: &State, mode: &str, on: bool) -> Result<()> {
    if mode == "auto" {
        auto(Some(on))?;
        return Ok(());
    }
    if mode == "service" {
        let _change = state
            .bg
            .service_change
            .try_lock()
            .map_err(|_| "正在更改快速同步，请稍候。")?;
        if journal::status().0 == on {
            return Err("服务状态已变化，请重新查看设置。".into());
        }
        let helper = std::env::current_exe()?.with_file_name("qingfeng-sync.exe");
        let path = journal::wide(helper.to_str().ok_or("安装路径不可用")?);
        let arg = journal::wide(if on { "--install" } else { "--remove" });
        let mut req = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: windows_sys::core::w!("runas"),
            lpFile: path.as_ptr(),
            lpParameters: arg.as_ptr(),
            ..Default::default()
        };
        unsafe {
            if ShellExecuteExW(&mut req) == 0 {
                return Err("未获得管理员授权，辅助服务的设置没有更改。".into());
            }
            let wait = WaitForSingleObject(req.hProcess, 30000);
            let mut code = 1;
            let read_ok = GetExitCodeProcess(req.hProcess, &mut code) != 0;
            CloseHandle(req.hProcess);
            if wait != WAIT_OBJECT_0 {
                return Err("服务操作仍未确认，请稍后重新查看设置。".into());
            }
            if !read_ok || code != 0 {
                return Err("服务更改未完成。请检查管理员授权和服务状态后再试。".into());
            }
        }
        state.bg.generation.fetch_add(1, SeqCst);
        return Ok(());
    }
    let mut p = state.bg.policy.lock().unwrap();
    match mode {
        "enabled" => {
            p.off = !on;
            p.until = 0;
            state.bg.generation.fetch_add(1, SeqCst);
            if !on {
                state.monitor.stop.store(true, SeqCst)
            }
        }
        "pause" => p.until = u64::MAX,
        "15" => p.until = now() + 900,
        "60" => p.until = now() + 3600,
        "resume" => p.until = 0,
        _ => return Err("未知设置".into()),
    }
    state.monitor.deadline.store(p.until, SeqCst);
    state.monitor.pause.store(p.until > now(), SeqCst);
    if p.off {
        state.monitor.disconnect()
    }
    save(&p)
}
pub fn idle() -> bool {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        GetLastInputInfo(&mut info) != 0
            && GetTickCount().wrapping_sub(info.dwTime) >= 180_000
            && !volume::battery()
    }
}
fn full_screen() -> bool {
    let mut mode = 0;
    unsafe { SHQueryUserNotificationState(&mut mode) == 0 && matches!(mode, 2..=4) }
}
pub fn low_priority() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}
#[derive(Default)]
pub struct Load {
    time: u64,
    cpu: (u64, u64),
    disk: (i64, i64),
    over: bool,
}
impl Load {
    pub fn busy(&mut self, d: &str) -> bool {
        if self.time == now() {
            return self.over;
        }
        self.time = now();
        let mut a = FILETIME::default();
        let mut b = a;
        let mut c = a;
        let val = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        unsafe {
            GetSystemTimes(&mut a, &mut b, &mut c);
        }
        let sample = (val(a), val(b) + val(c));
        let prev = std::mem::replace(&mut self.cpu, sample);
        self.over = full_screen()
            || (prev.1 > 0
                && sample.0.saturating_sub(prev.0) * 100 < sample.1.saturating_sub(prev.1) * 28);
        if let Ok(f) = fs::OpenOptions::new()
            .access_mode(0)
            .open(format!(r"\\.\{d}"))
        {
            let mut perf = DISK_PERFORMANCE::default();
            let mut n = 0;
            if unsafe {
                DeviceIoControl(
                    f.as_raw_handle(),
                    IOCTL_DISK_PERFORMANCE,
                    std::ptr::null(),
                    0,
                    (&mut perf as *mut DISK_PERFORMANCE).cast(),
                    std::mem::size_of_val(&perf) as u32,
                    &mut n,
                    std::ptr::null_mut(),
                )
            } != 0
            {
                let last = std::mem::replace(&mut self.disk, (perf.IdleTime, perf.QueryTime));
                self.over |= perf.QueueDepth >= 3
                    || (last.1 > 0
                        && perf.QueryTime > last.1
                        && (perf.IdleTime - last.0) * 100 < (perf.QueryTime - last.1) * 35);
            }
        }
        self.over
    }
}
pub struct Foreground<'a>(&'a store::Monitor);
impl<'a> Foreground<'a> {
    pub fn new(state: &'a State) -> Self {
        state.monitor.yielding.store(true, SeqCst);
        Self(&state.monitor)
    }
}
impl Drop for Foreground<'_> {
    fn drop(&mut self) {
        self.0.yielding.store(false, SeqCst);
    }
}
fn internal_disk(d: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::*;
    let Ok(f) = fs::OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\.\{d}"))
    else {
        return false;
    };
    let q = STORAGE_PROPERTY_QUERY::default();
    let mut output = [0u64; 256];
    let mut n = 0;
    unsafe {
        if DeviceIoControl(
            f.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&q as *const STORAGE_PROPERTY_QUERY).cast(),
            std::mem::size_of_val(&q) as u32,
            output.as_mut_ptr().cast(),
            2048,
            &mut n,
            std::ptr::null_mut(),
        ) == 0
            || n < 36
        {
            return false;
        }
        let info = &*output.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>();
        !info.RemovableMedia && ![BusTypeUsb, BusType1394, BusTypeSd].contains(&info.BusType)
    }
}
pub fn defer(state: &State, heavy: bool) -> bool {
    state.guard.try_lock().is_err() || (heavy && !idle())
}
pub fn start(app: tauri::AppHandle) {
    let state = app.state::<State>();
    let policy: Policy = match fs::read(file()) {
        Ok(data) => serde_json::from_slice(&data).unwrap_or(Policy {
            off: true,
            ..Policy::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Policy::default(),
        Err(_) => Policy {
            off: true,
            ..Policy::default()
        },
    };
    *state.session.protect.lock().unwrap() = policy.protect.clone();
    *state.session.chat.lock().unwrap() = policy.chat.clone();
    *state.bg.policy.lock().unwrap() = policy;
    std::thread::spawn(move || {
        low_priority();
        let s = app.state::<State>();
        let mut ready = HashSet::new();
        let mut deferred = HashSet::new();
        let mut epoch = 0;
        let mut first = true;
        loop {
            std::thread::sleep(Duration::from_secs(if first {
                3
            } else if volume::battery() {
                45
            } else {
                12
            }));
            first = false;
            let p = s.bg.policy.lock().unwrap().clone();
            if p.off {
                continue;
            }
            if p.until > now() {
                for d in native::drives() {
                    if store::exists(&d.id) {
                        s.monitor.persist(&d.id)
                    }
                }
                continue;
            }
            if p.until > 0 {
                let _ = control(&s, "resume", true);
                let _ = app.emit("space-update", "status");
            }
            let next = s.bg.generation.load(SeqCst);
            if next != epoch {
                ready.clear();
                deferred.clear();
                s.monitor.complete.lock().unwrap().clear();
                epoch = next
            }
            let mut waiting = false;
            for d in native::drives() {
                let disk = d.id;
                let key = (disk.clone(), volume::serial(&disk));
                let exists = store::exists(&disk);
                if !exists && !internal_disk(&disk) {
                    continue;
                }
                if s.monitor.complete.lock().unwrap().remove(&key) {
                    ready.insert(key.clone());
                    deferred.remove(&key);
                }
                let init = !ready.contains(&key) || !exists;
                if exists {
                    if s.monitor.listen(&disk).is_err() {
                        s.monitor.invalidate(&disk);
                    }
                    s.monitor.persist(&disk);
                }
                if !init && !s.monitor.pending(&disk) {
                    continue;
                }
                if init && exists && !deferred.contains(&key) && !store::can_resume(&disk) {
                    deferred.insert(key.clone());
                }
                let offline = init && deferred.contains(&key) && !idle();
                if offline {
                    waiting = true;
                    if !s.monitor.pending(&disk) {
                        continue;
                    }
                }
                let heavy = !exists
                    || s.monitor.large(&disk)
                    || (init && !offline && deferred.contains(&key));
                if defer(&s, heavy) || full_screen() {
                    waiting = true;
                    continue;
                }
                let mode = if !exists {
                    "build"
                } else if init && !offline {
                    "resume"
                } else {
                    "tick"
                };
                {
                    let policy = s.bg.policy.lock().unwrap();
                    if policy.off || policy.until > now() {
                        break;
                    }
                }
                s.monitor.automatic.store(true, SeqCst);
                s.bg.running.store(true, SeqCst);
                let _ = app.emit("space-update", "status");
                let result = bridge::run(
                    "index",
                    Args {
                        disks: vec![disk],
                        mode: mode.into(),
                        protect: p.protect.clone(),
                        chat: p.chat.clone(),
                        manual: p.manual.clone(),
                        ..Default::default()
                    },
                    &s,
                );
                s.monitor.boost.store(false, SeqCst);
                s.monitor.automatic.store(false, SeqCst);
                s.bg.running.store(false, SeqCst);
                if result.is_ok() && !offline {
                    ready.insert(key);
                } else {
                    waiting = true
                }
                let _ = app.emit(
                    "space-update",
                    if result.is_ok() { "data" } else { "status" },
                );
            }
            if s.bg.waiting.swap(waiting, SeqCst) != waiting {
                let _ = app.emit("space-update", "status");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_storage() {
        let drives = native::drives();
        let main = drives.iter().find(|d| d.system).unwrap();
        assert!(internal_disk(&main.id));
    }
    #[test]
    fn do_not_change_another_installation() {
        assert!(check_startup_owner(None, "local").is_ok());
        assert!(check_startup_owner(Some("LOCAL"), "local").is_ok());
        assert!(check_startup_owner(Some("other"), "local").is_err());
    }
    #[test]
    fn foreground_yields() {
        let state = State::default();
        let guard = Foreground::new(&state);
        assert!(state.monitor.yielding.load(SeqCst));
        drop(guard);
        assert!(!state.monitor.yielding.load(SeqCst));
    }
}
