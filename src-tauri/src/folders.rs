//! Folder operations never expand a user-supplied wildcard or recursively remove a tree.
use crate::{
    native, now,
    query::{self, Args},
    scan,
    store::{self, Result},
    vault, Entry, State,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Node {
    relative: String,
    directory: bool,
    id: u64,
    serial: u32,
    created: u64,
    modified: u64,
    size: u64,
}
impl Node {
    fn entry(&self) -> Entry {
        Entry {
            identity: self.id,
            serial: self.serial,
            created: self.created,
            modified: self.modified,
            size: self.size,
            ..Default::default()
        }
    }
}
pub struct Plan {
    token: String,
    path: String,
    expires: u64,
    nodes: Vec<Node>,
}
fn inspect(root: &Path, protect: &[String], check: bool) -> Result<Vec<Node>> {
    let mut nodes = vec![];
    let mut todo = vec![root.to_owned()];
    while let Some(path) = todo.pop() {
        if !native::clean_path(&path) || scan::protected(&path, protect) {
            return Err("含受保护、无法访问或链接的项目".into());
        }
        let m = fs::symlink_metadata(&path)?;
        let directory = m.is_dir();
        if m.file_attributes() & native::SKIP != 0 {
            return Err("含系统、只读或云端文件，请先检查".into());
        }
        if check {
            if !directory {
                use std::os::windows::fs::OpenOptionsExt;
                let _lock = fs::OpenOptions::new()
                    .access_mode(0x10000 | 0x80)
                    .share_mode(0)
                    .custom_flags(0x00200000)
                    .open(&path)
                    .map_err(|_| "文件正在使用或无权移动")?;
            }
            let test = if directory {
                path.join("check.jpg")
            } else {
                path.clone()
            };
            let why = query::personal(&test, "", "");
            if !why.is_empty() {
                return Err(format!("{why}，请先查看文件夹内容").into());
            }
        }
        let (id, serial) = if directory {
            for entry in fs::read_dir(&path)? {
                todo.push(entry?.path())
            }
            native::directory_identity(&path)
        } else {
            native::fingerprint(&path)
        }
        .ok_or("存在硬链接或无法验证的文件")?;
        let relative = path
            .strip_prefix(root)?
            .to_str()
            .ok_or("文件名无法识别")?
            .to_owned();
        nodes.push(Node {
            relative,
            directory,
            id,
            serial,
            created: m.creation_time(),
            modified: if directory { 0 } else { m.last_write_time() },
            size: if directory { 0 } else { m.file_size() },
        });
    }
    nodes.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(nodes)
}
fn stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .to_string()
}
fn stage(path: &Path, base: &Path, nodes: &[Node]) -> Result<()> {
    fs::create_dir_all(base)?;
    if !native::clean_path(base) {
        return Err("恢复区不可用".into());
    }
    let dir = base.join(stamp());
    let mut e = nodes[0].entry();
    e.kind = "文件夹".into();
    e.path = path.to_str().ok_or("路径不可用")?.to_string();
    e.label = format!(
        "文件夹　{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    e.size = nodes.iter().map(|n| n.size).sum();
    e.mtime = now();
    e.id = 1;
    vault::save(&dir, &[e.clone()])?;
    let mut manifest = fs::File::create_new(dir.join("tree-v1.json"))?;
    manifest.write_all(&serde_json::to_vec(nodes)?)?;
    manifest.sync_all()?;
    let dest = dir.join("item-1.qf");
    native::change_object(path, Some(&dest), &e, true)?;
    if inspect(&dest, &[], false).ok().as_deref() != Some(nodes) {
        native::change_object(&dest, Some(path), &e, true)?;
        return Err("内容发生变化，已经撤回".into());
    }
    Ok(())
}
pub fn handle(op: &str, a: &Args, state: &State) -> Result<Value> {
    let path = Path::new(&a.path);
    if !state.session.folders.lock().unwrap().contains(&a.path)
        || !store::exists(&a.disk)
        || !scan::on(path, &a.disk)
        || path.parent().is_none()
    {
        return Err("请重新选择文件夹".into());
    }
    let db = store::connection(&a.disk)?;
    let fid: i64 = db
        .query_row(
            "SELECT ref FROM dirs WHERE id=? AND path=? AND parent IS NOT NULL AND app=''",
            rusqlite::params![a.folder, a.path],
            |r| r.get(0),
        )
        .map_err(|_| "软件目录或位置已变化，请使用资源管理器查看")?;
    let contains_app: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM dirs WHERE path>=?1 AND path<?2 AND app!='')",
        [format!("{}\\", a.path), format!("{}]", a.path)],
        |r| r.get(0),
    )?;
    if contains_app {
        return Err("此文件夹包含软件，请先进入查看".into());
    }
    if a.identity != fid.to_string() {
        return Err("文件夹已变化，请刷新后重试".into());
    }
    let mut protect = state.session.protect.lock().unwrap().clone();
    protect.extend(state.session.chat.lock().unwrap().clone());
    if state.monitor.roots.lock().unwrap().is_empty() {
        let roots = crate::apps::discover();
        *state.monitor.roots.lock().unwrap() = roots;
    }
    protect.extend(state.monitor.roots.lock().unwrap().keys().cloned());
    protect.push(vault::root(&a.disk).display().to_string());
    let reason = query::folder_reason(path, "");
    if !reason.is_empty() {
        return Err(reason.into());
    }
    if protect
        .iter()
        .any(|p| scan::protected(Path::new(p), std::slice::from_ref(&a.path)))
    {
        return Err("这里包含软件或受保护的目录".into());
    }
    if scan::protected(path, &protect) {
        return Err("此目录受保护".into());
    }
    // All protected ancestors and descendants were rejected above.
    let nodes = inspect(path, &[], true)?;
    if nodes.iter().any(|n| {
        !n.directory && crate::apps::chat(&path.join(&n.relative).to_string_lossy(), &[]).is_some()
    }) {
        return Err("请通过聊天附件页面处理".into());
    }
    if nodes[0].id != fid as u64 || !nodes[0].directory {
        return Err("目录已经变化".into());
    }
    if op == "folderPreview" {
        let token = stamp();
        let count = nodes.iter().filter(|n| !n.directory).count();
        let out = json!({"token":token,"path":a.path,"count":count,"dirs":nodes.len()-1-count,"bytes":nodes.iter().map(|n|n.size).sum::<u64>()});
        *state.folder.lock().unwrap() = Some(Plan {
            token,
            path: a.path.clone(),
            expires: now() + 300,
            nodes,
        });
        return Ok(out);
    }
    let old = state.folder.lock().unwrap().take().ok_or("请重新确认")?;
    if !a.confirm
        || old.token != a.token
        || old.expires < now()
        || old.path != a.path
        || old.nodes != nodes
    {
        return Err("内容已变化或确认已过期，请重新检查".into());
    }
    stage(path, &vault::root(&a.disk), &nodes)?;
    state.monitor.touch(&a.disk, path.parent().unwrap());
    Ok(Value::Null)
}
pub fn elsewhere(a: &Args, state: &State) -> Result<Value> {
    if !a.confirm {
        return Err("请确认还原位置".into());
    }
    let batch = vault::list()
        .into_iter()
        .find(|b| b.token == a.token && b.items.len() == 1 && b.items[0].kind == "文件夹")
        .ok_or("请刷新恢复区")?;
    let mut e = batch.items.into_iter().next().unwrap();
    let parent = Path::new(&a.target);
    if !state.session.folders.lock().unwrap().contains(&a.target)
        || !scan::on(parent, &batch.drive)
        || !native::clean_path(parent)
        || scan::protected(parent, &state.session.protect.lock().unwrap())
        || parent.starts_with(vault::root(&batch.drive))
    {
        return Err("请选择原磁盘上未受保护的其他位置".into());
    }
    let destination = parent.join(Path::new(&e.path).file_name().ok_or("目录名不可用")?);
    let reason = query::personal(&destination.join("check.jpg"), "", "");
    if !reason.is_empty() {
        return Err(reason.into());
    }
    e.path = destination.to_str().ok_or("目录名不可用")?.to_owned();
    let base = vault::root(&batch.drive).join(&batch.token[2..]);
    recover(&base, &base.join("item-1.qf"), &e, "restore")?;
    state.monitor.touch(&batch.drive, parent);
    Ok(json!(e.path))
}
pub fn recover(dir: &Path, src: &Path, file: &Entry, op: &str) -> std::result::Result<(), String> {
    let manifest = dir.join("tree-v1.json");
    if !native::clean_path(&manifest) {
        return Err("恢复清单不可用".into());
    }
    let expected: Vec<Node> =
        serde_json::from_slice(&fs::read(&manifest).map_err(|_| "无法读取清单")?)
            .map_err(|_| "清单异常")?;
    let actual = inspect(src, &[], false).map_err(|e| e.to_string())?;
    if (actual != expected
        && (op != "restore"
            || actual.iter().any(|n| {
                expected
                    .binary_search_by(|x| x.relative.cmp(&n.relative))
                    .ok()
                    .is_none_or(|i| expected[i] != *n)
            })))
        || file.identity != actual[0].id
        || file.serial != actual[0].serial
    {
        return Err("目录内容已改变，已停止".into());
    }
    if op == "restore" {
        native::change_object(src, Some(Path::new(&file.path)), file, true)?;
    } else if op == "purge" {
        for n in actual.iter().rev() {
            let p = if n.relative.is_empty() {
                src.to_owned()
            } else {
                src.join(&n.relative)
            };
            native::change_object(&p, None, &n.entry(), n.directory)?;
        }
    } else {
        return Err("不支持的操作".into());
    }
    let _ = fs::remove_file(manifest);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_folder() {
        let base = std::env::temp_dir().join(stamp());
        let src = base.join("个人照片");
        let dest = base.join("recovery");
        fs::create_dir_all(src.join("空文件夹")).unwrap();
        fs::write(src.join("图片.jpg"), b"abc").unwrap();
        assert!(inspect(&src, &[src.display().to_string()], false).is_err());
        let nodes = inspect(&src, &[], false).unwrap();
        for op in ["restore", "purge"] {
            stage(&src, &dest, &nodes).unwrap();
            let dir = fs::read_dir(&dest)
                .unwrap()
                .map(|i| i.unwrap().path())
                .find(|p| p.join("item-1.qf").is_dir())
                .unwrap();
            let data = dir.join("item-1.qf");
            let item: Vec<Entry> =
                serde_json::from_slice(&fs::read(dir.join("catalog.json")).unwrap()).unwrap();
            fs::write(data.join("new.txt"), b"x").unwrap();
            assert!(recover(&dir, &data, &item[0], "purge").is_err());
            fs::remove_file(data.join("new.txt")).unwrap();
            fs::create_dir(&src).unwrap();
            assert!(recover(&dir, &data, &item[0], "restore").is_err());
            fs::remove_dir(&src).unwrap();
            recover(&dir, &data, &item[0], op).unwrap();
            if op == "restore" {
                assert!(src.join("空文件夹").is_dir());
                assert_eq!(fs::read(src.join("图片.jpg")).unwrap(), b"abc")
            }
            fs::remove_file(dir.join("catalog.json")).unwrap();
            fs::remove_dir(dir).unwrap();
        }
        fs::remove_dir(dest).unwrap();
        fs::remove_dir(base).unwrap();
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    #[test]
    #[ignore]
    fn personal_directory() {
        let base = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap())
            .join(format!("qf-folder-{}", stamp()));
        let dir = base.join("旅行");
        fs::create_dir_all(dir.join("empty")).unwrap();
        let photo = dir.join("sample.jpg");
        fs::write(&photo, b"abc").unwrap();
        let disk = base.to_string_lossy()[..2].to_string();
        let state = State::default();
        let update = || {
            let r = store::sync(
                &store::home(),
                store::Request {
                    disk: &disk,
                    protect: &[],
                    chat: &[],
                    mode: "resume",
                },
                &state.monitor,
                &state.monitor.progress,
            )
            .unwrap();
            assert_eq!(r["audit"], false)
        };
        update();
        let db = store::connection(&disk).unwrap();
        let parent: i64 = db
            .query_row(
                "SELECT id FROM dirs WHERE path=?",
                [base.to_string_lossy()],
                |r| r.get(0),
            )
            .unwrap();
        let rows = query::tree(
            &Args {
                disk: disk.clone(),
                folder: parent,
                ..Default::default()
            },
            &state.session,
        )
        .unwrap();
        let item = &rows["items"][0];
        let mut a = Args {
            disk: disk.clone(),
            folder: item["id"].as_i64().unwrap(),
            identity: item["identity"].as_str().unwrap().into(),
            path: dir.display().to_string(),
            ..Default::default()
        };
        let plan = handle("folderPreview", &a, &state).unwrap();
        assert_eq!(plan["count"], 1);
        assert_eq!(plan["dirs"], 1);
        a.token = plan["token"].as_str().unwrap().to_owned();
        a.confirm = true;
        fs::write(&photo, b"changed").unwrap();
        assert!(handle("folderHold", &a, &state).is_err());
        assert!(photo.exists());
        let plan = handle("folderPreview", &a, &state).unwrap();
        a.token = plan["token"].as_str().unwrap().into();
        handle("folderHold", &a, &state).unwrap();
        assert!(!dir.exists());
        let batch = vault::list()
            .into_iter()
            .find(|b| b.items[0].path == a.path)
            .unwrap();
        let out = vault::operate(
            "restore",
            &batch.token,
            std::collections::HashSet::from([1]),
            &[],
            &[],
            &state.cancel,
            &state.progress,
        )
        .unwrap();
        assert_eq!(out.completed.len(), 1);
        assert_eq!(fs::read(&photo).unwrap(), b"changed");
        fs::remove_file(photo).unwrap();
        fs::remove_dir(dir.join("empty")).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(base).unwrap();
        update();
    }
}
