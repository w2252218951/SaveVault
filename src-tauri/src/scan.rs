use crate::{vault::inspect, windows_host};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use walkdir::WalkDir;

type Rule = (String, u32, String, String);
static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let mut all: Vec<Rule> =
        serde_json::from_str(include_str!("../rules.json")).expect("内置目录规则格式异常");
    all.push((
        "Final Fantasy Resonance".into(),
        3259780,
        "<winLocalAppData>/Packages/39EA002F.FFE_n746a19ndrrjg/SystemAppData/wgs".into(),
        "FFRS.exe".into(),
    ));
    all.push((
        "Wandering Sword".into(),
        1876890,
        "<winLocalAppData>/Wandering_Sword/Saved/<storeUserId>/SaveGames".into(),
        "JH.exe".into(),
    ));
    all
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    pub name: String,
    pub app: u32,
    pub kind: String,
    pub owner: String,
    pub exe: String,
}

impl Source {
    pub fn key(&self) -> String {
        self.path.to_string_lossy().to_lowercase()
    }
    pub fn read_only(&self) -> bool {
        matches!(self.kind.as_str(), "other" | "xbox")
    }
}

pub fn profile_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn directories(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|d| d.path())
        .collect()
}

fn resolve(root: &Path, suffix: &str) -> Vec<PathBuf> {
    if let Some((before, after)) = suffix.split_once("<storeUserId>") {
        directories(&root.join(before))
            .into_iter()
            .map(|dir| dir.join(after.trim_start_matches('/')))
            .filter(|p| p.is_dir())
            .collect()
    } else {
        let dir = root.join(suffix);
        if dir.is_dir() {
            vec![dir]
        } else {
            vec![]
        }
    }
}

fn steam_installs(steam: &Path) -> HashMap<u32, PathBuf> {
    let mut installs = HashMap::new();
    for library in windows_host::steam_libraries(steam) {
        let apps = library.join("steamapps");
        for file in fs::read_dir(&apps).into_iter().flatten().flatten() {
            let name = file.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_prefix("appmanifest_"))
                .and_then(|n| n.strip_suffix(".acf"))
                .and_then(|id| id.parse().ok())
            else {
                continue;
            };
            let Ok(meta) = fs::read_to_string(file.path()) else {
                continue;
            };
            if let Some(dir) = meta
                .lines()
                .find(|l| l.trim().starts_with("\"installdir\""))
                .and_then(|l| l.split('"').nth(3))
            {
                if !dir.contains(['/', '\\', ':']) && !dir.starts_with('.') {
                    installs.insert(id, apps.join("common").join(dir));
                }
            }
        }
    }
    installs
}

// Only probe known game roots. A directory containing a Steam marker alone is not a save.
pub fn discover() -> Result<Vec<Source>> {
    let home = dirs::home_dir().context("找不到 Windows 用户目录")?;
    let steam = windows_host::steam();
    let installed = steam.as_deref().map(steam_installs).unwrap_or_default();
    let mut roots = HashMap::from([
        ("<home>", home.clone()),
        (
            "<winLocalAppData>",
            dirs::data_local_dir().context("找不到 Local 目录")?,
        ),
        (
            "<winAppData>",
            dirs::data_dir().context("找不到 Roaming 目录")?,
        ),
        (
            "<winDocuments>",
            dirs::document_dir().unwrap_or_else(|| home.join("Documents")),
        ),
    ]);
    if let Some(dir) = steam {
        roots.insert("<root>", dir);
    }
    let owner = profile_name(&home);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut children = HashMap::<PathBuf, HashSet<String>>::new();
    let mut consider = |mut source: Source| {
        let Ok(path) = dunce::canonicalize(&source.path) else {
            return;
        };
        source.path = path;
        if seen.contains(&source.key()) {
            return;
        }
        if source.app == 374320 && !source.path.join("DS30000.sl2").is_file() {
            return;
        }
        if source.app == 1245620 && !source.path.join("ER0000.sl2").is_file() {
            return;
        }
        if source.app == 814380 && !source.path.join("S0000.sl2").is_file() {
            return;
        }
        if let Ok(info) = inspect(&source.path) {
            if info.count > 0 && info.bytes > 0 && info.has_data {
                seen.insert(source.key());
                out.push(source);
            }
        }
    };
    for (name, app, rule, exe) in RULES.iter() {
        let Some((prefix, tail)) = rule.split_once('/') else {
            continue;
        };
        let Some(root) = (if prefix == "<base>" {
            installed.get(app)
        } else {
            roots.get(prefix)
        }) else {
            continue;
        };
        // Index common parents once instead of issuing thousands of filesystem requests.
        let (parent, rest) = if let Some(rest) = tail.strip_prefix("AppData/LocalLow/") {
            (root.join("AppData/LocalLow"), rest)
        } else if let Some(rest) = tail.strip_prefix("My Games/") {
            (root.join("My Games"), rest)
        } else if let Some(rest) = tail.strip_prefix("Packages/") {
            (root.join("Packages"), rest)
        } else {
            (root.clone(), tail)
        };
        let first = rest.split('/').next().unwrap_or_default();
        if first != "<storeUserId>"
            && !children
                .entry(parent.clone())
                .or_insert_with(|| {
                    directories(&parent)
                        .iter()
                        .map(|p| profile_name(p).to_lowercase())
                        .collect()
                })
                .contains(&first.to_lowercase())
        {
            continue;
        }
        for path in resolve(&parent, rest) {
            let kind = if tail.contains("/wgs") {
                "xbox"
            } else if matches!(prefix, "<base>" | "<root>") || tail.contains("/Steam/") {
                "steam"
            } else {
                "local"
            };
            let exe = if *app == 1245620 {
                "eldenring.exe"
            } else {
                exe
            };
            consider(Source {
                path,
                name: name.clone(),
                app: *app,
                kind: kind.into(),
                owner: owner.clone(),
                exe: exe.to_string(),
            });
        }
    }
    // For DS3 the save directory can survive a switch of Windows accounts.
    if let Some(profiles) = home.parent() {
        for profile in directories(profiles) {
            if profile == home {
                continue;
            }
            for path in directories(&profile.join("AppData/Roaming/DarkSoulsIII")) {
                consider(Source {
                    path,
                    name: "Dark Souls III".into(),
                    app: 374320,
                    kind: "other".into(),
                    owner: profile_name(&profile),
                    exe: "DarkSoulsIII.exe".into(),
                });
            }
        }
    }
    Ok(out)
}

pub fn artwork(app: u32, hero: bool) -> Option<String> {
    if app == 0 {
        return None;
    }
    let folder = windows_host::steam()?
        .join("appcache/librarycache")
        .join(app.to_string());
    let files = WalkDir::new(folder).max_depth(2).into_iter().flatten();
    let art = files
        .filter(|e| e.file_type().is_file())
        .filter_map(|f| {
            let rank = match f.file_name().to_str()? {
                "library_hero.jpg" if hero => 0,
                "library_header_schinese.jpg" => 1,
                "library_header.jpg" | "header.jpg" => 2,
                "library_hero.jpg" => 3,
                _ => return None,
            };
            Some((rank, f))
        })
        .min_by_key(|(rank, _)| *rank)?
        .1;
    if art.metadata().ok()?.len() > 3_000_000 {
        return None;
    }
    let bytes = fs::read(art.path()).ok()?;
    Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes)))
}
