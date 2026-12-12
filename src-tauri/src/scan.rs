//! Independent, conservative rules for known per-user cache locations.
use crate::{native, now, Entry, Options, Progress};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
#[derive(Clone, Copy, PartialEq)]
enum Match {
    Cache,
    Temp,
    Logs,
    Dmp,
    SteamLog,
    RootDump,
}
struct Rule {
    base: PathBuf,
    label: String,
    kind: &'static str,
    age: u64,
    level: usize,
    proc: String,
    pattern: Match,
    routine: bool,
    tip: &'static str,
}
const WEB: &str = "下次访问可能稍慢，保留网站登录、密码和历史记录。";
const APP: &str = "关闭应用后处理。仅限生成的缓存，保留设置、会话和项目文件。";
const GPU: &str = "退出游戏和渲染软件后再处理，下次启动可能需要重新编译。";
const LOG: &str = "排查问题时请保留。仅列出超过保留期的日志或诊断文件。";
const INSTALL: &str = "重新安装或回退扩展时可能需要再次下载。不会触碰已安装的扩展。";
fn rules(opt: &Options) -> Vec<Rule> {
    let mut list = Vec::new();
    let mut add =
        |base: PathBuf, label: &str, kind, age, level, proc: &str, pattern, routine, tip| {
            if !base.is_absolute() || !opt.disks.iter().any(|d| on(&base, d)) {
                return;
            }
            list.push(Rule {
                base,
                label: label.into(),
                kind,
                age,
                level,
                proc: proc.into(),
                pattern,
                routine,
                tip,
            })
        };
    if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for (label, p, exe) in [
            ("Edge", r"Microsoft\Edge\User Data", "msedge.exe"),
            ("Chrome", r"Google\Chrome\User Data", "chrome.exe"),
            (
                "Brave",
                r"BraveSoftware\Brave-Browser\User Data",
                "brave.exe",
            ),
            ("Chromium", r"Chromium\User Data", "chromium.exe"),
            (
                "360 极速浏览器",
                r"360Chrome\Chrome\User Data",
                "360chrome.exe",
            ),
        ] {
            let base = local.join(p);
            if !native::clean_path(&base) {
                continue;
            }
            for item in children(&base) {
                let name = item.file_name().unwrap_or_default().to_string_lossy();
                if name != "Default"
                    && !name
                        .strip_prefix("Profile ")
                        .is_some_and(|n| n.parse::<u32>().is_ok())
                {
                    continue;
                }
                for leaf in [
                    "Cache",
                    "Code Cache",
                    "GPUCache",
                    "DawnWebGPUCache",
                    "DawnGraphiteCache",
                ] {
                    add(
                        item.join(leaf),
                        &format!("{label} 网页缓存"),
                        "浏览器",
                        0,
                        18,
                        exe,
                        Match::Cache,
                        true,
                        WEB,
                    )
                }
            }
            if opt.deep {
                add(
                    base.join("Crashpad/reports"),
                    &format!("{label} 崩溃报告"),
                    "诊断",
                    14,
                    2,
                    exe,
                    Match::Dmp,
                    false,
                    LOG,
                )
            }
        }
        let ff = local.join("Mozilla/Firefox/Profiles");
        if native::clean_path(&ff) {
            for item in children(&ff) {
                add(
                    item.join("cache2/entries"),
                    "Firefox 网页缓存",
                    "浏览器",
                    0,
                    3,
                    "firefox.exe",
                    Match::Cache,
                    true,
                    WEB,
                )
            }
        }
        for (p, label) in [
            ("NVIDIA/DXCache", "NVIDIA"),
            ("NVIDIA/GLCache", "NVIDIA"),
            ("AMD/DxCache", "AMD"),
            ("AMD/VkCache", "AMD"),
            ("AMD/GLCache", "AMD"),
            ("D3DSCache", "DirectX"),
        ] {
            add(
                local.join(p),
                &format!("{label} 着色器缓存"),
                "游戏",
                3,
                8,
                "",
                Match::Cache,
                false,
                GPU,
            )
        }
        add(
            local.join("CrashDumps"),
            "程序崩溃转储",
            "诊断",
            7,
            1,
            "",
            Match::Dmp,
            false,
            LOG,
        );
        add(
            local.join("Temp"),
            "用户临时文件",
            "系统",
            7,
            if opt.deep { 2 } else { 0 },
            "",
            Match::Temp,
            false,
            "只处理过期的 .tmp 和 .temp 文件，请先关闭安装程序。",
        );
        add(
            local.join("Temp"),
            "临时目录日志",
            "诊断",
            14,
            0,
            "",
            Match::Logs,
            false,
            LOG,
        );
        for p in ["pip/Cache/http-v2", "pip/Cache/http"] {
            add(
                local.join(p),
                "pip 下载缓存",
                "开发",
                14,
                10,
                "pip.exe|pip3.exe|python.exe",
                Match::Cache,
                false,
                "仅扫描默认 HTTP 缓存。离线安装时建议保留。",
            )
        }
        add(
            local.join("npm-cache/_logs"),
            "npm 旧日志",
            "开发",
            14,
            1,
            "node.exe",
            Match::Logs,
            false,
            LOG,
        );
        if opt.deep {
            add(
                local.join("NuGet/v3-cache"),
                "NuGet HTTP 缓存",
                "开发",
                30,
                6,
                "dotnet.exe|devenv.exe",
                Match::Cache,
                false,
                "不处理全局包或项目依赖。重建时可能需要联网。",
            )
        }
        add(
            local.join("Steam/htmlcache/Cache"),
            "Steam 网页缓存",
            "游戏",
            1,
            10,
            "steam.exe|steamwebhelper.exe",
            Match::Cache,
            false,
            WEB,
        );
        for base in ["EpicGamesLauncher/Saved", "EpicGamesLauncher/Saved/Logs"] {
            let dir = local.join(base);
            if base.ends_with("Logs") {
                add(
                    dir,
                    "Epic 启动器日志",
                    "游戏",
                    14,
                    1,
                    "epicgameslauncher.exe",
                    Match::Logs,
                    false,
                    LOG,
                )
            } else if native::clean_path(&dir) {
                for folder in children(&dir) {
                    if folder
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .starts_with("webcache")
                    {
                        add(
                            folder.join("Cache"),
                            "Epic 网页缓存",
                            "游戏",
                            1,
                            8,
                            "epicgameslauncher.exe",
                            Match::Cache,
                            false,
                            WEB,
                        )
                    }
                }
            }
        }
    }
    if let Some(roam) = env::var_os("APPDATA").map(PathBuf::from) {
        for (folder, name, exe, dev) in [
            ("Code", "VS Code", "code.exe", true),
            (
                "Code - Insiders",
                "VS Code Insiders",
                "code - insiders.exe",
                true,
            ),
            (
                "CodeBuddy CN",
                "CodeBuddy",
                "codebuddy.exe|codebuddy cn.exe|codebuddycn.exe",
                true,
            ),
            ("Trae CN", "Trae CN", "trae cn.exe|trae.exe", true),
            ("Trae", "Trae", "trae.exe", true),
            ("Cursor", "Cursor", "cursor.exe", true),
            ("Windsurf", "Windsurf", "windsurf.exe", true),
            ("Antigravity", "Antigravity", "antigravity.exe", true),
            ("VSCodium", "VSCodium", "vscodium.exe", true),
            ("Slack", "Slack", "slack.exe", false),
            ("discord", "Discord", "discord.exe", false),
            ("Microsoft/Teams", "Teams", "teams.exe|ms-teams.exe", false),
            ("Tencent/QQ", "QQ", "qq.exe", false),
            ("Tencent/WeMeet", "腾讯会议", "wemeetapp.exe", false),
            ("Feishu", "飞书", "feishu.exe", false),
            ("Notion", "Notion", "notion.exe", false),
            ("Obsidian", "Obsidian", "obsidian.exe", false),
        ] {
            let base = roam.join(folder);
            for p in [
                "Cache/Cache_Data",
                "Code Cache",
                "GPUCache",
                "DawnGraphiteCache",
                "DawnWebGPUCache",
            ] {
                add(
                    base.join(p),
                    &format!("{name} 应用缓存"),
                    "应用",
                    1,
                    12,
                    exe,
                    Match::Cache,
                    true,
                    APP,
                )
            }
            if dev {
                add(
                    base.join("CachedData"),
                    &format!("{name} 应用缓存"),
                    "应用",
                    1,
                    12,
                    exe,
                    Match::Cache,
                    true,
                    APP,
                );
                add(
                    base.join("CachedExtensionVSIXs"),
                    &format!("{name} 扩展安装包"),
                    "开发",
                    7,
                    1,
                    exe,
                    Match::Cache,
                    false,
                    INSTALL,
                );
            }
            if opt.deep {
                add(
                    base.join("logs"),
                    &format!("{name} 旧日志"),
                    "诊断",
                    14,
                    5,
                    exe,
                    Match::Logs,
                    false,
                    LOG,
                )
            }
        }
    }
    for d in &opt.disks {
        let root = PathBuf::from(format!("{d}\\"));
        add(
            root.clone(),
            "旧转储临时文件",
            "诊断",
            14,
            0,
            "",
            Match::RootDump,
            false,
            "仅匹配盘符根目录下 DUMP 加十六进制编号的旧 .tmp 文件，不处理系统转储栈。",
        );
        for path in ["Temp", "tmp", ".temp", "Windows/Temp"] {
            add(
                root.join(path),
                "磁盘临时文件",
                "系统",
                14,
                if opt.deep { 2 } else { 0 },
                "",
                Match::Temp,
                false,
                "限过期 .tmp 和 .temp 文件，不包含下载和个人文档。",
            );
            if opt.deep {
                add(
                    root.join(path),
                    "磁盘旧日志",
                    "诊断",
                    30,
                    1,
                    "",
                    Match::Logs,
                    false,
                    LOG,
                )
            }
        }
        for dir in [
            "",
            "Steam",
            "SteamLibrary",
            "Program Files (x86)/Steam",
            "Program Files/Steam",
            "Games/Steam",
        ] {
            let base = if dir.is_empty() {
                root.clone()
            } else {
                root.join(dir)
            };
            if !base.join("steamapps/libraryfolders.vdf").is_file()
                && !base.join("steam.exe").is_file()
                && !base.join("steamapps/libraryfolder.vdf").is_file()
            {
                continue;
            }
            let exe = "steam.exe|steamwebhelper.exe";
            add(
                base.join("appcache/httpcache"),
                "Steam 商店缓存",
                "游戏",
                7,
                8,
                exe,
                Match::Cache,
                false,
                WEB,
            );
            add(
                base.join("logs"),
                "Steam 旧日志",
                "游戏",
                14,
                2,
                exe,
                Match::SteamLog,
                false,
                LOG,
            );
            if opt.deep {
                add(
                    base.join("steamapps/shadercache"),
                    "Steam 着色器缓存",
                    "游戏",
                    14,
                    10,
                    exe,
                    Match::Cache,
                    false,
                    GPU,
                )
            }
        }
    }
    if opt.deep {
        for path in &opt.custom {
            let base = PathBuf::from(path);
            if safe_custom(&base) {
                add(
                    base.clone(),
                    "自定义临时文件",
                    "系统",
                    14,
                    4,
                    "",
                    Match::Temp,
                    false,
                    "来自自选目录，只处理 14 天前的 .tmp 和 .temp 文件。",
                );
                add(
                    base,
                    "自定义旧日志",
                    "诊断",
                    30,
                    4,
                    "",
                    Match::Logs,
                    false,
                    LOG,
                );
            }
        }
    }
    list
}
fn children(p: &Path) -> Vec<PathBuf> {
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|e| e.path())
        .collect()
}
pub fn on(p: &Path, d: &str) -> bool {
    p.to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
        .starts_with(&format!("{}\\", d.to_lowercase()))
}
fn safe_custom(p: &Path) -> bool {
    p.parent().is_some()
        && p.is_absolute()
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && !p.components().any(|c| {
            matches!(
                c.as_os_str().to_string_lossy().to_lowercase().as_str(),
                "windows"
                    | "windowsapps"
                    | "programdata"
                    | "$recycle.bin"
                    | "system volume information"
                    | "qingfengstudio"
                    | ".qingfeng-recovery"
                    | "winsxs"
            )
        })
}
fn accepts(m: Match, name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    match m {
        Match::Cache => true,
        Match::Temp => n.ends_with(".tmp") || n.ends_with(".temp"),
        Match::Dmp => n.ends_with(".dmp"),
        Match::Logs => n.ends_with(".log"),
        Match::SteamLog => n.ends_with("_log.txt") || n.ends_with("_log.previous.txt"),
        Match::RootDump => n
            .strip_prefix("dump")
            .and_then(|s| s.strip_suffix(".tmp"))
            .is_some_and(|x| {
                (4..=8).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_hexdigit())
            }),
    }
}
pub fn protected(p: &Path, list: &[String]) -> bool {
    let key = p.to_string_lossy().replace('/', "\\").to_lowercase();
    list.iter().any(|s| {
        let base = s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        key == base || key.starts_with(&(base + "\\"))
    })
}
#[derive(Serialize, Default)]
pub struct Findings {
    pub items: Vec<Entry>,
    pub skipped: BTreeMap<String, usize>,
    pub limited: bool,
}
// Work on one breadth-first layer at a time. A large Temp tree can use all
// workers, while tiny locations don't pay for a thread pool. File identity
// checks run separately, so the two worker groups never overlap.
struct Level<'a> {
    rule: &'a Rule,
    protect: &'a [String],
    descend: bool,
    cutoff: u64,
    busy: bool,
    stop: &'a AtomicBool,
}
#[derive(Default)]
struct Matches {
    dirs: Vec<PathBuf>,
    files: Vec<Entry>,
    limited: bool,
    denied: usize,
    protected: usize,
}
impl Level<'_> {
    fn read(&self, dir: &Path, hits: &mut Matches) {
        let Ok(iter) = fs::read_dir(dir) else {
            hits.denied += 1;
            return;
        };
        let rule = self.rule;
        for entry in iter.flatten() {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
                continue;
            }
            let modified = (meta.last_write_time() / 10_000_000).saturating_sub(11644473600);
            if meta.is_dir() {
                if !self.descend
                    || matches!(
                        entry
                            .file_name()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .as_str(),
                        "node_modules"
                            | ".git"
                            | "recovery"
                            | "backup"
                            | "installer"
                            | "downloads"
                            | ".qingfeng-recovery"
                            | "vault"
                    )
                {
                    continue;
                }
            } else if meta.file_attributes() & native::SKIP != 0
                || meta.file_size() == 0
                || modified > self.cutoff
                || (rule.pattern != Match::Cache
                    && !accepts(rule.pattern, &entry.file_name().to_string_lossy()))
            {
                continue;
            }
            let path = entry.path();
            if !self.protect.is_empty() && protected(&path, self.protect) {
                hits.protected += 1;
                continue;
            }
            if meta.is_dir() {
                hits.dirs.push(path);
                continue;
            }
            let Some(text) = path.to_str() else { continue };
            hits.files.push(Entry {
                path: text.replace('/', "\\"),
                label: rule.label.clone(),
                kind: rule.kind.to_owned(),
                size: meta.file_size(),
                mtime: modified,
                created: meta.creation_time(),
                modified: meta.last_write_time(),
                proc: rule.proc.clone(),
                routine: rule.routine,
                busy: self.busy,
                tip: rule.tip.into(),
                ..Default::default()
            });
            if hits.files.len() >= 100_000 {
                hits.limited = true;
                break;
            }
        }
    }
    fn read_batch(&self, dirs: &[PathBuf], workers: usize) -> Vec<Matches> {
        let block = dirs.len().div_ceil(workers).max(12);
        let scan = |slice: &[PathBuf]| {
            let mut hits = Matches::default();
            for dir in slice {
                if hits.limited || self.stop.load(Ordering::Relaxed) {
                    break;
                }
                self.read(dir, &mut hits);
            }
            hits
        };
        if dirs.len() <= block {
            return vec![scan(dirs)];
        }
        std::thread::scope(|scope| {
            let tasks: Vec<_> = dirs
                .chunks(block)
                .map(|chunk| scope.spawn(move || scan(chunk)))
                .collect();
            tasks.into_iter().map(|task| task.join().unwrap()).collect()
        })
    }
}
pub fn collect(
    opt: Options,
    stop: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Findings, String> {
    let plan = rules(&opt);
    let mut out = Findings::default();
    let mut seen = HashSet::new();
    let mut candidates = Vec::with_capacity(1024);
    let running = native::processes()?;
    let current = now();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    for (index, r) in plan.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err("扫描已取消".into());
        }
        if !r.base.is_dir() || !native::clean_path(&r.base) {
            continue;
        }
        *progress.lock().unwrap() = Progress {
            percent: index * 100 / plan.len(),
            text: r.label.clone(),
        };
        let mut dirs = vec![r.base.clone()];
        let mut level = Level {
            rule: r,
            protect: &opt.protect,
            cutoff: current.saturating_sub(opt.days.max(r.age) * 86400),
            busy: crate::busy(&r.proc, &running),
            stop,
            descend: false,
        };
        for depth in 0..=r.level {
            if dirs.is_empty() {
                break;
            }
            level.descend = depth < r.level;
            let mut next = Vec::new();
            for chunk in dirs.chunks(1024) {
                for hits in level.read_batch(chunk, workers) {
                    if stop.load(Ordering::Relaxed) {
                        return Err("扫描已取消".into());
                    }
                    next.extend(hits.dirs);
                    out.limited |= hits.limited;
                    if hits.denied != 0 {
                        *out.skipped.entry("无权读取".into()).or_default() += hits.denied;
                    }
                    if hits.protected != 0 {
                        *out.skipped.entry("路径保护".into()).or_default() += hits.protected;
                    }
                    for file in hits.files {
                        if !seen.insert(file.path.to_lowercase()) {
                            continue;
                        }
                        candidates.push(file);
                        if candidates.len() == 1024 {
                            verify_batch(&mut candidates, &mut out, stop)?;
                            if out.items.len() >= 100_000 {
                                return Ok(out);
                            }
                        }
                    }
                }
            }
            dirs = next;
        }
    }
    verify_batch(&mut candidates, &mut out, stop)?;
    Ok(out)
}

// Read-only identity checks are independent. Bound in-flight handles and
// merge results in rule order. The vault rechecks each handle before a move.
fn verify_batch(
    batch: &mut Vec<Entry>,
    out: &mut Findings,
    stop: &AtomicBool,
) -> Result<(), String> {
    if batch.is_empty() {
        return Ok(());
    }
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let mut ids = vec![None; batch.len()];
    let chunk = batch.len().div_ceil(workers).max(64);
    let check = |items: &[Entry], values: &mut [Option<(u64, u32)>]| {
        for (entry, value) in items.iter().zip(values) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            *value = native::fingerprint(Path::new(&entry.path));
        }
    };
    if batch.len() <= chunk {
        check(batch, &mut ids)
    } else {
        std::thread::scope(|scope| {
            for (items, values) in batch.chunks(chunk).zip(ids.chunks_mut(chunk)) {
                scope.spawn(move || check(items, values));
            }
        });
    }
    if stop.load(Ordering::Relaxed) {
        return Err("扫描已取消".into());
    }
    for (mut item, id) in batch.drain(..).zip(ids) {
        let Some((identity, serial)) = id else {
            *out.skipped.entry("占用或链接".into()).or_default() += 1;
            continue;
        };
        item.identity = identity;
        item.serial = serial;
        item.id = out.items.len() as u32;
        out.items.push(item);
        if out.items.len() >= 100_000 {
            out.limited = true;
            break;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert!(accepts(Match::RootDump, "DUMP21fe.tmp"));
        assert!(!accepts(Match::RootDump, "DumpStack.log.tmp"));
        assert!(!accepts(Match::Temp, "record.tmp.pdf"));
        assert!(!accepts(Match::SteamLog, "account.txt"))
    }
    #[test]
    fn scopes() {
        assert!(on(Path::new(r"D:\Temp\old.tmp"), "d:"));
        assert!(!on(Path::new(r"E:\doc"), "D:"));
        assert!(!safe_custom(Path::new(r"C:\Windows\System32")));
        assert!(!safe_custom(Path::new(r"D:\")));
        assert!(protected(Path::new(r"D:\Doc\a"), &["d:/DOC".into()]));
        assert!(!protected(Path::new(r"D:\Doc2\a"), &["d:/DOC".into()]))
    }
}
