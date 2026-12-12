//! Read-only inventory. Never populate the cleanup snapshot with these paths.
use crate::{scan, Progress};
use serde::Serialize;
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

pub(crate) const FLOOR: u64 = 50 * 1024 * 1024;
const PLACEHOLDER_OR_LINK: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
#[derive(Clone, Serialize)]
pub struct LargeFile {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
}
#[derive(Serialize, Default)]
pub struct Inventory {
    pub files: Vec<LargeFile>,
    indexed: bool,
    indexed_disks: Vec<String>,
    walked_disks: Vec<String>,
    checked: u64,
    skipped: u64,
    inaccessible: u64,
    elapsed: u64,
}
fn excluded(p: &Path, protect: &[String]) -> bool {
    let name = p.file_name().unwrap_or_default();
    [
        "$Recycle.Bin",
        "System Volume Information",
        ".QingFeng-Recovery",
    ]
    .iter()
    .any(|s| name.eq_ignore_ascii_case(s))
        || (!protect.is_empty() && scan::protected(p, protect))
}
// Keep a bounded number of workers. A worker returns its directory's subfolders
// to the shared stack so that one large tree can use all workers.
#[derive(Default)]
struct Queue {
    pending: Vec<PathBuf>,
    active: usize,
    out: Inventory,
    last_tick: Option<Instant>,
}
fn visit(dir: &Path, protect: &[String], stop: &AtomicBool) -> Queue {
    let mut batch = Queue::default();
    if excluded(dir, protect) {
        batch.out.skipped += 1;
        return batch;
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        batch.out.inaccessible += 1;
        return batch;
    };
    if meta.file_attributes() & PLACEHOLDER_OR_LINK != 0 {
        batch.out.skipped += 1;
        return batch;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        batch.out.inaccessible += 1;
        return batch;
    };
    let out = &mut batch.out;
    for entry in entries {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(entry) = entry else {
            out.inaccessible += 1;
            continue;
        };
        let Ok(m) = entry.metadata() else {
            out.inaccessible += 1;
            continue;
        };
        if m.file_attributes() & PLACEHOLDER_OR_LINK != 0 {
            out.skipped += 1;
            continue;
        }
        if m.is_dir() {
            batch.pending.push(entry.path());
            continue;
        }
        if !m.is_file() {
            continue;
        }
        out.checked += 1;
        if m.len() < FLOOR {
            continue;
        }
        let path = entry.path();
        if excluded(&path, protect) {
            out.skipped += 1;
            continue;
        }
        let Some(path) = path.to_str() else {
            out.skipped += 1;
            continue;
        };
        out.files.push(large_file(path, &m));
    }
    batch
}
// The index supplies candidates only. Check every parent from the volume
// root down before touching a file. Never enter a protected or linked tree.
pub(crate) fn from_index(
    roots: &[PathBuf],
    min: u64,
    protect: &[String],
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Option<Inventory> {
    let start = Instant::now();
    let mut out = Inventory {
        indexed: true,
        ..Default::default()
    };
    let mut verified = std::collections::HashSet::new();
    for root in roots {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        *progress.lock().unwrap() = Progress {
            percent: 0,
            text: format!("正在查询 {} 的本地索引", root.display()),
        };
        let candidates = crate::index::query(root, min, stop)?;
        out.indexed_disks
            .push(root.display().to_string().trim_end_matches('\\').to_owned());
        let mut last = Instant::now();
        'file: for path in candidates {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            out.checked += 1;
            if last.elapsed() > Duration::from_millis(240) {
                *progress.lock().unwrap() = Progress {
                    percent: 0,
                    text: format!(
                        "正在核对 {}　已检查 {} 个候选文件",
                        root.display(),
                        out.checked
                    ),
                };
                last = Instant::now();
            }
            let mut parent = root.clone();
            if excluded(root, protect) {
                out.skipped += 1;
                continue;
            }
            for part in path.parent()?.strip_prefix(root).ok()?.components() {
                parent.push(part);
                if verified.contains(&parent) {
                    continue;
                }
                if excluded(&parent, protect) {
                    out.skipped += 1;
                    continue 'file;
                }
                let Ok(meta) = fs::symlink_metadata(&parent) else {
                    out.inaccessible += 1;
                    continue 'file;
                };
                if !meta.is_dir() || meta.file_attributes() & PLACEHOLDER_OR_LINK != 0 {
                    out.skipped += 1;
                    continue 'file;
                }
                verified.insert(parent.clone());
            }
            if excluded(&path, protect) {
                out.skipped += 1;
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                out.inaccessible += 1;
                continue;
            };
            if !meta.is_file()
                || meta.file_attributes() & PLACEHOLDER_OR_LINK != 0
                || meta.len() < min
            {
                out.skipped += 1;
                continue;
            }
            out.files.push(large_file(path.to_str()?, &meta));
        }
    }
    finish(&mut out, start);
    Some(out)
}
fn large_file(path: &str, m: &fs::Metadata) -> LargeFile {
    LargeFile {
        path: path.into(),
        size: m.len(),
        mtime: m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_secs()),
    }
}
fn finish(out: &mut Inventory, start: Instant) {
    out.files
        .sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    out.files.dedup_by(|a, b| a.path == b.path);
    out.elapsed = start.elapsed().as_millis() as u64;
}
pub fn analyze(
    roots: &[PathBuf],
    protect: &[String],
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
    full: bool,
) -> Result<Inventory, String> {
    analyze_with(roots, protect, stop, progress, |root| {
        if full {
            None
        } else {
            from_index(std::slice::from_ref(root), FLOOR, protect, stop, progress)
        }
    })
}

fn analyze_with(
    roots: &[PathBuf],
    protect: &[String],
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
    mut lookup: impl FnMut(&PathBuf) -> Option<Inventory>,
) -> Result<Inventory, String> {
    let start = Instant::now();
    let mut result = Inventory::default();
    for root in roots {
        let one = std::slice::from_ref(root);
        let fast = lookup(root);
        if stop.load(Ordering::Relaxed) {
            return Err("分析已停止".into());
        }
        let part = match fast {
            Some(data) => data,
            None => {
                result
                    .walked_disks
                    .push(root.display().to_string().trim_end_matches('\\').to_owned());
                collect(one, protect, stop, progress)?
            }
        };
        result.indexed |= part.indexed;
        result.indexed_disks.extend(part.indexed_disks);
        result.files.extend(part.files);
        result.checked += part.checked;
        result.skipped += part.skipped;
        result.inaccessible += part.inaccessible;
    }
    finish(&mut result, start);
    Ok(result)
}

fn collect(
    roots: &[PathBuf],
    protect: &[String],
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Inventory, String> {
    let start = Instant::now();
    let work = Mutex::new(Queue::default());
    let ready = std::sync::Condvar::new();

    let workers = std::thread::available_parallelism().map_or(2, |v| v.get().clamp(1, 4));
    for root in roots {
        let disk = root.display().to_string();
        work.lock().unwrap().pending.push(root.clone());

        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let dir = {
                        let mut q = work.lock().unwrap();
                        while q.pending.is_empty() && q.active > 0 && !stop.load(Ordering::Relaxed)
                        {
                            q = ready.wait(q).unwrap();
                        }
                        if stop.load(Ordering::Relaxed) {
                            ready.notify_all();
                            return;
                        }
                        let Some(dir) = q.pending.pop() else { return };
                        q.active += 1;
                        dir
                    };
                    let batch = visit(&dir, protect, stop);
                    let mut q = work.lock().unwrap();
                    q.active -= 1;
                    let wake = !batch.pending.is_empty() || q.active == 0;
                    q.pending.extend(batch.pending);
                    let out = &mut q.out;
                    out.files.extend(batch.out.files);
                    out.checked += batch.out.checked;
                    out.skipped += batch.out.skipped;
                    out.inaccessible += batch.out.inaccessible;

                    if q.last_tick
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(220))
                    {
                        let out = &q.out;
                        *progress.lock().unwrap() = Progress {
                            percent: 0,
                            text: format!(
                                "正在检查 {}　已查看 {} 个文件，找到 {} 个 ≥ 50 MB",
                                disk,
                                out.checked,
                                out.files.len()
                            ),
                        };
                        q.last_tick = Some(Instant::now());
                    }
                    if wake {
                        ready.notify_all()
                    }
                });
            }
        });
        if stop.load(Ordering::Relaxed) {
            return Err("已停止分析，原有结果已保留".into());
        }
    }
    let mut out = work.into_inner().unwrap().out;
    finish(&mut out, start);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_index_never_walks_a_successful_drive() {
        let tmp = std::env::temp_dir().join(format!("qf-mixed-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let roots = [tmp.join("fast"), tmp.join("slow")];
        for root in &roots {
            fs::create_dir(root).unwrap();
            fs::File::create(root.join("example.mp4"))
                .unwrap()
                .set_len(FLOOR)
                .unwrap();
        }
        let result = analyze_with(
            &roots,
            &[],
            &AtomicBool::new(false),
            &Mutex::default(),
            |root| {
                (root == &roots[0]).then(|| Inventory {
                    indexed: true,
                    indexed_disks: vec!["fast".into()],
                    ..Default::default()
                })
            },
        )
        .unwrap();
        assert_eq!(result.checked, 1);
        assert_eq!(result.files.len(), 1);
        assert_eq!(
            result.files[0].path,
            roots[1].join("example.mp4").display().to_string()
        );
        assert_eq!(result.walked_disks.len(), 1);
        assert_eq!(result.indexed_disks, ["fast"]);
        for root in &roots {
            fs::remove_file(root.join("example.mp4")).unwrap();
            fs::remove_dir(root).unwrap();
        }
        fs::remove_dir(tmp).unwrap();
    }

    #[test]
    fn separates_large_files_and_honors_protection() {
        let root = std::env::temp_dir().join(format!("qf-large-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let secret = root.join("protected");
        for name in [
            "protected",
            "protected2",
            "$Recycle.Bin",
            ".QingFeng-Recovery",
            "videos",
        ] {
            let folder = root.join(name);
            fs::create_dir(&folder).unwrap();
            fs::File::create(folder.join("demo.mkv"))
                .unwrap()
                .set_len(if name == "videos" { FLOOR * 2 } else { FLOOR })
                .unwrap();
        }
        fs::File::create(root.join("tiny.tmp"))
            .unwrap()
            .set_len(2)
            .unwrap();
        let run = |cancel| {
            collect(
                std::slice::from_ref(&root),
                &[secret.display().to_string()],
                &AtomicBool::new(cancel),
                &Mutex::default(),
            )
        };
        let out = run(false).unwrap();
        assert!(run(true).is_err());
        assert_eq!(out.files.len(), 2);
        assert_eq!(out.checked, 3);
        assert_eq!(out.skipped, 3);
        assert_eq!(out.files[0].size, FLOOR * 2);
        assert!(out.files[1].path.contains("protected2"));
        assert!(secret.join("demo.mkv").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore]
    fn compare_local_modes() {
        let stop = AtomicBool::new(false);
        let progress = Mutex::default();
        for d in crate::native::drives() {
            let roots = [PathBuf::from(format!("{}\\", d.id))];
            let protected = [crate::vault::root(&d.id).display().to_string()];
            let Some(index) = from_index(&roots, FLOOR, &protected, &stop, &progress) else {
                continue;
            };
            let full = collect(&roots, &protected, &stop, &progress).unwrap();
            let paths = |scan: &Inventory| {
                scan.files
                    .iter()
                    .filter(|f| f.size >= 104857600)
                    .map(|f| f.path.to_lowercase())
                    .collect::<std::collections::HashSet<_>>()
            };
            let a = paths(&index);
            let b = paths(&full);
            println!(
                "{} index {} in {}ms, full {} in {}ms, index only {} full only {}",
                d.id,
                a.len(),
                index.elapsed,
                b.len(),
                full.elapsed,
                a.difference(&b).count(),
                b.difference(&a).count()
            );
        }
    }
    #[test]
    #[ignore]
    fn local_volume_summary() {
        let fast = std::env::var_os("QF_INDEX").is_some();
        for d in crate::native::drives() {
            let out = analyze(
                &[PathBuf::from(format!("{}\\", d.id))],
                &[crate::vault::root(&d.id).display().to_string()],
                &AtomicBool::new(false),
                &Mutex::default(),
                !fast,
            )
            .unwrap();
            println!("indexed {}", out.indexed);
            println!(
                "{} checked={} >=100MiB={} skipped={} unavailable={} elapsed={}ms",
                d.id,
                out.checked,
                out.files
                    .iter()
                    .filter(|x| x.size >= 100 * 1024 * 1024)
                    .count(),
                out.skipped,
                out.inaccessible,
                out.elapsed
            );
            assert!(out.files.windows(2).all(|p| p[0].size >= p[1].size));
        }
    }
}
