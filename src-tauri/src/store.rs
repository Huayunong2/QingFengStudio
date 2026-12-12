use crate::{
    apps::{self, Roots},
    native, now, vault, volume, Progress,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub fn home() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("UserData/Atlas")
}
fn dbfile(root: &Path, d: &str) -> PathBuf {
    root.join(format!("{}-{}.sqlite", &d[..1], volume::serial(d)))
}
fn open(root: &Path, d: &str) -> Result<Connection> {
    if !native::drives().iter().any(|v| v.id == d) {
        return Err("磁盘未连接".into());
    }
    fs::create_dir_all(root)?;
    if !native::clean_path(root) {
        return Err("索引目录不可用".into());
    }
    let db = Connection::open(dbfile(root, d))?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA journal_mode=WAL;PRAGMA synchronous=NORMAL;PRAGMA cache_size=-16384;PRAGMA temp_store=MEMORY;PRAGMA foreign_keys=ON;")?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 2 {
        return Err("索引版本较新，请更新清风".into());
    }
    if version == 0 {
        db.execute_batch("BEGIN;
    CREATE TABLE dirs(id INTEGER PRIMARY KEY,path TEXT UNIQUE COLLATE NOCASE,parent INTEGER REFERENCES dirs ON DELETE CASCADE,ref INTEGER,app TEXT,source TEXT,depth INTEGER,signature BLOB,own INTEGER DEFAULT 0,bytes INTEGER DEFAULT 0,used INTEGER DEFAULT 0,n INTEGER DEFAULT 0);
    CREATE INDEX children ON dirs(parent);
    CREATE INDEX refs ON dirs(ref);
    CREATE INDEX levels ON dirs(depth);
    CREATE TABLE files(dir INTEGER REFERENCES dirs ON DELETE CASCADE,name TEXT,sz INTEGER,used INTEGER,mt INTEGER,fid INTEGER,kind TEXT,chat TEXT);
    CREATE INDEX in_dir ON files(dir);
    CREATE INDEX sizes ON files(sz);
    CREATE INDEX by_id ON files(fid) WHERE fid!=0;
    CREATE INDEX chats ON files(chat) WHERE chat!='';
    CREATE TABLE meta(t INTEGER,serial INTEGER,journal INTEGER,pos INTEGER,skipped INTEGER,policy TEXT);
    CREATE TABLE daily(day INTEGER,kind TEXT,label TEXT,bytes INTEGER,at INTEGER,PRIMARY KEY(day,kind,label));
    CREATE TABLE totals(kind TEXT PRIMARY KEY,sz INTEGER,used INTEGER,n INTEGER);
    PRAGMA user_version=2;COMMIT;")?
    }
    if version == 1 {
        db.execute_batch(
            "BEGIN;ALTER TABLE dirs ADD COLUMN signature BLOB;PRAGMA user_version=2;COMMIT;",
        )?;
    }
    Ok(db)
}
pub fn connection(d: &str) -> Result<Connection> {
    open(&home(), d)
}
pub fn exists(d: &str) -> bool {
    d.len() == 2 && d.as_bytes()[0].is_ascii_uppercase() && dbfile(&home(), d).is_file()
}
#[derive(Default)]
pub struct Monitor {
    handles: Mutex<HashMap<String, RecommendedWatcher>>,
    dirty: Arc<Mutex<HashMap<String, HashSet<PathBuf>>>>,
    pub roots: Mutex<Roots>,
    pub busy: Mutex<String>,
    pub complete: Mutex<HashSet<(String, u32)>>,
    pub boost: AtomicBool,
    pub automatic: AtomicBool,
    pub deadline: std::sync::atomic::AtomicU64,
    pub yielding: AtomicBool,
    saved: Mutex<HashMap<String, HashSet<PathBuf>>>,
    pub stop: AtomicBool,
    pub pause: AtomicBool,
    pub writer: Mutex<()>,
    pub progress: Mutex<Progress>,
}
pub fn can_resume(d: &str) -> bool {
    let Ok(db) = connection(d) else { return false };
    db.query_row("SELECT journal,pos FROM meta", [], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })
    .is_ok_and(|(j, pos)| {
        j != 0
            && crate::journal::changes(d, j, pos)
                .is_some_and(|(_, _, dirs)| dirs.is_some_and(|v| v.len() < 128))
    })
}
fn queue_path(d: &str) -> PathBuf {
    home().join(format!("{}-{}.pending", &d[..1], volume::serial(d)))
}
// Collapse bursts to a single reconciliation request. The journal can supply
// the exact directories. Without a valid cursor this waits for an idle audit.
const MAX_PENDING: usize = 4096;
fn note_change(set: &mut HashSet<PathBuf>, path: &Path) {
    if set.contains(Path::new("")) {
        return;
    }
    set.insert(path.to_owned());
    if set.len() > MAX_PENDING || path.as_os_str().is_empty() {
        set.clear();
        set.insert(PathBuf::new());
    }
}
impl Monitor {
    pub fn disconnect(&self) {
        self.handles.lock().unwrap().clear();
    }
    pub fn persist(&self, d: &str) {
        let mut saved = self.saved.lock().unwrap();
        let mut map = self.dirty.lock().unwrap();
        if !saved.contains_key(d) {
            if let Ok(data) = fs::read(queue_path(d)) {
                if let Ok(old) = serde_json::from_slice::<HashSet<PathBuf>>(&data) {
                    let set = map.entry(d.into()).or_default();
                    for p in old {
                        if p.as_os_str().is_empty() || crate::scan::on(&p, d) {
                            note_change(set, &p);
                        }
                    }
                }
            }
            saved.insert(d.to_owned(), HashSet::new());
        }
        let Some(set) = map.get(d) else { return };
        if set.is_empty() || saved.get(d) == Some(set) {
            return;
        }
        let copy = set.clone();
        drop(map);
        let target = queue_path(d);
        let tmp = target.with_extension("queue");
        if let Ok(data) = serde_json::to_vec(&copy) {
            if fs::write(&tmp, data).is_ok() && fs::rename(tmp, target).is_ok() {
                saved.insert(d.to_owned(), copy);
            }
        }
    }

    pub fn large(&self, d: &str) -> bool {
        self.dirty
            .lock()
            .unwrap()
            .get(d)
            .is_some_and(|v| v.len() > 128 || v.contains(Path::new("")))
    }
    pub fn touch(&self, d: &str, path: &Path) {
        let mut map = self.dirty.lock().unwrap();
        note_change(map.entry(d.into()).or_default(), path);
    }
    pub fn pending(&self, d: &str) -> bool {
        self.dirty
            .lock()
            .unwrap()
            .get(d)
            .is_some_and(|v| !v.is_empty())
    }
    pub fn invalidate(&self, d: &str) {
        self.touch(d, Path::new(""));
    }
    pub fn listen(&self, d: &str) -> Result<()> {
        let mut handles = self.handles.lock().unwrap();
        if handles.contains_key(d) {
            return Ok(());
        }
        let dirty = self.dirty.clone();
        let disk = d.to_string();
        let data = home().parent().unwrap().to_owned();
        let recovery = vault::root(&disk);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let mut map = dirty.lock().unwrap();
                let set = map.entry(disk.clone()).or_default();
                if set.contains(Path::new("")) {
                    return;
                }
                match event {
                    Ok(e) if !e.need_rescan() && !e.paths.is_empty() => {
                        for path in e.paths {
                            if !path.starts_with(&data) && !path.starts_with(&recovery) {
                                if let Some(parent) = path.parent() {
                                    note_change(set, parent);
                                }
                            }
                        }
                    }
                    _ => {
                        note_change(set, Path::new(""));
                    }
                }
            })?;
        watcher.watch(Path::new(&format!("{d}\\")), RecursiveMode::Recursive)?;
        handles.insert(d.into(), watcher);
        Ok(())
    }
    pub fn forget(&self) -> Result<()> {
        self.handles.lock().unwrap().clear();
        self.dirty.lock().unwrap().clear();
        self.saved.lock().unwrap().clear();
        self.complete.lock().unwrap().clear();
        if home().is_dir() && native::clean_path(&home()) {
            for item in fs::read_dir(home())?.flatten() {
                let name = item.file_name().to_string_lossy().to_string();
                let Some((key, ext)) = name.split_once('.') else {
                    continue;
                };
                if key.len() > 2
                    && key.as_bytes()[0].is_ascii_uppercase()
                    && key.as_bytes()[1] == b'-'
                    && key[2..].parse::<u32>().is_ok()
                    && matches!(
                        ext,
                        "sqlite" | "sqlite-wal" | "sqlite-shm" | "pending" | "queue"
                    )
                    && item.file_type()?.is_file()
                {
                    fs::remove_file(item.path())?
                }
            }
        }
        Ok(())
    }
}
struct Job {
    path: PathBuf,
    parent: Option<i64>,
    app: String,
    depth: usize,
}
struct Build<'a> {
    db: &'a Connection,
    roots: &'a Roots,
    exclusions: Vec<String>,
    chat: &'a [String],
    stop: &'a AtomicBool,
    paused: &'a AtomicBool,
    monitor: Option<&'a Monitor>,
    seen: usize,
    skipped: u64,
    changed: HashSet<i64>,
    full: bool,
    audit: bool,
    policy_changed: bool,
    background: bool,
}
fn blocked(p: &Path, protected: &[String]) -> bool {
    let k = apps::key(p);
    protected.iter().any(|s| apps::under(&k, s))
        || matches!(
            k.rsplit('\\').next(),
            Some("$recycle.bin" | "system volume information" | ".qingfeng-recovery")
        )
}
// Hash just the directory entries, never the contents of personal files.
// Changes to child folders are detected when those folders are visited.
fn signature(rows: &[volume::Row], reference: i64, app: &str, source: &str) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(&reference.to_le_bytes())
        .update(app.as_bytes())
        .update(&[0])
        .update(source.as_bytes())
        .update(&[0]);
    for row in rows {
        h.update(row.name.as_bytes())
            .update(&[0])
            .update(&row.id.to_le_bytes())
            .update(&row.flags.to_le_bytes());
        if row.flags & 16 == 0 {
            h.update(&row.size.to_le_bytes())
                .update(&row.used.to_le_bytes())
                .update(&row.modified.to_le_bytes());
        }
    }
    h.finalize().as_bytes()[..16].try_into().unwrap()
}
impl Build<'_> {
    fn check(&self) -> Result<()> {
        while (self.paused.load(Ordering::Relaxed)
            || self
                .monitor
                .is_some_and(|m| m.yielding.load(Ordering::Relaxed)))
            && !self.stop.load(Ordering::Relaxed)
        {
            if let Some(m) = self.monitor {
                let deadline = m.deadline.load(Ordering::SeqCst);
                if deadline != 0 && deadline <= now() {
                    m.pause.store(false, Ordering::SeqCst);
                    m.deadline.store(0, Ordering::SeqCst)
                }
            }
            std::thread::sleep(Duration::from_millis(120))
        }
        if self.stop.load(Ordering::Relaxed) {
            return Err("更新已停止，保留上次结果".into());
        }
        Ok(())
    }
    fn ingest(
        &mut self,
        job: Job,
        batch: std::io::Result<(i64, Vec<volume::Row>)>,
        next: &mut Vec<Job>,
    ) -> Result<()> {
        let previous = if self.full {
            None
        } else {
            self.db
                .prepare_cached("SELECT id,signature FROM dirs WHERE path=?")?
                .query_row([job.path.to_string_lossy()], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
                })
                .optional()?
        };
        let existing = previous.as_ref().map(|v| v.0);
        let Ok((reference, rows)) = batch else {
            if job.parent.is_none() {
                return Err("无法读取磁盘根目录".into());
            }
            if let Some(id) = existing {
                self.db.execute("DELETE FROM dirs WHERE id=?", [id])?;
                if let Some(parent) = job.parent {
                    self.changed.insert(parent);
                }
            }
            self.skipped += 1;
            return Ok(());
        };
        let (app, source) = apps::identify(self.roots, &job.path, &job.app);
        let hash = signature(&rows, reference, &app, &source);

        if let Some((id, Some(ref last))) = previous {
            if !self.policy_changed && *last == hash {
                if self.audit {
                    for row in rows {
                        if row.flags & volume::UNSAFE != 0 {
                            self.skipped += 1;
                            continue;
                        }
                        if row.flags & 16 != 0 {
                            let path = job.path.join(row.name);
                            if blocked(&path, &self.exclusions) {
                                self.skipped += 1;
                                continue;
                            }
                            next.push(Job {
                                path,
                                parent: Some(id),
                                depth: job.depth + 1,
                                app: app.clone(),
                            });
                        } else {
                            self.seen += 1;
                        }
                    }
                }
                return Ok(());
            }
        }
        let id = if let Some(id) = existing {
            self.db.execute("DELETE FROM files WHERE dir=?", [id])?;
            self.db.execute(
                "UPDATE dirs SET ref=?,app=?,source=?,signature=? WHERE id=?",
                params![reference, app, source, hash, id],
            )?;
            id
        } else {
            self.db
                .prepare_cached(
                    "INSERT INTO dirs(path,parent,ref,app,source,depth,signature) VALUES(?,?,?,?,?,?,?)",
                )?
                .execute(params![
                    job.path.to_string_lossy(),
                    job.parent,
                    reference,
                    app,
                    source,
                    job.depth,hash
                ])?;
            self.db.last_insert_rowid()
        };
        if !self.full {
            self.changed.insert(id);
        }
        let mut old = HashMap::new();
        if existing.is_some() {
            let mut stmt = self
                .db
                .prepare_cached("SELECT path,ref,id FROM dirs WHERE parent=?")?;
            for row in stmt.query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?),
                ))
            })? {
                let (k, v) = row?;
                old.insert(k, v);
            }
        }
        let mut insert = self
            .db
            .prepare_cached("INSERT INTO files VALUES(?,?,?,?,?,?,?,?)")?;
        let base = job.path.to_string_lossy();
        let chat = apps::chat(&format!("{base}\\_"), self.chat).unwrap_or("");
        for row in rows {
            if row.flags & volume::UNSAFE != 0 {
                self.skipped += 1;
                continue;
            }
            if row.flags & 16 != 0 {
                let child = job.path.join(&row.name);
                if blocked(&child, &self.exclusions) {
                    self.skipped += 1;
                    continue;
                }
                if let Some((prev, oldid)) = old.remove(child.to_string_lossy().as_ref()) {
                    if prev == row.id {
                        if self.audit {
                            next.push(Job {
                                path: child,
                                parent: Some(id),
                                depth: job.depth + 1,
                                app: app.clone(),
                            });
                        }
                        continue;
                    }
                    self.db.execute("DELETE FROM dirs WHERE id=?", [oldid])?;
                }
                next.push(Job {
                    path: child,
                    parent: Some(id),
                    app: app.clone(),
                    depth: job.depth + 1,
                });
            } else {
                let kind = apps::kind(&row.name);
                insert.execute(params![
                    id,
                    row.name,
                    row.size,
                    row.used,
                    row.modified / 10_000_000 - 11644473600i64,
                    row.id,
                    kind,
                    chat
                ])?;
                self.seen += 1;
            }
        }
        for (_, oldid) in old.values() {
            self.db.execute("DELETE FROM dirs WHERE id=?", [oldid])?;
        }
        Ok(())
    }
    fn walk(&mut self, mut todo: Vec<Job>, progress: &Mutex<Progress>, d: &str) -> Result<()> {
        let background = self.background;
        if todo.is_empty() {
            return Ok(());
        }
        let workers = if background || volume::battery() {
            1
        } else {
            2
        };
        let mut load = crate::background::Load::default();
        let mut last = Instant::now();
        let mut tick = Instant::now();
        // Fixed workers and a bounded queue keep disk I/O and memory predictable.
        {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(32);
            let jobs = Mutex::new(rx);
            let (out, input) = std::sync::mpsc::channel();
            let jobs = &jobs;
            std::thread::scope(|pool| -> Result<()> {
                for _ in 0..workers {
                    let send = out.clone();
                    pool.spawn(move || {
                        if background {
                            crate::background::low_priority()
                        }
                        loop {
                            let job = jobs.lock().unwrap().recv();
                            let Ok(job) = job else { break };
                            let rows = volume::directory(&job.path);
                            if send.send((job, rows)).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(out);

                let run = || -> Result<()> {
                    let mut pending = 0;
                    while !todo.is_empty() || pending > 0 {
                        self.check()?;
                        if (background || self.monitor.is_some())
                            && last.elapsed() > Duration::from_millis(35)
                        {
                            while (background && load.busy(d))
                                || (background
                                    && (self.full || self.audit)
                                    && !crate::background::idle()
                                    && !self
                                        .monitor
                                        .is_some_and(|m| m.boost.load(Ordering::SeqCst)))
                            {
                                self.check()?;
                                std::thread::sleep(Duration::from_millis(450));
                            }
                            std::thread::sleep(Duration::from_millis(if background {
                                18
                            } else if load.busy(d) {
                                22
                            } else {
                                2
                            }));
                            last = Instant::now();
                        }
                        while pending < 32 && !todo.is_empty() {
                            tx.send(todo.pop().unwrap()).map_err(|_| "目录读取已停止")?;
                            pending += 1;
                        }
                        let (job, batch) = input.recv()?;
                        pending -= 1;
                        self.ingest(job, batch, &mut todo)?;
                        if tick.elapsed() > Duration::from_millis(350) {
                            *progress.lock().unwrap() = Progress {
                                text: format!("正在整理 {d}　已查看 {} 个文件", self.seen),
                                percent: 0,
                            };
                            tick = Instant::now();
                        }
                    }
                    Ok(())
                };
                let mut run = run;
                let r = run();
                drop(tx);
                r
            })
        }
    }
}

// Track only links and category totals affected by this transaction. Triggers
// also see files removed through a cascading directory deletion.
fn track_changes(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
    CREATE TEMP TABLE released(fid INTEGER PRIMARY KEY, bytes INTEGER);
    CREATE TEMP TRIGGER released_link BEFORE DELETE ON files WHEN OLD.used>0 AND OLD.fid!=0
    BEGIN
        INSERT OR IGNORE INTO released VALUES(OLD.fid,OLD.used);
    END;
    CREATE TEMP TRIGGER count_out AFTER DELETE ON files BEGIN
        UPDATE totals SET sz=sz-OLD.sz, used=used-OLD.used,n=n-1 WHERE kind=OLD.kind;
    END;
    CREATE TEMP TRIGGER count_in AFTER INSERT ON files BEGIN
        INSERT INTO totals VALUES(NEW.kind,NEW.sz,NEW.used,1)
            ON CONFLICT(kind) DO UPDATE SET sz=sz+NEW.sz,used=used+NEW.used,n=n+1;
    END;
    CREATE TEMP TRIGGER count_change AFTER UPDATE OF used ON files BEGIN
        UPDATE totals SET used=used+NEW.used-OLD.used WHERE kind=NEW.kind;
    END;",
    )?;
    Ok(())
}

fn aggregate(db: &Connection, full: bool, mut dirty: HashSet<i64>) -> Result<()> {
    if full {
        db.execute_batch("CREATE TEMP TABLE multiple AS SELECT fid,min(rowid) AS first FROM files WHERE fid!=0 GROUP BY fid HAVING count(*)>1;
        CREATE UNIQUE INDEX temp.links ON multiple(fid);
        UPDATE files SET used=0 WHERE fid!=0 AND fid IN(SELECT fid FROM multiple) AND rowid!=(SELECT first FROM multiple WHERE multiple.fid=files.fid);
        DROP TABLE multiple;
        DELETE FROM totals;
        INSERT INTO totals SELECT kind,sum(sz),sum(used),count(*) FROM files GROUP BY kind;")?;
    } else {
        // If the previously counted link was removed, charge a surviving alias.
        let mut rescues=db.prepare("SELECT f.dir,f.rowid,r.bytes FROM released r JOIN files f ON f.rowid=(SELECT min(rowid) FROM files WHERE fid!=0 AND fid=r.fid) WHERE f.used=0")?;
        for row in rescues.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })? {
            let (dir, id, bytes) = row?;
            db.execute("UPDATE files SET used=? WHERE rowid=?", params![bytes, id])?;
            dirty.insert(dir);
        }
        let mut stmt = db.prepare("SELECT DISTINCT fid FROM files WHERE dir=? AND fid!=0")?;
        for id in dirty.clone() {
            for fid in stmt.query_map([id], |r| r.get::<_, i64>(0))? {
                let fid = fid?;
                let mut check = db.prepare_cached(
                    "SELECT dir,rowid FROM files WHERE fid!=0 AND fid=? ORDER BY rowid",
                )?;
                let links = check
                    .query_map([fid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (dir, row) in links.iter().skip(1) {
                    db.execute("UPDATE files SET used=0 WHERE rowid=?", [row])?;
                    dirty.insert(*dir);
                }
            }
        }
    }
    // The parent is created before its children. A reverse pass folds children
    // into each directory without transferring a million file paths to React.
    db.execute_batch("CREATE TEMP TABLE touched(id INTEGER PRIMARY KEY);")?;
    if full {
        db.execute("INSERT INTO touched SELECT id FROM dirs", [])?;
    } else {
        let mut add=db.prepare("WITH RECURSIVE up(id) AS(SELECT ? UNION ALL SELECT parent FROM dirs JOIN up ON dirs.id=up.id WHERE parent IS NOT NULL) INSERT OR IGNORE INTO touched SELECT id FROM up")?;
        for id in &dirty {
            add.execute([id])?;
        }
    }
    let max: i64 = db.query_row("SELECT ifnull(max(depth),0) FROM dirs", [], |r| r.get(0))?;
    let mut aggregate=db.prepare("UPDATE dirs SET (own,bytes,used,n)=(SELECT a,b+c,a+e,g+h FROM (SELECT ifnull(sum(used),0) a,ifnull(sum(sz),0) b,count(*) g FROM files WHERE dir=dirs.id),(SELECT ifnull(sum(bytes),0) c,ifnull(sum(used),0) e,ifnull(sum(n),0) h FROM dirs child WHERE child.parent=dirs.id)) WHERE depth=? AND id IN touched")?;
    for level in (0..=max).rev() {
        aggregate.execute([level])?;
    }
    db.execute_batch("DROP TABLE touched;")?;
    Ok(())
}
pub fn local_day(stamp: i64) -> i64 {
    // Keep daily snapshots aligned to the system calendar.
    let utc = windows_sys::Win32::Foundation::FILETIME {
        dwLowDateTime: ((stamp + 11644473600) * 10000000) as u32,
        dwHighDateTime: (((stamp + 11644473600) * 10000000) >> 32) as u32,
    };
    let mut ft = windows_sys::Win32::Foundation::FILETIME::default();
    if unsafe { windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&utc, &mut ft) }
        != 0
    {
        (((i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime)) / 10000000
            - 11644473600)
            / 86400
    } else {
        stamp / 86400
    }
}
fn remember(db: &Connection, stamp: i64) -> Result<()> {
    let day = local_day(stamp);
    db.execute("DELETE FROM daily WHERE day<=?", [day - 30])?;
    db.execute("DELETE FROM daily WHERE day=?", [day])?;
    db.execute("INSERT INTO daily SELECT ?,'目录',path,used,? FROM dirs WHERE depth<=3 AND (used>=1048576 OR depth=0) ORDER BY used DESC LIMIT 1500",params![day,stamp])?;
    db.execute(
        "INSERT INTO daily SELECT ?,'软件',app,sum(own),? FROM dirs WHERE app!='' GROUP BY app",
        params![day, stamp],
    )?;
    Ok(())
}
pub struct Request<'a> {
    pub disk: &'a str,
    pub protect: &'a [String],
    pub chat: &'a [String],
    pub mode: &'a str,
}
pub fn sync(
    root: &Path,
    req: Request<'_>,
    m: &Monitor,
    progress: &Mutex<Progress>,
) -> Result<Value> {
    let _lock = m.writer.try_lock().map_err(|_| "正在更新其他磁盘")?;
    let d = req.disk;
    let start = Instant::now();
    if m.stop.load(Ordering::SeqCst) {
        return Err("索引已停止".into());
    }
    let live = m.listen(d).is_ok();
    if root == home() {
        m.persist(d);
    }
    let mut changes = m.dirty.lock().unwrap().remove(d).unwrap_or_default();
    let mut conn = open(root, d)?;
    let serial = volume::serial(d);
    let mut journal = None;
    let manual = m
        .roots
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, (_, src))| src == "手动指定")
        .map(|(p, _)| p.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let policy = serde_json::to_string(&(req.protect, req.chat, &manual))?;
    let meta = conn
        .query_row(
            "SELECT serial,journal,pos,policy,skipped FROM meta",
            [],
            |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, u64>(4)?,
                ))
            },
        )
        .optional()?;
    let mut full = meta.is_none() || req.mode == "build";
    let mut policy_changed = false;
    let mut consumed = false;
    let mut audit = changes.contains(Path::new(""));
    let mut skipped = 0;
    let mut prior = (0, 0);
    if let Some((old, log, pos, previous, denied)) = meta {
        prior = (log, pos);
        full |= serial != old;
        if policy != previous {
            policy_changed = true;
            if let Ok((old_protect, old_chat, old_manual)) =
                serde_json::from_str::<(Vec<String>, Vec<String>, Vec<String>)>(&previous)
            {
                let mut roots = HashSet::new();
                for (before, after) in [
                    (old_protect, req.protect.to_vec()),
                    (old_chat, req.chat.to_vec()),
                    (old_manual, manual.iter().cloned().collect()),
                ] {
                    let before: HashSet<_> = before.into_iter().collect();
                    let after: HashSet<_> = after.into_iter().collect();
                    roots.extend(before.symmetric_difference(&after).cloned());
                }
                for p in &roots {
                    let path = Path::new(p);
                    if !crate::scan::on(path, d) {
                        continue;
                    }
                    if let Some(parent) = path.parent() {
                        changes.insert(parent.to_owned());
                    }
                    let mut q=conn.prepare("SELECT path FROM dirs WHERE path=?1 OR substr(path,1,length(?1)+1)=?1||char(92) COLLATE NOCASE")?;
                    for child in q.query_map([p], |r| r.get::<_, String>(0))? {
                        changes.insert(child?.into());
                    }
                }
            } else {
                audit = true
            }
        }
        if req.mode != "tick" || audit || (log != 0 && !full && m.automatic.load(Ordering::SeqCst))
        {
            journal = crate::journal::changes(d, log, pos);
        }
        if !full && (req.mode != "tick" || journal.as_ref().is_some_and(|j| j.2.is_some())) {
            if let Some(refs) = journal.as_mut().and_then(|j| j.2.take()) {
                consumed = true;
                let mut find = conn.prepare("SELECT path FROM dirs WHERE ref=?")?;
                for id in refs {
                    if let Some(path) =
                        find.query_row([id], |r| r.get::<_, String>(0)).optional()?
                    {
                        changes.insert(path.into());
                    }
                }
            } else {
                audit = true
            }
        }
        if !full && !audit {
            skipped = denied
        }
    }
    if full && journal.is_none() {
        journal = crate::journal::changes(d, 0, 0);
    }
    // Neither timer ticks nor a tree query should cause a copy of the whole database.
    if audit && consumed && !policy_changed && !full && changes.remove(Path::new("")) {
        audit = false;
    }
    if !full && changes.is_empty() && !policy_changed && req.mode == "tick" {
        return Ok(Value::Null);
    }
    let mut exclusions: Vec<_> = req
        .protect
        .iter()
        .map(|s| apps::key(Path::new(s)))
        .collect();
    exclusions.extend([
        apps::key(&vault::root(d)),
        apps::key(root.parent().unwrap()),
    ]);
    if m.roots.lock().unwrap().is_empty() {
        let found = apps::discover();
        *m.roots.lock().unwrap() = found;
    }
    let roots = m.roots.lock().unwrap().clone();
    let db = conn.transaction()?;
    let mut todo = Vec::new();
    if !full {
        track_changes(&db)?;
    }
    if full || audit {
        if full {
            db.execute_batch("DELETE FROM files;DELETE FROM dirs;DELETE FROM totals;")?;
        }
        let path = PathBuf::from(format!("{d}\\"));
        if blocked(&path, &exclusions) {
            return Err("此盘在保护列表中".into());
        }
        todo.push(Job {
            path,
            parent: None,
            app: String::new(),
            depth: 0,
        });
    } else {
        let mut paths: Vec<_> = changes.into_iter().collect();
        paths.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for path in paths {
            if blocked(&path, &exclusions) || !native::clean_path(&path) {
                continue;
            }
            if let Some(job)=db.query_row("SELECT parent,depth,ifnull((SELECT app FROM dirs x WHERE x.id=d.parent),'') FROM dirs d WHERE path=?",[path.to_string_lossy()],|r|Ok(Job{path:path.clone(),parent:r.get(0)?,depth:r.get(1)?,app:r.get(2)?})).optional()?{todo.push(job)}
        }
    }
    let mut build = Build {
        db: &db,
        roots: &roots,
        exclusions,
        chat: req.chat,
        stop: &m.stop,
        paused: &m.pause,
        monitor: Some(m),
        seen: 0,
        skipped,
        changed: HashSet::new(),
        full,
        audit,
        policy_changed,
        background: m.automatic.load(Ordering::SeqCst),
    };
    if !full && !audit {
        let single = std::mem::take(&mut todo);
        let mut load = crate::background::Load::default();
        for (n, job) in single.into_iter().rev().enumerate() {
            if build.background && n % 16 == 0 {
                while load.busy(d)
                    || (n >= 128 && !crate::background::idle() && !m.boost.load(Ordering::SeqCst))
                {
                    build.check()?;
                    std::thread::sleep(Duration::from_millis(400));
                }
                if n > 0 {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            build.check()?;
            let rows = volume::directory(&job.path);
            build.ingest(job, rows, &mut todo)?;
        }
    }
    build.walk(todo, progress, d)?;
    build.check()?;
    *progress.lock().unwrap() = Progress {
        text: format!("{d} 正在汇总空间"),
        percent: 95,
    };
    let updated = build.changed.len();
    aggregate(&db, full, std::mem::take(&mut build.changed))?;
    let stamp = now() as i64;
    if full
        || req.mode != "tick"
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM daily WHERE day=?)",
            [local_day(stamp)],
            |r| r.get::<_, bool>(0),
        )?
    {
        remember(&db, stamp)?
    }
    let checkpoint = journal.map(|j| (j.0, j.1)).unwrap_or_default();
    // A notification flush cannot advance the offline cursor past unprocessed events.
    db.execute("DELETE FROM meta", [])?;
    let checkpoint = if !full
        && !audit
        && req.mode == "tick"
        && (checkpoint.0 == 0 || checkpoint.0 != prior.0 || checkpoint.1 < prior.1 || !consumed)
    {
        prior
    } else {
        checkpoint
    };
    db.execute(
        "INSERT INTO meta VALUES(?,?,?,?,?,?)",
        params![
            stamp,
            serial,
            checkpoint.0,
            checkpoint.1,
            build.skipped,
            policy
        ],
    )?;
    build.check()?;
    let count = build.seen;
    if volume::serial(d) != serial {
        return Err("磁盘已更换，请重新选择".into());
    }
    db.commit()?;
    if root == home() {
        if full || audit || req.mode == "resume" {
            m.complete.lock().unwrap().insert((d.to_owned(), serial));
        }
        let mut saved = m.saved.lock().unwrap();
        if let Some(v) = saved.get_mut(d) {
            v.clear();
        }
        let _ = fs::remove_file(queue_path(d));
    }
    Ok(
        json!({"elapsed":start.elapsed().as_millis(),"checked":count,"full":full,"audit":audit,"updated":updated,"watching":live}),
    )
}
pub fn summary(d: &str) -> Result<Value> {
    let db = connection(d)?;
    let value=db.query_row("SELECT t,skipped,bytes,used,n,id FROM meta,dirs WHERE parent IS NULL",[],|r|Ok(json!({"disk":d,"serial":volume::serial(d),"at":r.get::<_,i64>(0)?,"skipped":r.get::<_,u64>(1)?,"bytes":r.get::<_,i64>(2)?,"used":r.get::<_,i64>(3)?,"count":r.get::<_,i64>(4)?,"root":r.get::<_,i64>(5)?}))).optional()?;
    Ok(value.unwrap_or(Value::Null))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_is_bounded_and_deduplicated() {
        let mut paths = HashSet::new();
        for _ in 0..5000 {
            note_change(&mut paths, Path::new(r"C:\cache"));
        }
        assert_eq!(paths.len(), 1);
        for n in 0..=MAX_PENDING {
            note_change(&mut paths, Path::new(&format!(r"C:\{n}")));
        }
        assert_eq!(paths, HashSet::from([PathBuf::new()]));
    }
    #[test]
    #[ignore]
    fn live() {
        let m = Monitor::default();
        for d in native::drives() {
            let root = home();
            let x = sync(
                &root,
                Request {
                    disk: &d.id,
                    protect: &[],
                    chat: &[],
                    mode: "build",
                },
                &m,
                &Mutex::default(),
            )
            .unwrap();
            println!("{} {x} {}", d.id, summary(&d.id).unwrap());
            let tmp = std::env::temp_dir();
            if tmp.to_str().unwrap().starts_with(&d.id) && x["watching"] == true {
                let token = format!("qingfeng-index-{}-{}.txt", std::process::id(), now());
                let file = tmp.join(&token);
                let tick = || {
                    std::thread::sleep(Duration::from_millis(500));
                    let y = sync(
                        &root,
                        Request {
                            disk: &d.id,
                            protect: &[],
                            chat: &[],
                            mode: "tick",
                        },
                        &m,
                        &Mutex::default(),
                    )
                    .unwrap();
                    println!("{} change {y}", d.id);
                    let db = connection(&d.id).unwrap();
                    db.query_row("SELECT count(*) FROM files WHERE name=?", [&token], |r| {
                        r.get::<_, i64>(0)
                    })
                    .unwrap()
                };
                fs::write(&file, b"local index change").unwrap();
                let added = tick();
                fs::remove_file(&file).unwrap();
                let removed = tick();
                assert_eq!((added, removed), (1, 0));
            }
        }
    }
}

#[cfg(test)]
mod verification {
    use super::*;
    #[test]
    #[ignore]
    fn probe_resume() {
        let m = Monitor::default();
        let base = std::env::temp_dir().join(format!("qf-probe-{}-{}", std::process::id(), now()));
        fs::create_dir(&base).unwrap();
        let d = base.to_string_lossy()[..2].to_string();
        let file = base.join("probe.jpg");
        let root = home();
        let update = || {
            let r = sync(
                &root,
                Request {
                    disk: &d,
                    protect: &[],
                    chat: &[],
                    mode: "resume",
                },
                &m,
                &Mutex::default(),
            )
            .unwrap();
            assert_eq!(r["audit"], false);
            assert_eq!(r["full"], false);
            println!("incremental {r}");
            connection(&d).unwrap().query_row("SELECT count(*) FROM files JOIN dirs ON dirs.id=dir WHERE path=? AND name='probe.jpg'",[base.to_string_lossy()],|r|r.get::<_,u32>(0)).unwrap()
        };
        fs::write(&file, b"new").unwrap();
        assert_eq!(update(), 1);
        fs::remove_file(&file).unwrap();
        assert_eq!(update(), 0);
        fs::remove_dir(base).unwrap();
    }
    #[test]
    #[ignore]
    fn resume_catalog() {
        let m = Monitor::default();
        for d in native::drives() {
            let r = sync(
                &home(),
                Request {
                    disk: &d.id,
                    protect: &[],
                    chat: &[],
                    mode: "resume",
                },
                &m,
                &Mutex::default(),
            )
            .unwrap();
            println!("{} calibrated {r}", d.id);
            let db = connection(&d.id).unwrap();
            let totals: (i64, i64) = db
                .query_row("SELECT sum(n),sum(used) FROM totals", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            let dirs: (i64, i64) = db
                .query_row("SELECT n,used FROM dirs WHERE parent IS NULL", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(totals, dirs);
        }
    }
    #[test]
    #[ignore]
    fn read_catalog() {
        let s = crate::query::Session::default();
        let disks = native::drives()
            .into_iter()
            .map(|x| x.id)
            .collect::<Vec<_>>();
        for disk in &disks {
            let start = Instant::now();
            let a = crate::query::Args {
                disk: disk.clone(),
                disks: vec![disk.clone()],
                min: 104857600,
                ..Default::default()
            };
            let files = crate::query::page(&a, &s).unwrap();
            let t = start.elapsed();
            let root = crate::query::tree(&a, &s).unwrap();
            let map = start.elapsed() - t;
            assert!(root["count"].as_u64().unwrap() > 0);
            let categories = crate::query::breakdown(&a, &s).unwrap();
            assert!(!categories.as_array().unwrap().is_empty());
            let history = crate::query::history(&a).unwrap();
            let chat = crate::query::page(
                &crate::query::Args {
                    mode: "chat".into(),
                    min: 1,
                    disks: vec![disk.clone()],
                    ..Default::default()
                },
                &s,
            )
            .unwrap();
            assert!(chat["items"].is_array());
            let series = history["series"].as_array().unwrap();
            assert!((1..=30).contains(&series.len()));
            assert!(series
                .windows(2)
                .all(|pair| pair[0]["day"].as_i64() < pair[1]["day"].as_i64()));
            let apps = crate::query::breakdown(
                &crate::query::Args {
                    disk: disk.clone(),
                    mode: "apps".into(),
                    ..Default::default()
                },
                &s,
            )
            .unwrap();
            println!(
                "{disk} files={} search={t:?} tree={map:?} categories={} software={} total={:?}",
                files["count"],
                categories.as_array().unwrap().len(),
                apps.as_array().unwrap().len(),
                start.elapsed()
            );
        }
    }
    #[test]
    fn lifecycle() {
        let name = format!("qingfeng-fixture-atlas-{}-{}", std::process::id(), now());
        let base = std::env::temp_dir().join(name);
        let dir = base.join("files");
        let dbroot = base.join("db");
        fs::create_dir_all(&dir).unwrap();
        let d = &dir.to_str().unwrap()[..2];
        let conn = open(&dbroot, d).unwrap();
        let root = dir.join("test");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a.txt"), vec![4; 128000]).unwrap();
        fs::hard_link(root.join("a.txt"), root.join("b.txt")).unwrap();
        let pause = AtomicBool::new(false);
        let stop = AtomicBool::new(false);
        let roots = Roots::new();
        let mut b = Build {
            db: &conn,
            roots: &roots,
            exclusions: vec![],
            chat: &[],
            stop: &stop,
            paused: &pause,
            monitor: None,
            seen: 0,
            skipped: 0,
            changed: HashSet::new(),
            full: true,
            audit: false,
            policy_changed: false,
            background: false,
        };
        let job = || Job {
            path: dir.clone(),
            parent: None,
            depth: 0,
            app: String::new(),
        };
        b.walk(vec![job()], &Mutex::default(), d).unwrap();
        aggregate(&conn, true, HashSet::new()).unwrap();
        let totals = || {
            conn.query_row(
                "SELECT used,bytes,n FROM dirs WHERE parent IS NULL",
                [],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, u64>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        assert!(totals().0 > 0 && totals().0 < 200000);
        assert_eq!(totals().1, 256000);
        b.full = false;
        track_changes(&conn).unwrap();
        fs::rename(&root, dir.join("renamed")).unwrap();
        fs::write(dir.join("file.txt"), b"hello").unwrap();
        b.walk(vec![job()], &Mutex::default(), d).unwrap();
        aggregate(&conn, false, std::mem::take(&mut b.changed)).unwrap();
        assert_eq!(totals().2, 3);
        assert_eq!(totals().1, 256005);
        let before = totals().0;
        let renamed = dir.join("renamed");
        let alias = dir.join("alias.txt");
        fs::hard_link(renamed.join("a.txt"), &alias).unwrap();
        b.walk(vec![job()], &Mutex::default(), d).unwrap();
        aggregate(&conn, false, std::mem::take(&mut b.changed)).unwrap();
        assert_eq!(totals().0, before);
        fs::remove_dir_all(&renamed).unwrap();
        b.walk(vec![job()], &Mutex::default(), d).unwrap();
        aggregate(&conn, false, std::mem::take(&mut b.changed)).unwrap();
        assert_eq!(totals().0, before);
        b.audit = true;
        b.walk(vec![job()], &Mutex::default(), d).unwrap();
        assert!(b.changed.is_empty());
        let counted: u64 = conn
            .query_row("SELECT sum(used) FROM totals", [], |r| r.get(0))
            .unwrap();
        assert_eq!(counted, before);
        remember(&conn, now() as i64 - 86400 * 31).unwrap();
        remember(&conn, now() as i64).unwrap();
        let days: i64 = conn
            .query_row("SELECT COUNT(DISTINCT day) FROM daily", [], |r| r.get(0))
            .unwrap();
        assert_eq!(days, 1);
        stop.store(true, Ordering::Relaxed);
        assert!(b.walk(vec![job()], &Mutex::default(), d).is_err());
        drop(b);
        drop(conn);
        fs::remove_dir_all(base).unwrap()
    }
}
