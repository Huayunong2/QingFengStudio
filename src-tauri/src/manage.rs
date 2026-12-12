//! All mutations take a one-use, previously reviewed snapshot. No arbitrary
//! filesystem paths from a renderer are accepted for moves or deletion.
use crate::{
    native, now,
    query::{self, Args, Candidate, Session},
    scan,
    store::{home, Result},
    vault, Entry, Progress,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
fn tick() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .to_string()
}
fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err("操作已停止".into())
    } else {
        Ok(())
    }
}
fn locked(p: &Path) -> Result<File> {
    if !native::clean_path(p) {
        return Err("文件位置已变化".into());
    }
    Ok(OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(p)?)
}
fn digest(file: &mut File, sample: bool, stop: &AtomicBool) -> Result<blake3::Hash> {
    let size = file.metadata()?.len();
    let mut h = blake3::Hasher::new();
    if sample && size > 192 * 1024 {
        let mut b = vec![0; 65536];
        for pos in [0, size / 2 - 32768, size - 65536] {
            check(stop)?;
            file.seek(SeekFrom::Start(pos))?;
            file.read_exact(&mut b)?;
            h.update(&b);
        }
    } else {
        file.rewind()?;
        let mut b = vec![0; 262144];
        loop {
            check(stop)?;
            let n = file.read(&mut b)?;
            if n == 0 {
                break;
            }
            h.update(&b[..n]);
        }
    }
    Ok(h.finalize())
}
fn equal(a: &mut File, b: &mut File, stop: &AtomicBool) -> Result<bool> {
    a.rewind()?;
    b.rewind()?;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = (vec![0; 262144], vec![0; 262144]);
    loop {
        check(stop)?;
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}
fn snapshot(f: &Candidate, id: u32) -> Result<Entry> {
    let p = Path::new(&f.path);
    if !f.reason.is_empty() || !native::clean_path(p) {
        return Err("文件受保护".into());
    }
    let (identity, serial) = native::fingerprint(p).ok_or("文件被占用、只读或含有链接")?;
    let meta = fs::symlink_metadata(p)?;
    let mt = (meta.last_write_time() / 10_000_000).saturating_sub(11644473600);
    if identity != f.fid
        || serial != f.serial
        || meta.len() != f.size
        || mt != f.mtime
        || meta.file_attributes() & native::SKIP != 0
    {
        return Err("文件已变化，请刷新".into());
    }
    let (label, proc) = match f.chat.as_str() {
        "" => ("个人文件", ""),
        "微信" => ("微信附件", "wechat.exe|weixin.exe|wechatappex.exe"),
        "QQ" => ("QQ 附件", "qq.exe|qqnt.exe|tim.exe"),
        _ => (
            "聊天附件",
            "qq.exe|qqnt.exe|tim.exe|wechat.exe|weixin.exe|wechatappex.exe",
        ),
    };
    Ok(Entry {
        id,
        path: f.path.clone(),
        kind: f.kind.clone(),
        label: label.into(),
        size: f.size,
        mtime: mt,
        proc: proc.into(),
        identity,
        serial,
        created: meta.creation_time(),
        modified: meta.last_write_time(),
        ..Default::default()
    })
}
pub fn duplicates(
    a: &Args,
    s: &Session,
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Value> {
    let mut by_size = HashMap::<u64, Vec<Candidate>>::new();
    for f in query::candidates(a, s, true)? {
        by_size.entry(f.size).or_default().push(f)
    }
    let mut groups: Vec<Vec<Candidate>> = by_size.into_values().filter(|g| g.len() > 1).collect();
    let mut skipped = 0;
    for sample in [true, false] {
        let mut next = Vec::new();
        let total: usize = groups.iter().map(Vec::len).sum();
        let mut done = 0;
        for group in groups {
            let mut buckets: HashMap<blake3::Hash, Vec<Candidate>> = HashMap::new();
            for f in group {
                check(stop)?;
                done += 1;
                *progress.lock().unwrap() = Progress {
                    percent: if sample { 0 } else { 50 } + done * 50 / total.max(1),
                    text: format!(
                        "{}　{done} / {total}",
                        if sample {
                            "快速对比"
                        } else {
                            "核对完整内容"
                        }
                    ),
                };
                let hash = || -> Result<_> {
                    snapshot(&f, 0)?;
                    digest(&mut locked(Path::new(&f.path))?, sample, stop)
                };
                match hash() {
                    Ok(h) => buckets.entry(h).or_default().push(f),
                    Err(_) => skipped += 1,
                }
            }
            next.extend(buckets.into_values().filter(|g| g.len() > 1))
        }
        groups = next;
    }
    check(stop)?;
    groups.sort_by_key(|g| std::cmp::Reverse(g[0].size * (g.len() - 1) as u64));
    let count = groups.len();
    let bytes: u64 = groups
        .iter()
        .map(|g| g[0].size * (g.len() - 1) as u64)
        .sum();
    let mut files = s.files.lock().unwrap();
    for f in groups.iter().flatten() {
        files.insert(f.uid.clone(), f.clone());
    }
    *s.groups.lock().unwrap() = groups
        .iter()
        .map(|g| g.iter().map(|f| f.uid.clone()).collect())
        .collect();
    *s.result.lock().unwrap() = groups;
    Ok(json!({"count":count,"bytes":bytes,"skipped":skipped}))
}
pub struct Plan {
    token: String,
    entries: Vec<Entry>,
    keep: HashMap<String, Candidate>,
    target: Option<PathBuf>,
    low: HashSet<u32>,
    chat: bool,
    expires: u64,
}
fn low_space(free: u64, total: u64) -> bool {
    free < 5 * 1024 * 1024 * 1024 || free < total.div_ceil(10)
}
pub fn preview(a: &Args, s: &Session) -> Result<Value> {
    let files = s.files.lock().unwrap();
    let selected: HashSet<_> = a.ids.iter().collect();
    if selected.is_empty() || selected.len() != a.ids.len() {
        return Err("请重新选择文件".into());
    }
    let protect = s.protect.lock().unwrap().clone();
    let mut keep = HashMap::new();
    if a.mode == "duplicates" {
        for group in s.groups.lock().unwrap().iter() {
            if !group.iter().any(|id| selected.contains(id)) {
                continue;
            }
            let copy = group
                .iter()
                .find(|id| !selected.contains(id))
                .ok_or("每组至少保留一份")?;
            for uid in group.iter().filter(|id| selected.contains(id)) {
                keep.insert(
                    files.get(uid).ok_or("请重新比对")?.path.clone(),
                    files.get(copy).ok_or("请重新比对")?.clone(),
                );
            }
        }
        if keep.len() != selected.len() {
            return Err("重复文件结果已过期".into());
        }
    }
    let disks = native::drives();
    let running = native::processes()?;
    let target = if a.target.is_empty() {
        None
    } else {
        let dest = PathBuf::from(&a.target);
        if !s.folders.lock().unwrap().contains(&a.target)
            || !dest.is_dir()
            || !native::clean_path(&dest)
            || scan::protected(&dest, &protect)
            || !query::personal(&dest.join("example.mp4"), "", "").is_empty()
        {
            return Err("请选择未受保护的个人文件夹".into());
        }
        Some(dest)
    };
    let mut low = HashSet::new();
    let mut entries = Vec::new();
    let mut chat = false;
    let mut total = 0;
    let mut direct = 0;
    for (idx, id) in a.ids.iter().enumerate() {
        let f = files.get(id).ok_or("选择已过期，请重新查询")?;
        if scan::protected(Path::new(&f.path), &protect) {
            return Err("所选文件包含受保护目录".into());
        }
        if !f.chat.is_empty() {
            chat = true;
            if a.mode != "chat" || target.is_some() {
                return Err("请在聊天附件页单独暂存".into());
            }
        }
        let e = snapshot(f, idx as u32)?;
        if crate::busy(&e.proc, &running) {
            return Err("请先退出微信或 QQ，包括托盘里的程序".into());
        }
        let d = disks
            .iter()
            .find(|d| scan::on(Path::new(&e.path), &d.id))
            .ok_or("磁盘已离线")?;
        total += e.size;
        if let Some(folder) = target.as_ref() {
            if scan::on(folder, &d.id) {
                return Err("迁移请选择另一块磁盘".into());
            }
            if low_space(d.free, d.total) {
                low.insert(e.id);
                direct += e.size;
            }
        }
        entries.push(e);
    }
    if let Some(folder) = target.as_ref() {
        let d = disks
            .iter()
            .find(|d| scan::on(folder, &d.id))
            .ok_or("请选择本地磁盘")?;
        if d.free < total {
            return Err(format!("{} 空间不够，请换个位置或少选一些文件。", d.id).into());
        }
    }
    let token = tick();
    let summary = json!({"token":token,"bytes":total,"direct":direct,"chat":chat,"count":entries.len(),"target":a.target,"paths":entries.iter().take(10).map(|e|&e.path).collect::<Vec<_>>()});
    *s.plans.lock().unwrap() = Some(Plan {
        token,
        entries,
        keep,
        target,
        low,
        chat,
        expires: now() + 300,
    });
    Ok(summary)
}
fn journal() -> Result<Connection> {
    let base = home().parent().unwrap().to_owned();
    fs::create_dir_all(&base)?;
    if !native::clean_path(&base) {
        return Err("记录目录不可用".into());
    }
    let db = Connection::open(base.join("Transfers.sqlite"))?;
    db.execute_batch("PRAGMA synchronous=FULL;CREATE TABLE IF NOT EXISTS transfers(id TEXT PRIMARY KEY,source TEXT,dest TEXT,phase TEXT,stamp INTEGER,bytes INTEGER);")?;
    Ok(db)
}
pub fn records() -> Result<Value> {
    let db = journal()?;
    let mut q = db.prepare(
        "SELECT source,dest,phase,stamp,bytes FROM transfers ORDER BY id DESC LIMIT 100",
    )?;
    let rows=q.query_map([],|r|Ok(json!({"source":r.get::<_,String>(0)?,"dest":r.get::<_,String>(1)?,"phase":r.get::<_,String>(2)?,"stamp":r.get::<_,u64>(3)?,"bytes":r.get::<_,u64>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(rows))
}
fn destination(folder: &Path, p: &Path, rename: bool) -> Result<PathBuf> {
    let name = p.file_name().ok_or("无效文件名")?;
    let path = folder.join(name);
    if !path.try_exists()? {
        return Ok(path);
    }
    if rename {
        for i in 1..=9999 {
            let path = folder.join(format!(
                "{} ({i}).{}",
                p.file_stem().unwrap().to_string_lossy(),
                p.extension().unwrap_or_default().to_string_lossy()
            ));
            if !path.try_exists()? {
                return Ok(path);
            }
        }
    }
    Err("目标位置已有同名文件".into())
}
fn copy_verified(
    e: &Entry,
    folder: &Path,
    dest: &Path,
    key: &str,
    stop: &AtomicBool,
) -> Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*};
    if !native::clean_path(folder) {
        return Err("目标文件夹已变化".into());
    }
    let mut src = locked(Path::new(&e.path))?;
    let temp = folder.join(format!(".qingfeng-{key}.part"));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> Result<_> {
        let mut h = blake3::Hasher::new();
        let mut b = vec![0; 1024 * 1024];
        loop {
            check(stop)?;
            let n = src.read(&mut b)?;
            if n == 0 {
                break;
            }
            output.write_all(&b[..n])?;
            h.update(&b[..n]);
        }
        output.set_times(fs::FileTimes::new().set_modified(src.metadata()?.modified()?))?;
        output.sync_all()?;
        drop(output);
        let hash = h.finalize();
        if digest(&mut locked(&temp)?, false, stop)? != hash {
            return Err("复制校验失败".into());
        }
        check(stop)?;
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        if unsafe {
            MoveFileExW(
                wide(&temp).as_ptr(),
                wide(dest).as_ptr(),
                MOVEFILE_WRITE_THROUGH,
            )
        } == FALSE
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut saved = locked(dest)?;
        if digest(&mut saved, false, stop)? != hash {
            return Err("目标文件变化，保留原件".into());
        }
        Ok(saved)
    })();
    if result.is_err() && native::clean_path(&temp) {
        let _ = fs::remove_file(&temp);
    }
    result
}
fn transfer(
    e: &Entry,
    folder: &Path,
    direct: bool,
    rename: bool,
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<()> {
    let db = journal()?;
    let id = tick();
    let path = Path::new(&e.path);
    let dest = destination(folder, path, rename)?;
    db.execute(
        "INSERT INTO transfers VALUES(?,?,?,'复制未完成，请核对两处文件',?,?)",
        params![id, e.path, dest.to_string_lossy(), now(), e.size],
    )?;
    let _saved = copy_verified(e, folder, &dest, &id, stop)?;
    db.execute(
        "UPDATE transfers SET phase='副本已核对，请检查原件和恢复区' WHERE id=?",
        [&id],
    )?;
    check(stop)?;
    if direct {
        native::change(path, None, e)?
    } else {
        let r = vault::operate(
            "hold",
            "",
            HashSet::from([e.id]),
            std::slice::from_ref(e),
            &[],
            stop,
            progress,
        )?;
        if r.completed.is_empty() {
            return Err("已复制，原件仍在原处".into());
        }
    }
    db.execute(
        "UPDATE transfers SET phase=? WHERE id=?",
        params![
            if direct {
                "已迁移并释放空间"
            } else {
                "原件在恢复区"
            },
            id
        ],
    )?;
    Ok(())
}
pub fn execute(
    a: &Args,
    s: &Session,
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Value> {
    let plan = s.plans.lock().unwrap().take().ok_or("请重新确认文件")?;
    if plan.token != a.token
        || now() > plan.expires
        || plan.chat && !a.confirm
        || a.immediate && (!a.confirm || plan.low.is_empty())
    {
        return Err("需要重新确认".into());
    }
    let mut done = 0;
    let mut bytes = 0;
    let mut released = 0;
    let mut errors = Vec::new();
    let protect = s.protect.lock().unwrap().clone();
    for (i, e) in plan.entries.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        *progress.lock().unwrap() = Progress {
            percent: i * 100 / plan.entries.len(),
            text: format!("正在处理第 {} 个，共 {} 个", i + 1, plan.entries.len()),
        };
        let direct = a.immediate && plan.low.contains(&e.id);
        let attempt = || -> Result<()> {
            if scan::protected(Path::new(&e.path), &protect) {
                return Err("路径受保护".into());
            }
            let _keeper = if let Some(k) = plan.keep.get(&e.path) {
                snapshot(k, 0)?;
                let mut saved = locked(Path::new(&k.path))?;
                if !equal(&mut saved, &mut locked(Path::new(&e.path))?, stop)? {
                    return Err("内容已变化".into());
                }
                Some(saved)
            } else {
                None
            };
            if let Some(dest) = &plan.target {
                transfer(e, dest, direct, a.rename, stop, progress)?
            } else {
                let r = vault::operate(
                    "hold",
                    "",
                    HashSet::from([e.id]),
                    std::slice::from_ref(e),
                    &protect,
                    stop,
                    progress,
                )?;
                if r.completed.is_empty() {
                    return Err(r
                        .skipped
                        .keys()
                        .next()
                        .cloned()
                        .unwrap_or("无法暂存".into())
                        .into());
                }
            }
            Ok(())
        };
        match attempt() {
            Ok(()) => {
                done += 1;
                bytes += e.size;
                if direct {
                    released += e.size
                }
            }
            Err(err) => errors.push(format!("{}　{err}", e.path)),
        }
    }
    Ok(
        json!({"done":done,"bytes":bytes,"released":released,"errors":errors,"remaining":plan.entries.len()-done}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warning_and_scope() {
        assert!(low_space(8 << 30, 100 << 30));
        assert!(low_space(4 << 30, 16 << 30));
        assert!(!low_space(10 << 30, 100 << 30));
        assert!(!low_space(5 << 30, 20 << 30));
        assert_ne!(
            query::personal(Path::new(r"C:\Windows\test.mp4"), "", ""),
            ""
        );
        assert_ne!(
            query::personal(Path::new(r"D:\steamapps\common\test.mp4"), "", ""),
            ""
        );
        assert_ne!(query::personal(Path::new(r"D:\test.db"), "", "微信"), "");
        assert!(crate::apps::chat(
            r"C:\Users\Demo\xwechat_files\mock\msg\file\2026\sample.pdf",
            &[]
        )
        .is_some());
        assert!(
            crate::apps::chat(r"C:\Users\Demo\xwechat_files\mock\db_storage\chat.db", &[])
                .is_none()
        );
    }
    #[test]
    fn safe_copy_and_content_checks() {
        let name = format!("qingfeng-copy-{}", tick());
        let dir = std::env::temp_dir().join(&name);
        let target = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Temp")
            .join(name);
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&target).unwrap();
        let p = dir.join("same.txt");
        let dest = target.join("same.txt");
        fs::write(&p, vec![1; 300000]).unwrap();
        let e = Entry {
            path: p.display().to_string(),
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let mut saved = copy_verified(&e, &target, &dest, "a", &stop).unwrap();
        assert!(equal(&mut saved, &mut locked(&p).unwrap(), &stop).unwrap());
        drop(saved);
        assert!(destination(&target, &p, false).is_err());
        assert_ne!(destination(&target, &p, true).unwrap(), dest);
        let mut data = vec![1; 300000];
        data[70000] = 2;
        fs::write(&p, data).unwrap();
        assert_eq!(
            digest(&mut locked(&p).unwrap(), true, &stop).unwrap(),
            digest(&mut locked(&dest).unwrap(), true, &stop).unwrap()
        );
        assert_ne!(
            digest(&mut locked(&p).unwrap(), false, &stop).unwrap(),
            digest(&mut locked(&dest).unwrap(), false, &stop).unwrap()
        );
        assert!(!equal(&mut locked(&p).unwrap(), &mut locked(&dest).unwrap(), &stop).unwrap());
        assert!(copy_verified(&e, &target, &dest, "b", &stop).is_err());
        stop.store(true, Ordering::SeqCst);
        assert!(copy_verified(&e, &target, &target.join("other.txt"), "c", &stop).is_err());
        assert!(p.exists() && dest.exists());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
        fs::remove_file(p).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(target).unwrap();
    }

    // Opt-in acceptance test. Uses two newly created directories and restores
    // exactly the recovery batch associated with this test file.
    #[test]
    #[ignore]
    fn cross_volume_roundtrip() {
        let unique = format!("qingfeng-acceptance-{}", tick());
        let source = Path::new(&std::env::var_os("USERPROFILE").unwrap()).join(&unique);
        let target = PathBuf::from(
            std::env::var_os("QF_TEST_DRIVE")
                .expect("set QF_TEST_DRIVE to a writable second drive"),
        )
        .join(&unique);
        assert!(source.is_absolute() && target.is_absolute());
        assert_ne!(source.components().next(), target.components().next());
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        let path = source.join("report.txt");
        let content = vec![32u8; 321234];
        fs::write(&path, &content).unwrap();
        let same = target.join("report.txt");
        fs::write(&same, b"existing").unwrap();
        let session = Session::default();
        let args = Args {
            mode: "large".into(),
            ids: vec!["fixture".into()],
            target: target.to_str().unwrap().into(),
            ..Default::default()
        };
        session.folders.lock().unwrap().insert(args.target.clone());
        let (fid, serial) = native::fingerprint(&path).unwrap();
        let candidate = Candidate {
            uid: args.ids[0].clone(),
            path: path.to_str().unwrap().into(),
            reason: query::personal(&path, "", ""),
            app: String::new(),
            chat: String::new(),
            kind: "文档".into(),
            fid,
            serial,
            mtime: fs::metadata(&path).unwrap().last_write_time() / 10000000 - 11644473600,
            size: content.len() as u64,
        };
        session
            .files
            .lock()
            .unwrap()
            .insert(candidate.uid.clone(), candidate.clone());
        let stop = AtomicBool::new(false);
        let progress = Mutex::default();
        let run = |immediate: bool, confirm: bool, rename: bool| {
            let v = preview(&args, &session).unwrap();
            if immediate {
                session
                    .plans
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .low
                    .insert(0);
            }
            let req = Args {
                token: v["token"].as_str().unwrap().to_string(),
                immediate,
                confirm,
                rename,
                ..Default::default()
            };
            let output = execute(&req, &session, &stop, &progress);
            assert!(execute(&req, &session, &stop, &progress).is_err());
            output
        };
        assert!(run(true, false, true).is_err());
        assert!(path.exists());
        assert_eq!(run(false, false, false).unwrap()["done"], 0);
        assert!(path.exists());
        let copy = target.join("report (1).txt");
        let v = run(false, false, true).unwrap();
        assert_eq!(v["done"], 1, "{v}");
        assert_eq!(v["released"], 0);
        assert_eq!(fs::read(&copy).unwrap(), content);
        assert!(!path.exists());
        let batch = vault::list()
            .into_iter()
            .find(|b| b.items.len() == 1 && b.items[0].path == candidate.path)
            .unwrap();
        let r = vault::operate(
            "restore",
            &batch.token,
            HashSet::from([0]),
            &[],
            &[],
            &stop,
            &progress,
        )
        .unwrap();
        assert_eq!(r.completed.len(), 1);
        assert_eq!(fs::read(&path).unwrap(), content);
        let v = run(true, true, true).unwrap();
        assert_eq!(v["done"], 1, "{v}");
        assert_eq!(v["released"], content.len() as u64);
        assert!(!path.exists());
        let second = target.join("report (2).txt");
        assert_eq!(fs::read(&second).unwrap(), content);
        assert_eq!(fs::read(&same).unwrap(), b"existing");
        for file in [same, copy, second] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(source).unwrap();
        fs::remove_dir(target).unwrap();
    }
}
