use std::{
    collections::HashMap,
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};
use winreg::{enums::*, RegKey};
static RULES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let pairs: Vec<(String, String)> =
        serde_json::from_str(include_str!("../apps.json").trim_start_matches('\u{feff}'))
            .expect("software rules");
    pairs
        .into_iter()
        .flat_map(|(label, names)| {
            names
                .split('|')
                .map(|n| (n.to_lowercase(), label.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
});
pub fn key(p: &Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
pub fn under(p: &str, base: &str) -> bool {
    p == base || p.strip_prefix(base).is_some_and(|s| s.starts_with('\\'))
}
pub type Roots = HashMap<String, (String, String)>;
fn add(roots: &mut Roots, p: &Path, name: &str, source: &str) {
    if !p.is_absolute() || p.parent().is_none() || name.trim().is_empty() || !p.is_dir() {
        return;
    }
    let k = key(p);
    if k.len() < 5
        || k.starts_with("\\\\")
        || k.contains("\\windows\\")
        || [
            "windows",
            "program files",
            "program files (x86)",
            "users",
            "programdata",
            "downloads",
            "desktop",
            "documents",
            "appdata",
            "local",
            "roaming",
            "games",
        ]
        .contains(&&k[3..])
        || k.ends_with("\\desktop")
        || k.ends_with("\\downloads")
        || k.ends_with("\\documents")
    {
        return;
    }
    roots
        .entry(k)
        .or_insert((name.trim().to_string(), source.into()));
}
pub fn discover() -> Roots {
    let mut roots = Roots::new();
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            if let Ok(base) = RegKey::predef(hive).open_subkey_with_flags(
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_READ | view,
            ) {
                for key in base.enum_keys().flatten() {
                    let Ok(r) = base.open_subkey(&key) else {
                        continue;
                    };
                    let Ok(name) = r.get_value::<String, _>("DisplayName") else {
                        continue;
                    };
                    if let Ok(folder) = r.get_value::<String, _>("InstallLocation") {
                        add(
                            &mut roots,
                            Path::new(folder.trim_matches('"')),
                            &name,
                            "安装记录",
                        )
                    }
                    if let Ok(icon) = r.get_value::<String, _>("DisplayIcon") {
                        let p = Path::new(icon.split(',').next().unwrap_or("").trim_matches('"'));
                        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                            && p.is_file()
                        {
                            if let Some(dir) = p.parent() {
                                add(&mut roots, dir, &name, "程序位置")
                            }
                        }
                    }
                }
            }
        }
    }
    // Read shortcut targets and running program locations, never launch them.
    let script = r#"[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$ErrorActionPreference='SilentlyContinue'
$w=New-Object -ComObject WScript.Shell
foreach($d in 'DesktopDirectory','CommonDesktopDirectory','Programs','CommonPrograms'){
 $path=[Environment]::GetFolderPath($d)
 if($path){Get-ChildItem -LiteralPath $path -Filter '*.lnk' -File -Recurse |ForEach-Object {$t=$w.CreateShortcut($_.FullName).TargetPath;if($t -match '^[A-Za-z]:\\.+\.exe$'){"L|$($_.BaseName)|$t"}}}
}
Get-Process|Where-Object Path|ForEach-Object {"P|$($_.Name)|$($_.Path)"}"#;
    if let Ok(output) = Command::new(
        PathBuf::from(env::var_os("SystemRoot").unwrap_or_default())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    )
    .args(["-NoProfile", "-NonInteractive", "-Command", script])
    .creation_flags(0x08000000)
    .output()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut fields = line.split('|');
            if let (Some(src), Some(name), Some(target)) =
                (fields.next(), fields.next(), fields.next())
            {
                let p = Path::new(target);
                if let Some(dir) = p.parent() {
                    if p.is_file() && !name.to_lowercase().contains("uninstall") {
                        add(
                            &mut roots,
                            dir,
                            name,
                            if src == "L" {
                                "快捷方式"
                            } else {
                                "运行程序"
                            },
                        )
                    }
                }
            }
        }
    }
    let mut libs = Vec::new();
    for disk in crate::native::drives() {
        for part in [
            "",
            "Steam",
            "Program Files (x86)/Steam",
            "SteamLibrary",
            "Games/Steam",
        ] {
            let root = PathBuf::from(format!("{}\\", disk.id)).join(part);
            let list = root.join("steamapps/libraryfolders.vdf");
            if list.is_file() || root.join("steamapps/common").is_dir() {
                libs.push(root.clone());
                if let Ok(text) = fs::read_to_string(list) {
                    for line in text.lines().filter(|l| l.trim().starts_with("\"path\"")) {
                        if let Some(p) = line.split('"').nth(3) {
                            libs.push(PathBuf::from(p.replace("\\\\", "\\")))
                        }
                    }
                }
            }
        }
    }
    for root in libs {
        let common = root.join("steamapps/common");
        if common.is_absolute() && !common.starts_with(r"\\") {
            for d in fs::read_dir(common).into_iter().flatten().flatten() {
                add(
                    &mut roots,
                    &d.path(),
                    &d.file_name().to_string_lossy(),
                    "Steam 游戏库",
                )
            }
        }
    }
    if let Some(data) = env::var_os("PROGRAMDATA") {
        for m in fs::read_dir(PathBuf::from(data).join("Epic/EpicGamesLauncher/Data/Manifests"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if m.path().extension().is_some_and(|s| s == "item") {
                if let Some(v) = fs::read(m.path())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                {
                    if let (Some(n), Some(p)) =
                        (v["DisplayName"].as_str(), v["InstallLocation"].as_str())
                    {
                        add(&mut roots, Path::new(p), n, "Epic 游戏库")
                    }
                }
            }
        }
    }
    roots
}
pub fn identify<'a>(roots: &'a Roots, p: &Path, inherited: &'a str) -> (String, String) {
    if let Some(found) = roots.get(&key(p)) {
        return found.clone();
    }
    if inherited.is_empty() || inherited == "微软" {
        if let Some(app) = p
            .file_name()
            .and_then(|n| RULES.get(&n.to_string_lossy().to_lowercase()))
        {
            return (app.clone(), "目录特征".into());
        }
    }
    (inherited.into(), String::new())
}
pub fn kind(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "ts" | "wmv" | "m4v" | "flv" | "m2ts" => "视频",
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tiff" | "webp" | "heic" | "psd" | "svg"
        | "raw" => "图片",
        "mp3" | "aac" | "wav" | "flac" | "ogg" | "m4a" => "音频",
        "pdf" | "doc" | "docx" | "ppt" | "pptx" | "xls" | "xlsx" | "txt" | "csv" | "md"
        | "epub" => "文档",
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" => "压缩包",
        "iso" | "msi" | "exe" | "apk" | "vhdx" | "vhd" | "vmdk" => "安装包与镜像",
        "pak" | "vpk" | "ucas" | "rpf" | "unity3d" => "游戏资源",
        "dll" | "sys" | "lib" | "pdb" | "bin" => "程序组件",
        "tmp" | "temp" | "log" | "dmp" => "日志与临时文件",
        _ => "其他",
    }
}
pub fn chat(path: &str, custom: &[String]) -> Option<&'static str> {
    let s = path.to_lowercase();
    let flag = custom.iter().any(|x| under(&s, &key(Path::new(x))));
    let contains = |parts: &[&str]| parts.iter().any(|k| s.contains(k));
    let wx = contains(&["\\xwechat_files\\", "\\wechat files\\", "\\weixin files\\"]);
    let qq = contains(&["\\tencent files\\", "\\qqnt\\", "\\qqdownloads\\"]);
    if !flag && !wx && !qq {
        return None;
    }
    if contains(&[
        "\\database\\",
        "\\db_storage\\",
        "\\config\\",
        "\\nt_db\\",
        "\\account\\",
        "\\auth\\",
    ]) {
        return None;
    }
    if !flag
        && !contains(&[
            "\\filestorage\\",
            "\\msg\\file\\",
            "\\msg\\attach\\",
            "\\msg\\video\\",
            "\\msg\\image\\",
            "\\filerecv\\",
            "\\image\\",
            "\\video\\",
            "\\qqdownloads\\",
            "\\nt_data\\pic\\",
            "\\nt_data\\file\\",
            "\\nt_data\\video\\",
            "\\emoji\\",
            "\\cache\\",
        ])
    {
        return None;
    }
    Some(if wx {
        "微信"
    } else if qq {
        "QQ"
    } else {
        "自选附件"
    })
}
