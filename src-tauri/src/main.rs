#![cfg_attr(not(test), windows_subsystem = "windows")]
mod apps;
mod background;
mod bridge;
mod folders;
mod index;
mod journal;
mod large;
mod lookup;
mod manage;
mod native;
mod query;
mod scan;
mod store;
mod vault;
mod volume;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::SystemTime,
};
use tauri::Manager;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
fn busy(process: &str, running: &HashSet<String>) -> bool {
    process
        .split('|')
        .any(|p| !p.is_empty() && running.contains(p))
}
#[derive(Serialize, Deserialize, Default, Clone)]
struct Entry {
    id: u32,
    path: String,
    label: String,
    kind: String,
    size: u64,
    mtime: u64,
    tip: String,
    routine: bool,
    busy: bool,
    proc: String,
    identity: u64,
    serial: u32,
    modified: u64,
    created: u64,
}
#[derive(Default, Deserialize)]
struct Options {
    disks: Vec<String>,
    days: u64,
    deep: bool,
    protect: Vec<String>,
    custom: Vec<String>,
}
#[derive(Default, Clone, Serialize)]
struct Progress {
    percent: usize,
    text: String,
}
#[derive(Default)]
struct State {
    bg: background::Background,
    folder: Mutex<Option<folders::Plan>>,
    monitor: store::Monitor,
    session: query::Session,
    cancel: AtomicBool,
    progress: Mutex<Progress>,
    guard: Mutex<()>,
    locations: Mutex<HashSet<String>>,
    snapshot: Mutex<(u32, Vec<Entry>, Vec<String>)>,
}
#[tauri::command]
fn disks() -> Vec<native::Disk> {
    native::drives()
}
#[tauri::command]
fn cancel(s: tauri::State<State>) {
    s.cancel.store(true, Ordering::SeqCst)
}
#[tauri::command]
fn progress(s: tauri::State<State>) -> Progress {
    s.progress.lock().unwrap().clone()
}
#[tauri::command]
async fn browse() -> Option<String> {
    tauri::async_runtime::spawn_blocking(native::pick_dir)
        .await
        .ok()
        .flatten()
}
#[tauri::command]
fn author() {
    let _ = std::process::Command::new("explorer.exe")
        .arg("https://github.com/Huayunong2")
        .spawn();
}
#[tauri::command]
async fn inventory(app: tauri::AppHandle) -> Result<Vec<vault::Batch>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<State>();
        let _g = s.guard.try_lock().map_err(|_| "任务进行中")?;
        Ok(vault::list())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn analyze(
    disks: Vec<String>,
    mut protect: Vec<String>,
    full: bool,
    app: tauri::AppHandle,
) -> Result<large::Inventory, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<State>();
        let _guard = s.guard.try_lock().map_err(|_| "请等待当前任务结束")?;
        let _yield_index = background::Foreground::new(&s);
        s.cancel.store(false, Ordering::SeqCst);
        *s.progress.lock().unwrap() = Progress::default();
        let roots: Vec<_> = native::drives()
            .into_iter()
            .filter(|d| disks.contains(&d.id))
            .map(|d| {
                protect.push(vault::root(&d.id).display().to_string());
                std::path::PathBuf::from(format!("{}\\", d.id))
            })
            .collect();
        if roots.is_empty() || roots.len() != disks.len() {
            return Err("磁盘已变化，请重新检测".into());
        }
        protect.push(store::home().parent().unwrap().display().to_string());
        let result = large::analyze(&roots, &protect, &s.cancel, &s.progress, full)?;
        if s.cancel.load(Ordering::Relaxed) {
            return Err("已停止分析，原有结果已保留".into());
        }
        *s.locations.lock().unwrap() = result.files.iter().map(|f| f.path.clone()).collect();
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn reveal(path: String, s: tauri::State<State>) -> Result<(), String> {
    if !s.locations.lock().unwrap().contains(&path) || !std::path::Path::new(&path).is_file() {
        return Err("找不到文件，请重新分析".into());
    }
    std::process::Command::new("explorer.exe")
        .arg(format!("/select,{path}"))
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法打开文件位置".into())
}
#[tauri::command]
async fn scan_files(opt: Options, app: tauri::AppHandle) -> Result<(u32, scan::Findings), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<State>();
        let _g = s.guard.try_lock().map_err(|_| "请等待当前任务结束")?;
        let _yield_index = background::Foreground::new(&s);
        let mounted = native::drives();
        if opt.days > 365
            || opt.disks.is_empty()
            || opt
                .disks
                .iter()
                .any(|id| !mounted.iter().any(|d| &d.id == id))
        {
            return Err("请重新选择可用的本地磁盘".to_string());
        }
        s.cancel.store(false, Ordering::SeqCst);
        *s.progress.lock().unwrap() = Progress::default();
        let protect = opt.protect.clone();
        let found = scan::collect(opt, &s.cancel, &s.progress)?;
        if s.cancel.load(Ordering::Relaxed) {
            return Err("扫描已取消，保留上次结果".into());
        }
        let mut last = s.snapshot.lock().unwrap();
        let n = last.0 + 1;
        *last = (n, found.items.clone(), protect);
        Ok((n, found))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn operate(
    op: String,
    token: String,
    ids: HashSet<u32>,
    revision: u32,
    app: tauri::AppHandle,
) -> Result<vault::Report, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<State>();
        let _g = s.guard.try_lock().map_err(|_| "请等待当前任务结束")?;
        let _yield_index = background::Foreground::new(&s);
        let mut last = s.snapshot.lock().unwrap();
        if op == "hold" && last.0 != revision {
            return Err("结果已过期，请重新扫描".into());
        }
        s.cancel.store(false, Ordering::SeqCst);
        *s.progress.lock().unwrap() = Progress::default();
        let result = vault::operate(&op, &token, ids, &last.1, &last.2, &s.cancel, &s.progress)?;
        if op == "hold" {
            let done: HashSet<_> = result.completed.iter().copied().collect();
            last.1.retain(|e| !done.contains(&e.id));
        }
        if op == "restore" {
            last.0 += 1;
            last.1.clear();
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}
fn initial_size(width: f64, height: f64) -> (f64, f64) {
    (
        (width * 0.92).clamp(720., 996.),
        (height * 0.94).clamp(460., 648.),
    )
}
#[cfg(not(test))]
fn fit_to_work_area(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    let Some(screen) = window.current_monitor()? else {
        return Ok(());
    };
    let scale = screen.scale_factor();
    let work = screen.work_area();
    let frame = window.outer_size()?;
    let inner = window.inner_size()?;
    let width = work
        .size
        .width
        .saturating_sub(frame.width.saturating_sub(inner.width));
    let height = work
        .size
        .height
        .saturating_sub(frame.height.saturating_sub(inner.height));
    let (w, h) = initial_size(width as f64 / scale, height as f64 / scale);
    let (w, h) = std::fs::read(store::home().parent().unwrap().join("window.json"))
        .ok()
        .and_then(|v| serde_json::from_slice::<(f64, f64)>(&v).ok())
        .map(|(x, y)| {
            (
                x.min(width as f64 / scale).max(720.),
                y.min(height as f64 / scale).max(460.),
            )
        })
        .unwrap_or((w, h));
    window.set_size(tauri::LogicalSize::new(w, h))?;
    let size = window.outer_size()?;
    window.set_position(tauri::PhysicalPosition::new(
        work.position.x + (work.size.width.saturating_sub(size.width) / 2) as i32,
        work.position.y + (work.size.height.saturating_sub(size.height) / 2) as i32,
    ))
}
#[cfg(not(test))]
fn show(app: &tauri::AppHandle, page: Option<u8>) -> tauri::Result<()> {
    use tauri::Emitter;
    if let Some(w) = app.get_webview_window("main") {
        if let Some(p) = page {
            let _ = w.emit("navigate", p);
        }
        w.unminimize()?;
        w.show()?;
        w.set_focus()?;
    } else {
        *app.state::<State>().bg.page.lock().unwrap() = page;
        let w =
            tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?.build()?;
        let _ = fit_to_work_area(&w);
        w.show()?;
    }
    Ok(())
}
#[cfg(not(test))]
fn tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::{
        menu::MenuBuilder,
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
        Emitter,
    };
    let menu = MenuBuilder::new(app)
        .text("open", "打开清风")
        .text("space", "查看磁盘空间")
        .text("clean", "检查可清理文件")
        .separator()
        .text("15", "暂停 15 分钟")
        .text("60", "暂停 1 小时")
        .text("pause", "暂停到手动恢复")
        .text("resume", "继续更新")
        .separator()
        .text("settings", "设置")
        .text("exit", "退出清风")
        .build()?;
    TrayIconBuilder::new()
        .tooltip("清风清理")
        .icon(app.default_window_icon().unwrap().clone())
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|t, e| {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = show(t.app_handle(), None);
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            let s = app.state::<State>();
            match id {
                "exit" => {
                    if s.guard.try_lock().is_err() {
                        let _ = show(app, None);
                        return;
                    }
                    s.monitor.stop.store(true, Ordering::SeqCst);
                    app.exit(0)
                }
                "pause" | "15" | "60" | "resume" => {
                    let _ = background::control(&s, id, true);
                    let _ = app.emit("space-update", "status");
                }
                _ => {
                    let _ = show(
                        app,
                        match id {
                            "space" => Some(5),
                            "clean" => Some(0),
                            "settings" => Some(3),
                            _ => None,
                        },
                    );
                }
            }
        })
        .build(app)?;
    Ok(())
}
#[cfg(not(test))]
fn main() {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    let lock: Vec<u16> = "Local\\Huayunong2.QingFeng.Studio.3\0"
        .encode_utf16()
        .collect();
    let quiet = std::env::args().any(|s| s == "--background");
    let signal = unsafe {
        windows_sys::Win32::System::Threading::CreateEventW(
            std::ptr::null(),
            0,
            0,
            windows_sys::core::w!("Local\\QingFeng.Open.5"),
        )
    } as usize;
    let _guard = unsafe {
        let m = CreateMutexW(std::ptr::null(), 0, lock.as_ptr());
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            if !quiet {
                windows_sys::Win32::System::Threading::SetEvent(signal as _);
            }
            return;
        }
        m
    };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::PathBuf::from))
    {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("UserData/WebView"));
    }
    tauri::Builder::default()
        .manage(State::default())
        .setup(move |app| {
            let handle = app.handle().clone();
            tray(&handle)?;
            background::start(handle.clone());
            if !quiet {
                show(&handle, None)?;
            }
            if signal != 0 {
                std::thread::spawn(move || {
                    while unsafe {
                        windows_sys::Win32::System::Threading::WaitForSingleObject(
                            signal as _,
                            u32::MAX,
                        )
                    } == 0
                    {
                        let clone = handle.clone();
                        let _ = handle.run_on_main_thread(move || {
                            let _ = show(&clone, None);
                        });
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bridge::atlas,
            disks,
            analyze,
            reveal,
            scan_files,
            progress,
            cancel,
            operate,
            inventory,
            browse,
            author
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !window.is_maximized().unwrap_or(true) && !window.is_minimized().unwrap_or(true)
                {
                    if let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) {
                        let path = store::home().parent().unwrap().join("window.json");
                        let _ = std::fs::write(
                            path,
                            format!(
                                "[{},{}]",
                                size.width as f64 / scale,
                                size.height as f64 / scale
                            ),
                        );
                    }
                }
                let state = window.state::<State>();
                if state.guard.try_lock().is_err() {
                    api.prevent_close();
                } else {
                    *state.folder.lock().unwrap() = None;
                    state.snapshot.lock().unwrap().1 = Vec::new();
                    state.session.lookup.clear();
                    state.session.files.lock().unwrap().clear();
                    state.session.folders.lock().unwrap().clear();
                    state.session.result.lock().unwrap().clear();
                    state.session.groups.lock().unwrap().clear();
                    *state.session.plans.lock().unwrap() = None;
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("清风启动失败")
        .run(|_, event| {
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit()
            }
        })
}
#[cfg(test)]
mod integration {
    use super::*;
    #[test]
    fn laptop_fit() {
        assert_eq!(initial_size(1920., 1000.), (996., 648.));
        let (w, h) = initial_size(1064., 540.);
        assert!(w <= 980. && h <= 510.);
        assert_eq!(initial_size(740., 470.), (720., 460.));
    }
    #[test]
    fn read_only_preview() {
        let disks = native::drives();
        assert!(!disks.is_empty());
        let selected = disks.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
        let started = std::time::Instant::now();
        let out = scan::collect(
            Options {
                disks: selected.clone(),
                deep: std::env::var_os("QF_QUICK").is_none(),
                ..Default::default()
            },
            &AtomicBool::new(false),
            &Mutex::new(Progress::default()),
        )
        .unwrap();
        let mut totals = std::collections::BTreeMap::new();
        for e in &out.items {
            assert!(selected
                .iter()
                .any(|d| scan::on(std::path::Path::new(&e.path), d)));
            *totals
                .entry((&e.path[..2], e.label.clone()))
                .or_insert(0u64) += e.size;
        }
        println!(
            "{:?} {} files {:?} skipped {:?}",
            started.elapsed(),
            out.items.len(),
            totals,
            out.skipped
        );
        if let Some(p) = std::env::var_os("QF_TEST_REPORT") {
            std::fs::write(p, serde_json::to_vec(&(disks, out)).unwrap()).unwrap();
        }
    }
}

#[cfg(test)]
mod journal_tests {
    use crate::{journal::*, volume};
    use std::io::Write;
    #[test]
    #[ignore]
    fn service_roundtrip() {
        assert!(installed());
        for d in crate::native::drives() {
            let (id, pos, _) = changes(&d.id, 0, 0).expect("journal cursor");
            assert_ne!(id, 0);
            let temp = std::env::temp_dir();
            let test = crate::scan::on(&temp, &d.id);
            let path = temp.join(format!(
                "qf-journal-{}-{}.txt",
                std::process::id(),
                crate::now()
            ));
            if test {
                let mut f = std::fs::File::create_new(&path).unwrap();
                f.write_all(b"test").unwrap();
                f.sync_all().unwrap();
            }
            let (other, next, delta) = changes(&d.id, id, pos).expect("journal changes");
            assert_eq!(id, other);
            assert!(next >= pos);
            let delta = delta.unwrap();
            println!("{} changes {}", d.id, delta.len());
            if test {
                std::fs::remove_file(&path).unwrap();
                let fid = volume::directory(&temp).unwrap().0;
                assert!(delta.contains(&fid));
                assert!(changes(&d.id, id, next).unwrap().2.unwrap().contains(&fid));
            }
        }
    }
}
