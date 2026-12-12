//! Everything supplies read-only search hints. Only the local catalogue can
//! grant an entry a file identity, and management rechecks that identity.
use crate::{
    apps, large,
    query::{self, Args, Candidate, Session},
    store::{self, Result},
    vault, volume,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::{Duration, Instant},
};

use large::FLOOR;
const TTL: Duration = Duration::from_secs(30);
type Hits = Arc<Vec<large::LargeFile>>;
struct Snapshot {
    serial: u32,
    when: Instant,
    protect: Vec<String>,
    files: Option<Hits>,
}

#[derive(Default)]
pub struct Cache(Mutex<HashMap<String, Snapshot>>);
impl Cache {
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    fn get(
        &self,
        disk: &str,
        serial: u32,
        protect: &[String],
        load: impl FnOnce() -> Option<Vec<large::LargeFile>>,
    ) -> Option<Hits> {
        // Serialise concurrent page requests. Never hold a session or database
        // lock while waiting for Everything to reply.
        let mut cache = self.0.lock().unwrap();
        if let Some(hit) = cache.get(disk) {
            if hit.serial == serial && hit.protect == protect && hit.when.elapsed() < TTL {
                return hit.files.clone();
            }
        }
        let files = load().map(Arc::new);
        cache.insert(
            disk.into(),
            Snapshot {
                serial,
                when: Instant::now(),
                protect: protect.to_vec(),
                files: files.clone(),
            },
        );
        files
    }
}

fn read_only(f: &large::LargeFile, serial: u32) -> Candidate {
    let uid = blake3::hash(format!("lookup/{serial}/{}/{}/{}", f.size, f.mtime, f.path).as_bytes());
    Candidate {
        uid: format!("view-{}", &uid.to_hex()[..32]),
        path: f.path.clone(),
        size: f.size,
        mtime: f.mtime,
        kind: apps::kind(&f.path).into(),
        app: String::new(),
        chat: String::new(),
        reason: "仅可定位".into(),
        fid: 0,
        serial,
    }
}

fn merge(rows: &mut Vec<Candidate>, hits: &[large::LargeFile], serial: u32) {
    let mut positions: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.clone(), i))
        .collect();
    for f in hits {
        if let Some(&i) = positions.get(&f.path) {
            if rows[i].size != f.size || rows[i].mtime != f.mtime || rows[i].serial != serial {
                rows[i] = read_only(f, serial);
            }
        } else {
            positions.insert(f.path.clone(), rows.len());
            rows.push(read_only(f, serial));
        }
    }
}

pub fn large_files(a: &Args, s: &Session) -> Result<(Vec<Candidate>, Value)> {
    let mut output = Vec::new();
    let mut sources = Vec::new();
    let term = a.term.trim().to_lowercase();
    let selected = s.protect.lock().unwrap().clone();
    for d in &a.disks {
        let serial = volume::serial(d);
        let root = PathBuf::from(format!("{d}\\"));
        let mut protect = selected.clone();
        protect.push(vault::root(d).display().to_string());
        protect.push(store::home().parent().unwrap().display().to_string());
        // For small-file filters rely on the catalogue rather than issuing
        // tens of thousands of filesystem probes on every cold start.
        let fast = if a.min >= FLOOR && a.app.is_empty() {
            s.lookup.get(d, serial, &protect, || {
                large::from_index(
                    &[root],
                    FLOOR,
                    &protect,
                    &AtomicBool::new(false),
                    &Mutex::default(),
                )
                .map(|out| out.files)
                .filter(|v| !v.is_empty())
            })
        } else {
            None
        };
        let read_catalog = || -> Result<Option<Vec<Candidate>>> {
            if !store::exists(d) || store::summary(d)?.is_null() {
                return Ok(None);
            }
            query::candidates(
                &Args {
                    disks: vec![d.clone()],
                    min: a.min,
                    mode: "large".into(),
                    term: a.term.clone(),
                    kind: a.kind.clone(),
                    app: a.app.clone(),
                    ..Default::default()
                },
                s,
                false,
            )
            .map(Some)
        };
        let (catalog, mut rows) = match read_catalog() {
            Ok(Some(rows)) => (true, rows),
            Ok(None) => (false, Vec::new()),
            Err(_) if fast.is_some() => (false, Vec::new()),
            Err(e) => return Err(e),
        };
        if serial != volume::serial(d) {
            return Err("磁盘已更换，请刷新".into());
        }
        if let Some(files) = &fast {
            merge(&mut rows, files, serial);
        }
        rows.retain(|f| {
            f.size >= a.min
                && (a.kind.is_empty() || a.kind == f.kind)
                && (term.is_empty() || f.path.to_lowercase().contains(&term))
                && !crate::scan::protected(Path::new(&f.path), &protect)
        });
        sources.push(json!({"disk":d, "everything":fast.is_some(), "catalog":catalog}));
        output.extend(rows);
    }
    if *s.protect.lock().unwrap() != selected {
        return Err("保护目录已变更，请刷新".into());
    }
    query::filter_and_sort(a, &mut output);
    Ok((output, Value::Array(sources)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(name: &str) -> large::LargeFile {
        large::LargeFile {
            path: format!(r"D:\Videos\{name}.mp4"),
            size: FLOOR,
            mtime: 123,
        }
    }
    #[test]
    fn unverified_files_are_read_only() {
        let mut original = read_only(&hit("one"), 1);
        original.reason.clear();
        original.fid = 234;
        let mut rows = vec![original];
        merge(&mut rows, &[hit("one"), hit("two"), hit("two")], 1);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].fid, 234);
        assert_ne!(rows[1].reason, "");
        let s = Session::default();
        let id = rows[1].uid.clone();
        s.files.lock().unwrap().insert(id.clone(), rows[1].clone());
        assert!(crate::manage::preview(
            &Args {
                ids: vec![id],
                mode: "large".into(),
                ..Default::default()
            },
            &s
        )
        .is_err());
        let mut changed = hit("one");
        changed.mtime += 1;
        merge(&mut rows, &[changed], 1);
        assert_eq!(rows[0].fid, 0);
        assert_ne!(rows[0].reason, "");
        merge(&mut rows, &[hit("three")], 2);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].path, hit("two").path);
    }
    #[test]
    fn cache_invalidation() {
        let cache = Cache::default();
        cache.get("D:", 1, &[], || Some(vec![hit("one")])).unwrap();
        assert_eq!(cache.get("D:", 1, &[], || panic!()).unwrap().len(), 1);
        assert!(cache.get("D:", 1, &["protected".into()], || None).is_none());
        assert!(cache
            .get("D:", 2, &["protected".into()], || Some(vec![]))
            .is_some());
        cache.clear();
        assert!(cache.get("D:", 2, &["protected".into()], || None).is_none());
    }
    #[test]
    #[ignore]
    fn local_readonly() {
        let s = Session::default();
        for d in crate::native::drives() {
            assert!(
                !store::exists(&d.id),
                "only run in an isolated test directory"
            );
            let mut a = Args {
                mode: "large".into(),
                min: FLOOR * 2,
                disks: vec![d.id.clone()],
                ..Default::default()
            };
            let now = Instant::now();
            let first = query::page(&a, &s).unwrap();
            let ms = now.elapsed();
            let then = Instant::now();
            let again = query::page(&a, &s).unwrap();
            println!(
                "{} {} hits first {:?} cached {:?}",
                d.id,
                first["count"],
                ms,
                then.elapsed()
            );
            assert_eq!(first, again);
            assert_eq!(first["sources"][0]["everything"], true);
            assert!(first["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["reason"] == "仅可定位" && f["size"].as_u64().unwrap() >= a.min));
            assert!(!first["items"].as_array().unwrap().is_empty());
            let file = first["items"][0]["path"].as_str().unwrap().to_string();
            *s.protect.lock().unwrap() = vec![file.clone()];
            a.term = file;
            assert_eq!(query::page(&a, &s).unwrap()["count"], 0);
            s.protect.lock().unwrap().clear();
            a.term = "qa-no-such-file-903654732".into();
            assert_eq!(query::page(&a, &s).unwrap()["count"], 0);
        }
    }
}
