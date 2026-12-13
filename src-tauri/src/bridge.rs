use crate::{
    apps, manage, native,
    query::{self, Args},
    store::{self, Result},
    Progress, State,
};
use serde_json::{json, Value};
use std::{path::Path, sync::atomic::Ordering};
use tauri::Manager;

pub(crate) fn run(op: &str, a: Args, state: &State) -> Result<Value> {
    let s = &state.session;
    let m = &state.monitor;
    let available = || {
        native::drives()
            .into_iter()
            .map(|d| d.id)
            .collect::<Vec<_>>()
    };
    match op {
        "route" => return Ok(json!(state.bg.page.lock().unwrap().take())),
        "background" => {
            crate::background::control(state, &a.mode, a.confirm)?;
            return Ok(Value::Null);
        }
        "status" => {
            let mut disks = Vec::new();
            let mut errors = Vec::new();
            for d in available() {
                if store::exists(&d) {
                    match store::summary(&d) {
                        Ok(v) if !v.is_null() => disks.push(v),
                        Err(e) => {
                            errors.push(format!("{d} 空间数据无法打开，请在设置中重新统计。{e}"))
                        }
                        _ => {}
                    }
                }
            }
            let (service, service_running) = crate::journal::status();
            let p = state.bg.policy.lock().unwrap().clone();
            return Ok(
                json!({"running":state.bg.running.load(Ordering::SeqCst),"waiting":state.bg.waiting.load(Ordering::SeqCst),"enabled":!p.off,"auto":crate::background::auto(None).unwrap_or(false),"service":service,"serviceRunning":service_running,"paused":p.until>crate::now(),"disks":disks,"errors":errors,"battery":crate::volume::battery()}),
            );
        }
        "progress" => {
            return Ok(
                json!({"busy":m.busy.lock().unwrap().clone(),"text":m.progress.lock().unwrap().text,"paused":m.pause.load(Ordering::SeqCst)}),
            )
        }
        "pause" => {
            m.pause.store(a.confirm, Ordering::SeqCst);
            return Ok(Value::Null);
        }
        "stop" => {
            m.stop.store(true, Ordering::SeqCst);
            crate::background::control(state, "pause", true)?;
            return Ok(Value::Null);
        }
        "browse" => {
            let p = native::pick_dir().unwrap_or_default();
            if !p.is_empty() {
                s.folders.lock().unwrap().insert(p.clone());
            }
            return Ok(json!(p));
        }
        "config" => {
            *state.folder.lock().unwrap() = None;
            crate::background::config(state, &a)?;
            *s.protect.lock().unwrap() = a.protect;
            *s.chat.lock().unwrap() = a.chat;
            *s.plans.lock().unwrap() = None;
            s.lookup.clear();
            s.files.lock().unwrap().clear();
            s.result.lock().unwrap().clear();
            s.groups.lock().unwrap().clear();
            return Ok(Value::Null);
        }
        "index" => {
            if !matches!(a.mode.as_str(), "build" | "resume" | "tick") {
                return Err("更新类型不可用".into());
            }
            if a.disks.is_empty() || a.disks.iter().any(|d| !available().contains(d)) {
                return Err("请重新选择本地磁盘".into());
            }
            {
                let mut busy = m.busy.lock().unwrap();
                if !busy.is_empty() {
                    return Err("正在更新空间信息".into());
                }
                *busy = a.mode.clone();
            }
            if a.mode == "tick" && state.bg.policy.lock().unwrap().until > crate::now() {
                m.busy.lock().unwrap().clear();
                return Ok(json!([]));
            }
            m.stop.store(false, Ordering::SeqCst);
            m.pause.store(false, Ordering::SeqCst);
            let result = (|| -> Result<Value> {
                let mut reports = Vec::new();
                for (i, d) in a.disks.iter().enumerate() {
                    if m.stop.load(Ordering::SeqCst) {
                        return Err("空间统计已停止".into());
                    }
                    if a.mode != "build" && !store::exists(d) {
                        continue;
                    }
                    if a.mode == "tick" && (!m.pending(d) || m.stop.load(Ordering::SeqCst)) {
                        continue;
                    }
                    if i == 0
                        && (m.roots.lock().unwrap().is_empty()
                            || (a.mode != "tick" && !m.automatic.load(Ordering::SeqCst)))
                    {
                        *m.progress.lock().unwrap() = Progress {
                            text: "正在识别软件目录".into(),
                            percent: 0,
                        };
                        let mut roots = apps::discover();
                        for p in &a.manual {
                            let path = Path::new(p);
                            if path.is_dir() && path.parent().is_some() {
                                roots.insert(
                                    apps::key(path),
                                    (
                                        path.file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .to_string(),
                                        "手动指定".into(),
                                    ),
                                );
                            }
                        }
                        *m.roots.lock().unwrap() = roots;
                    }
                    let r = store::sync(
                        &store::home(),
                        store::Request {
                            disk: d,
                            protect: &a.protect,
                            chat: &a.chat,
                            mode: &a.mode,
                        },
                        m,
                        &m.progress,
                    );
                    if r.is_err() {
                        m.stop.store(true, Ordering::SeqCst);
                        m.invalidate(d)
                    }
                    let value = r?;
                    if !value.is_null() {
                        reports.push(value)
                    }
                }
                Ok(json!(reports))
            })();
            m.busy.lock().unwrap().clear();
            if state.bg.policy.lock().unwrap().off {
                m.disconnect();
            }
            m.pause.store(false, Ordering::SeqCst);
            return result;
        }
        "forget" => {
            if !m.busy.lock().unwrap().is_empty() {
                return Err("请先停止空间统计".into());
            }
            let _guard = m.writer.try_lock().map_err(|_| "请先停止空间统计")?;
            if !a.confirm {
                return Err("请先确认".into());
            }
            crate::background::control(state, "enabled", false)?;
            m.forget()?;
            s.lookup.clear();
            s.files.lock().unwrap().clear();
            s.groups.lock().unwrap().clear();
            s.result.lock().unwrap().clear();
            s.folders.lock().unwrap().clear();
            *s.plans.lock().unwrap() = None;
            return Ok(Value::Null);
        }
        "tree" => return query::tree(&a, s),
        "apps" | "categories" => {
            return query::breakdown(
                &Args {
                    mode: op.into(),
                    ..a
                },
                s,
            )
        }
        "history" => return query::history(&a),
        "files" => {
            let disks = available();
            if a.disks.len() > disks.len()
                || a.disks
                    .iter()
                    .enumerate()
                    .any(|(i, id)| !disks.contains(id) || a.disks[..i].contains(id))
            {
                return Err("磁盘已变化，请重新选择".into());
            }
            return query::page(&a, s);
        }
        "refreshLookup" => {
            s.lookup.clear();
            return Ok(Value::Null);
        }
        "records" => return manage::records(),
        "reveal" => {
            query::reveal(s, &a.path)?;
            return Ok(Value::Null);
        }
        "groups" => {
            let rows = s.result.lock().unwrap();
            return Ok(
                json!({"count":rows.len(),"groups":rows.iter().skip(a.page*12).take(12).collect::<Vec<_>>()}),
            );
        }
        _ => {}
    }
    let _guard = state.guard.try_lock().map_err(|_| "请等待当前操作完成")?;
    let _yield_index = crate::background::Foreground::new(state);
    state.cancel.store(false, Ordering::SeqCst);
    *state.progress.lock().unwrap() = Progress::default();
    match op {
        "restoreElsewhere" => crate::folders::elsewhere(&a, state),
        "folderPreview" | "folderHold" => crate::folders::handle(op, &a, state),
        "preview" => manage::preview(&a, s),
        "execute" => {
            let result = manage::execute(&a, s, &state.cancel, &state.progress);
            s.lookup.clear();
            result
        }
        "duplicates" => manage::duplicates(&a, s, &state.cancel, &state.progress),
        _ => Err("未知操作".into()),
    }
}
#[tauri::command]
pub async fn atlas(
    op: String,
    args: Args,
    app: tauri::AppHandle,
) -> std::result::Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<State>();
        if op == "index" && args.mode != "tick" {
            if !state.bg.policy.lock().unwrap().off {
                crate::background::control(&state, "resume", true).map_err(|e| e.to_string())?;
            }
            if state.bg.running.load(Ordering::SeqCst) {
                state.monitor.boost.store(true, Ordering::SeqCst);
                return Err("正在加快当前更新，完成后会自动显示结果".into());
            }
        }
        let result = run(&op, args, &state).map_err(|e| e.to_string());
        if matches!(op.as_str(), "stop" | "background") {
            use tauri::Emitter;
            let _ = app.emit("space-update", "status");
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}
