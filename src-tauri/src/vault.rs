use crate::{busy, native, scan, Entry, Progress};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Serialize, Default)]
pub struct Report {
    pub completed: Vec<u32>,
    pub bytes: u64,
    pub skipped: BTreeMap<String, usize>,
}
#[derive(Serialize)]
pub struct Batch {
    pub token: String,
    pub date: u64,
    pub drive: String,
    pub items: Vec<Entry>,
}
pub(super) fn root(d: &str) -> PathBuf {
    let home = std::env::var("LOCALAPPDATA").unwrap_or_default();
    if scan::on(Path::new(&home), d) {
        return PathBuf::from(home).join("QingFengDesktop/Recovery");
    }
    let app = std::env::current_exe().unwrap_or_default();
    if scan::on(&app, d) {
        return app.parent().unwrap().join("UserData/Recovery");
    }
    let user = home
        .as_bytes()
        .iter()
        .fold(0u64, |a, x| a.wrapping_mul(131).wrapping_add(*x as u64));
    PathBuf::from(format!(r"{d}\.QingFeng-Recovery\{user:x}"))
}
fn data(dir: &Path, id: u32) -> PathBuf {
    dir.join(format!("item-{id}.qf"))
}
fn load(dir: &Path) -> Result<Vec<Entry>, String> {
    let index = dir.join("catalog.json");
    if !native::clean_path(&index) {
        return Err("索引路径不可用".into());
    }
    let bytes = fs::read(index).map_err(|_| "索引读取失败")?;
    serde_json::from_slice(&bytes).map_err(|_| "索引格式异常".into())
}
pub fn list() -> Vec<Batch> {
    let mut out = vec![];
    for disk in native::drives() {
        let base = root(&disk.id);
        if !native::clean_path(&base) {
            continue;
        }
        for item in fs::read_dir(&base).into_iter().flatten().flatten() {
            let dir = item.path();
            let stamp = item.file_name().to_string_lossy().to_string();
            let Ok(n) = stamp.parse::<u128>() else {
                continue;
            };
            let Ok(mut entries) = load(&dir) else {
                continue;
            };
            entries.retain(|e| {
                data(&dir, e.id).is_file() || (e.kind == "文件夹" && data(&dir, e.id).is_dir())
            });
            if !entries.is_empty() {
                out.push(Batch {
                    token: format!("{}{stamp}", disk.id),
                    date: (n / 1_000_000_000) as u64,
                    drive: disk.id.clone(),
                    items: entries,
                })
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.date));
    out
}
pub(crate) fn save(dir: &Path, entries: &[Entry]) -> Result<(), String> {
    if !dir.parent().is_some_and(native::clean_path) {
        return Err("恢复目录异常".into());
    }
    fs::create_dir(dir).map_err(|_| "无法创建同盘恢复区")?;
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("catalog.json"))
        .map_err(|_| "无法创建索引")?;
    let raw = serde_json::to_vec(entries).map_err(|_| "索引生成失败")?;
    f.write_all(&raw)
        .and_then(|_| f.sync_all())
        .map_err(|_| "无法保存恢复记录，已停止移动".to_string())
}
fn tidy(dir: &Path) {
    if let Ok(content) = fs::read_dir(dir) {
        if content
            .into_iter()
            .all(|e| e.is_ok_and(|v| v.file_name() == "catalog.json"))
        {
            let _ = fs::remove_file(dir.join("catalog.json"));
            let _ = fs::remove_dir(dir);
        }
    }
}
fn run(
    dir: &Path,
    op: &str,
    entries: &[Entry],
    protected: &[String],
    stop: &AtomicBool,
    prog: &Mutex<Progress>,
    report: &mut Report,
) -> Result<(), String> {
    let mut apps = native::processes()?;
    for (i, file) in entries.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            *report.skipped.entry("已停止".into()).or_default() += entries.len() - i;
            break;
        }
        if i % 80 == 0 {
            *prog.lock().unwrap() = Progress {
                percent: 100 * i / entries.len(),
                text: file.label.clone(),
            };
            apps = native::processes()?
        }
        let path = Path::new(&file.path);
        let dest = data(dir, file.id);
        let res = if file.kind == "文件夹" && op != "hold" {
            crate::folders::recover(dir, &dest, file, op)
        } else if op != "purge" && busy(&file.proc, &apps) {
            Err("应用正在运行".into())
        } else if op == "hold" && scan::protected(path, protected) {
            Err("路径受保护".into())
        } else if op == "hold" {
            native::change(path, Some(&dest), file)
        } else if op == "restore" {
            native::change(&dest, Some(path), file)
        } else if op == "purge" {
            native::change(&dest, None, file)
        } else {
            return Err("不支持的操作".into());
        };
        match res {
            Ok(()) => {
                report.completed.push(file.id);
                report.bytes += file.size
            }
            Err(e) => *report.skipped.entry(e).or_default() += 1,
        }
    }
    tidy(dir);
    Ok(())
}
pub fn operate(
    op: &str,
    token: &str,
    ids: HashSet<u32>,
    snapshot: &[Entry],
    protect: &[String],
    stop: &AtomicBool,
    prog: &Mutex<Progress>,
) -> Result<Report, String> {
    if ids.is_empty() {
        return Err("请先选择文件".into());
    }
    let mut r = Report::default();
    if op == "hold" {
        let mut matched = 0;
        for disk in native::drives() {
            let entries: Vec<_> = snapshot
                .iter()
                .filter(|e| ids.contains(&e.id) && scan::on(Path::new(&e.path), &disk.id))
                .cloned()
                .collect();
            if entries.is_empty() {
                continue;
            }
            matched += entries.len();
            let base = root(&disk.id);
            let target = base.join(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
                    .to_string(),
            );
            if fs::create_dir_all(&base).is_err()
                || !native::clean_path(&base)
                || save(&target, &entries).is_err()
            {
                *r.skipped
                    .entry(format!("{} 恢复区不可写", disk.id))
                    .or_default() += entries.len();
                continue;
            }
            run(&target, op, &entries, protect, stop, prog, &mut r)?;
        }
        if matched < ids.len() {
            r.skipped
                .insert("已离线或已变化".into(), ids.len() - matched);
        }
    } else if op == "restore" || op == "purge" {
        let b = list()
            .into_iter()
            .find(|b| b.token == token)
            .ok_or("批次已变化，请刷新")?;
        let dir = root(&b.drive).join(&b.token[2..]);
        let entries: Vec<_> = b
            .items
            .into_iter()
            .filter(|f| ids.contains(&f.id) && scan::on(Path::new(&f.path), &b.drive))
            .collect();
        run(&dir, op, &entries, protect, stop, prog, &mut r)?;
    } else {
        return Err("未知操作".into());
    }
    Ok(r)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::MetadataExt;
    fn fixture(base: PathBuf) {
        let dir = base.join(format!(
            "QingFeng-fixture-{}-{}",
            std::process::id(),
            crate::now()
        ));
        fs::create_dir(&dir).unwrap();
        let f = dir.join("示例.tmp");
        fs::write(&f, "fixture").unwrap();
        let meta = fs::metadata(&f).unwrap();
        let (identity, serial) = native::fingerprint(&f).unwrap();
        let mut item = Entry {
            path: f.to_str().unwrap().into(),
            size: 7,
            identity,
            serial,
            modified: meta.last_write_time(),
            created: meta.creation_time(),
            ..Default::default()
        };
        let v = dir.join("records");
        let st = AtomicBool::new(false);
        let progress = Mutex::new(Progress::default());
        let action = |op: &str, item: &Entry| {
            let mut r = Report::default();
            run(&v, op, &[item.clone()], &[], &st, &progress, &mut r).unwrap();
            r.completed.len()
        };
        save(&v, &[item.clone()]).unwrap();
        assert_eq!(action("hold", &item), 1);
        assert!(!f.exists());
        assert_eq!(load(&v).unwrap().len(), 1);
        fs::write(&f, "new").unwrap();
        assert_eq!(action("restore", &item), 0);
        assert_eq!(fs::read(&f).unwrap(), b"new");
        fs::remove_file(&f).unwrap();
        assert_eq!(action("restore", &item), 1);
        assert_eq!(fs::read(&f).unwrap(), b"fixture");
        save(&v, &[item.clone()]).unwrap();
        assert_eq!(action("hold", &item), 1);
        assert_eq!(action("purge", &item), 1);
        fs::write(&f, "changed").unwrap();
        item.identity = 0;
        assert!(native::change(&f, Some(&dir.join("other")), &item).is_err());
        let alias = dir.join("alias.tmp");
        fs::hard_link(&f, &alias).unwrap();
        assert!(native::fingerprint(&alias).is_none());
        fs::remove_file(alias).unwrap();
        fs::remove_file(f).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn local_fixture() {
        fixture(std::env::temp_dir())
    }
    #[test]
    fn profile_fixture() {
        fixture(std::env::var_os("LOCALAPPDATA").unwrap().into())
    }
}
