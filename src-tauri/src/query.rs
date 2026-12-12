use crate::{
    apps, native, now,
    store::{connection, Result},
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Args {
    pub disks: Vec<String>,
    pub disk: String,
    pub mode: String,
    pub protect: Vec<String>,
    pub chat: Vec<String>,
    pub manual: Vec<String>,
    pub folder: i64,
    pub identity: String,
    pub serial: Option<u32>,
    pub days: i64,
    pub page: usize,
    pub min: u64,
    pub term: String,
    pub messenger: String,
    pub kind: String,
    pub app: String,
    pub order: String,
    pub ids: Vec<String>,
    pub token: String,
    pub target: String,
    pub immediate: bool,
    pub confirm: bool,
    pub rename: bool,
    pub path: String,
}
#[derive(Clone, Serialize)]
pub struct Candidate {
    pub uid: String,
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub kind: String,
    pub app: String,
    pub chat: String,
    pub reason: String,
    #[serde(skip)]
    pub fid: u64,
    #[serde(skip)]
    pub serial: u32,
}
#[derive(Default)]
pub struct Session {
    pub lookup: crate::lookup::Cache,
    pub files: Mutex<HashMap<String, Candidate>>,
    pub protect: Mutex<Vec<String>>,
    pub chat: Mutex<Vec<String>>,
    pub groups: Mutex<Vec<Vec<String>>>,
    pub folders: Mutex<HashSet<String>>,
    pub plans: Mutex<Option<crate::manage::Plan>>,
    pub result: Mutex<Vec<Vec<Candidate>>>,
}
pub fn personal(p: &Path, app: &str, chat: &str) -> String {
    let k = apps::key(p);
    let kind = apps::kind(&k);
    if !p.is_absolute()
        || k.contains("\\..\\")
        || k.contains("\\.\\")
        || k.get(2..).is_none_or(|s| s.contains(':'))
        || k.split('\\').any(|s| {
            matches!(
                s,
                "windows"
                    | "program files"
                    | "program files (x86)"
                    | "windowsapps"
                    | "programdata"
                    | "recovery"
                    | "system volume information"
                    | "qingfengstudio"
                    | ".qingfeng-recovery"
                    | "$recycle.bin"
                    | ".git"
                    | "node_modules"
                    | "boot"
                    | "efi"
                    | "steamapps"
                    | "epic games"
                    | "xboxgames"
                    | "games"
                    | "drivers"
                    | "config"
                    | "db_storage"
                    | "database"
                    | "nt_db"
                    | "auth"
            )
        })
    {
        return "系统或程序目录".into();
    }
    if !matches!(kind, "图片" | "视频" | "音频" | "文档" | "压缩包") && !k.ends_with(".iso")
    {
        return "仅供查看".into();
    }
    if !chat.is_empty() {
        return String::new();
    }
    if !app.is_empty()
        || k.split('\\').any(|part| {
            matches!(
                part,
                "appdata"
                    | "wechat files"
                    | "weixin files"
                    | "xwechat_files"
                    | "tencent files"
                    | "qqnt"
                    | "qqdownloads"
                    | "steam"
                    | "wechat"
                    | "qq"
            )
        })
    {
        return "应用内文件".into();
    }
    String::new()
}
pub fn folder_reason(path: &Path, app: &str) -> String {
    let Some(parent) = path.parent() else {
        return "不能移动整个磁盘".into();
    };
    for name in ["USERPROFILE", "PUBLIC", "LOCALAPPDATA", "APPDATA"] {
        if let Some(home) = std::env::var_os(name) {
            let home = Path::new(&home);
            if home.starts_with(path) || home == parent {
                return "请进入后选择子文件夹".into();
            }
        }
    }
    personal(&path.join("check.jpg"), app, "")
}

fn folder(db: &Connection, id: i64) -> Result<Value> {
    let row = db.query_row(
        "SELECT path,parent,bytes,used,n,own,app,ref FROM dirs WHERE id=?",
        [id],
        |r| {
            let path = r.get::<_, String>(0)?;
            let app = r.get::<_, String>(6)?;
            Ok(json!({
                "id": id, "identity": r.get::<_, i64>(7)?.to_string(),
                "reason": folder_reason(Path::new(&path), &app),
                "path": path, "parent": r.get::<_, Option<i64>>(1)?,
                "size": r.get::<_, i64>(2)?, "used": r.get::<_, i64>(3)?,
                "count": r.get::<_, i64>(4)?, "own": r.get::<_, i64>(5)?,
                "app": app
            }))
        },
    )?;
    Ok(row)
}

#[cfg(test)]
#[test]
fn known_special_folders_are_disabled_in_the_map() {
    let profile = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    for p in [
        profile.parent().unwrap(),
        &profile,
        &profile.join("Documents"),
        Path::new(r"C:\Windows"),
    ] {
        assert!(!folder_reason(p, "").is_empty());
    }
    assert!(folder_reason(&profile.join("Documents").join("旅行"), "").is_empty());
}

pub fn tree(a: &Args, s: &Session) -> Result<Value> {
    let db = connection(&a.disk)?;
    if a.serial
        .is_some_and(|v| v != crate::volume::serial(&a.disk))
    {
        return Err("磁盘已更换".into());
    }
    db.execute_batch("BEGIN DEFERRED")?;
    let mut id = if a.folder == 0 {
        db.query_row("SELECT id FROM dirs WHERE parent IS NULL", [], |r| r.get(0))?
    } else {
        a.folder
    };
    let mut current = folder(&db, id)?;
    if !a.identity.is_empty() && current["identity"] != a.identity {
        return Err("此目录已变化，请返回上一级".into());
    }
    let own_size: i64 = db.query_row(
        "SELECT ifnull(sum(sz),0) FROM files WHERE dir=?",
        [id],
        |r| r.get(0),
    )?;
    current["ownSize"] = json!(own_size);
    let order = if a.order == "logical" {
        "bytes"
    } else {
        "used"
    };
    let mut stmt = db.prepare(&format!(
        "SELECT id FROM dirs WHERE parent=? ORDER BY {order} DESC,path LIMIT 100 OFFSET ?"
    ))?;
    let mut items = Vec::new();
    for child in stmt.query_map(params![id, a.page * 100], |r| r.get::<_, i64>(0))? {
        items.push(folder(&db, child?)?)
    }
    let count: i64 = db.query_row("SELECT count(*) FROM dirs WHERE parent=?", [id], |r| {
        r.get(0)
    })?;
    let mut crumbs = Vec::new();
    while id > 0 && crumbs.len() < 512 {
        let f = folder(&db, id)?;
        id = f["parent"].as_i64().unwrap_or(0);
        crumbs.push(f)
    }
    crumbs.reverse();
    let mut opened = s.folders.lock().unwrap();
    for row in items.iter().chain(crumbs.iter()) {
        if let Some(p) = row["path"].as_str() {
            opened.insert(p.to_string());
        }
    }
    let mut list = db.prepare(if a.order == "logical" {
        "SELECT name,sz,used FROM files WHERE dir=? ORDER BY sz DESC LIMIT 20"
    } else {
        "SELECT name,sz,used FROM files WHERE dir=? ORDER BY used DESC LIMIT 20"
    })?;
    let leaves=list.query_map([a.folder.max(current["id"].as_i64().unwrap())],|r|Ok(json!({"name":r.get::<_,String>(0)?,"size":r.get::<_,i64>(1)?,"used":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"order":a.order,"current":current,"crumbs":crumbs,"items":items,"count":count,"leaves":leaves}),
    )
}
pub fn breakdown(a: &Args, s: &Session) -> Result<Value> {
    let db = connection(&a.disk)?;
    let mut rows = Vec::new();
    if a.mode == "apps" {
        let mut q=db.prepare("SELECT app,sum(own),max(source),min(path),count(*) FROM dirs WHERE app<>'' GROUP BY app ORDER BY 2 DESC")?;
        for item in q.query_map([],|r|Ok(json!({"name":r.get::<_,String>(0)?,"used":r.get::<_,u64>(1)?,"source":r.get::<_,String>(2)?,"path":r.get::<_,String>(3)?,"count":r.get::<_,u64>(4)?})))?{
     let row=item?;
     s.folders.lock().unwrap().insert(row["path"].as_str().unwrap().to_owned());rows.push(row)
   }
    } else {
        let sql = if a.app.is_empty() {
            "SELECT kind,used,sz,n FROM totals WHERE ?1='' AND n>0 ORDER BY 2 DESC"
        } else {
            "SELECT CASE WHEN lower(path) LIKE '%cache%' THEN '缓存目录' WHEN lower(path) LIKE '%download%' THEN '下载内容' WHEN lower(path) LIKE '%log%' THEN '日志目录' WHEN lower(path) LIKE '%appdata%' THEN '用户数据' WHEN lower(path) LIKE '%program files%' OR lower(path) LIKE '%steamapps%' THEN '安装目录' ELSE '其他占用' END,sum(own),sum(own),count(*) FROM dirs WHERE app=?1 GROUP BY 1 ORDER BY 2 DESC"
        };
        let mut q = db.prepare(sql)?;
        for item in q.query_map([&a.app],|r|Ok(json!({"name":r.get::<_,String>(0)?,"used":r.get::<_,u64>(1)?,"size":r.get::<_,u64>(2)?,"count":r.get::<_,u64>(3)?})))?{rows.push(item?)}
    }
    Ok(Value::Array(rows))
}
pub fn history(a: &Args) -> Result<Value> {
    let db = connection(&a.disk)?;
    let day = crate::store::local_day(now() as i64);
    let last: i64 = db.query_row("SELECT ifnull(max(day),0) FROM daily", [], |r| r.get(0))?;
    let prev: i64 = db.query_row(
        "SELECT ifnull(min(day),0) FROM daily WHERE day>=? AND day<?",
        params![(day - a.days.clamp(1, 30)).max(day - 29), last],
        |r| r.get(0),
    )?;
    let mut q = db.prepare(
        "SELECT day,bytes,at FROM daily WHERE kind='目录' AND label=? AND day>=? ORDER BY day",
    )?;
    let series = q
        .query_map(params![format!("{}\\", a.disk), day - 29], |r| {
            Ok(json!({"day":r.get::<_,i64>(0)?,"bytes":r.get::<_,i64>(1)?,"at":r.get::<_,i64>(2)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut q=db.prepare("SELECT kind,label,sum(CASE WHEN day=?1 THEN bytes ELSE -bytes END) delta FROM daily WHERE day IN(?1,?2) AND label!=?3 GROUP BY kind,label HAVING delta!=0 ORDER BY delta DESC LIMIT 100")?;
    let rows = if prev == 0 {
        vec![]
    } else {
        q.query_map(params![last,prev,format!("{}\\",a.disk)],|r|Ok(json!({"kind":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"delta":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?
    };
    Ok(json!({"series":series,"rows":rows,"days":last-prev}))
}
pub fn candidates(a: &Args, s: &Session, duplicates: bool) -> Result<Vec<Candidate>> {
    let mut out = Vec::new();
    let protect = s.protect.lock().unwrap().clone();
    let term = a.term.trim().to_lowercase();
    let mut used = HashSet::new();
    for disk in &a.disks {
        if !crate::store::exists(disk) {
            continue;
        }
        let serial = crate::volume::serial(disk);
        let db = connection(disk)?;
        let chat = if a.mode == "chat" {
            " AND chat!=''"
        } else {
            ""
        };
        let chat_idx = if a.mode == "chat" {
            "INDEXED BY chats"
        } else {
            ""
        };
        let mut stmt=db.prepare(&format!("SELECT d.path,f.name,f.sz,f.mt,f.fid,f.kind,d.app,f.chat FROM files f {chat_idx} JOIN dirs d ON d.id=f.dir WHERE f.sz>=? {chat} ORDER BY sz DESC"))?;
        let mut rows = stmt.query([a.min.max(1)])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(5)?;
            let app: String = r.get(6)?;
            if (!a.kind.is_empty() && kind != a.kind) || (!a.app.is_empty() && app != a.app) {
                continue;
            }
            let path = Path::new(&r.get::<_, String>(0)?).join(r.get::<_, String>(1)?);
            let Some(text) = path.to_str() else { continue };
            if (!term.is_empty() && !text.to_lowercase().contains(&term))
                || (!protect.is_empty() && crate::scan::protected(&path, &protect))
            {
                continue;
            }
            let fid = r.get::<_, i64>(4)? as u64;
            let chat: String = r.get(7)?;
            if a.mode == "chat" && !a.messenger.is_empty() && a.messenger != chat {
                continue;
            }
            let reason = personal(&path, &app, &chat);
            if duplicates && (!reason.is_empty() || !chat.is_empty() || !used.insert((serial, fid)))
            {
                continue;
            }
            let mtime = r.get::<_, i64>(3)?.max(0) as u64;
            let size = r.get(2)?;
            let uid = blake3::hash(format!("{serial}/{fid}/{mtime}/{size}/{text}").as_bytes())
                .to_hex()[..32]
                .to_string();
            out.push(Candidate {
                uid,
                path: text.into(),
                size,
                mtime,
                kind,
                app,
                reason,
                chat,
                fid,
                serial,
            });
        }
    }
    if a.mode != "large" || duplicates {
        filter_and_sort(a, &mut out);
    }
    Ok(out)
}
pub(crate) fn filter_and_sort(a: &Args, out: &mut Vec<Candidate>) {
    out.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    if a.order == "new" {
        out.sort_by_key(|r| std::cmp::Reverse(r.mtime))
    }
    if a.order == "old" {
        out.sort_by_key(|r| r.mtime)
    }
    if a.days > 0 {
        out.retain(|f| f.mtime >= now().saturating_sub(86400 * a.days as u64))
    }
}
pub fn page(a: &Args, s: &Session) -> Result<Value> {
    let (mut rows, sources) = if a.mode == "large" {
        crate::lookup::large_files(a, s)?
    } else {
        (candidates(a, s, false)?, Value::Null)
    };
    if a.mode == "chat" {
        rows.retain(|f| {
            !matches!(f.kind.as_str(), "其他" | "程序组件" | "日志与临时文件")
                || f.path.to_lowercase().contains("\\cache\\")
        });
    }
    let count = rows.len();
    let bytes = rows.iter().map(|f| f.size).sum::<u64>();
    let list: Vec<_> = rows
        .into_iter()
        .skip(a.page.saturating_mul(50))
        .take(50)
        .collect();
    let mut files = s.files.lock().unwrap();
    for f in &list {
        files.insert(f.uid.clone(), f.clone());
    }
    Ok(json!({"items":list,"count":count,"bytes":bytes,"sources":sources}))
}
pub fn reveal(s: &Session, p: &str) -> Result<()> {
    if !s.folders.lock().unwrap().contains(p)
        && !s.files.lock().unwrap().values().any(|f| f.path == p)
    {
        return Err("请先刷新结果".into());
    }
    let path = Path::new(p);
    if !native::clean_path(path) {
        return Err("位置已变化".into());
    }
    std::process::Command::new("explorer.exe")
        .arg(if path.is_dir() {
            p.to_owned()
        } else {
            format!("/select,{p}")
        })
        .spawn()?;
    Ok(())
}
