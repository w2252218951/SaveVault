#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod scan;
#[cfg(test)]
mod tests;
mod vault;
mod windows_host;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, process::Command, thread, time::Duration};
use tauri::Emitter;
use vault::{
    nas::{Choice, Conflict},
    Game, Vault,
};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Action {
    Scan,
    List,
    #[serde(skip)]
    Tick,
    #[serde(skip)]
    Retry {
        id: i64,
    },
    Probe {
        folder: PathBuf,
    },
    Configure {
        id: i64,
        folder: PathBuf,
        program: String,
    },
    Disconnect {
        id: i64,
    },
    Sync {
        id: i64,
        launch: bool,
        choice: Option<Choice>,
    },
    Add {
        name: String,
        path: PathBuf,
    },
    Remove {
        id: i64,
    },
    Prefs {
        id: i64,
        favorite: bool,
        automatic: bool,
    },
    Backup {
        ids: Vec<i64>,
        note: String,
    },
    Restore {
        id: i64,
        version: i64,
    },
    Verify {
        id: i64,
        version: i64,
    },
    Export {
        id: i64,
        version: i64,
        base: PathBuf,
    },
    Reveal {
        id: Option<i64>,
        version: Option<i64>,
    },
}

#[derive(Serialize)]
struct Reply {
    games: Option<Vec<Game>>,
    root: PathBuf,
    message: String,
    selected: Option<i64>,
    conflict: Option<Conflict>,
    failed: bool,
}

impl Reply {
    fn sync(&mut self, vault: &Vault, id: i64, launch: bool, choice: Option<Choice>) -> Result<()> {
        match vault.synchronize(id, launch, choice) {
            Ok(result) => {
                self.message = result.message;
                self.conflict = result.conflict;
            }
            Err(e) => {
                self.failed = true;
                self.message = format!("{e:#}");
                vault.record_error(id, &self.message)?;
            }
        }
        Ok(())
    }
}

fn execute(action: Action, root: PathBuf) -> Result<Reply> {
    // Network I/O must not block exit backups for other games.
    fs::create_dir_all(&root)?;
    let _lock = match action {
        Action::Sync { .. }
        | Action::Retry { .. }
        | Action::Probe { .. }
        | Action::Configure { .. }
        | Action::List => None,
        _ => Some(
            vault::nas::exclusive(&root.join("vault.lock"))
                .context("有其他存档任务正在进行，请稍后再试")?,
        ),
    };
    let vault = Vault::open(&root)?;
    let _game_lock = match &action {
        Action::Sync { id, .. }
        | Action::Retry { id }
        | Action::Configure { id, .. }
        | Action::Disconnect { id }
        | Action::Restore { id, .. }
        | Action::Remove { id } => Some(vault.game_lock(*id)?),
        _ => None,
    };
    let mut reply = Reply {
        games: None,
        root,
        message: String::new(),
        selected: None,
        conflict: None,
        failed: false,
    };
    match action {
        Action::Scan => {
            let found = scan::discover()?;
            for source in &found {
                vault.register(source)?;
            }
            reply.message = format!("已识别 {} 个存档目录", found.len());
        }
        Action::List => (),
        Action::Tick => {
            if vault.automatic_sources()?.is_empty() {
                return Ok(reply);
            }
            let messages = vault.observe(&windows_host::running()?)?;
            if messages.is_empty() {
                return Ok(reply);
            }
            reply.message = messages.join("\n");
        }
        Action::Probe { folder } => {
            vault.test_folder(&folder)?;
            return Ok(reply);
        }
        Action::Configure {
            id,
            folder,
            program,
        } => {
            vault.configure(id, &folder, &program)?;
            reply.sync(&vault, id, false, None)?;
        }
        Action::Disconnect { id } => {
            vault.disconnect(id)?;
            reply.message = "已关闭此目录的同步，两端文件均保留".into();
        }
        Action::Sync { id, launch, choice } => reply.sync(&vault, id, launch, choice)?,
        Action::Retry { id } => {
            if !vault.due()?.contains(&id) {
                return Ok(reply);
            }
            reply.sync(&vault, id, false, None)?;
            reply.message = format!("{} · {}", vault.source(id)?.name, reply.message);
        }
        Action::Add { name, path } => {
            reply.selected = Some(vault.add(name, path)?);
            reply.message = "已定位存档目录".into();
        }
        Action::Remove { id } => vault.remove_custom(id)?,
        Action::Prefs {
            id,
            favorite,
            automatic,
        } => {
            vault.preferences(id, favorite, automatic)?;
            if !automatic && vault.binding(id)?.is_none() {
                vault.clear_session(id)?;
            }
        }
        Action::Backup { ids, note } => {
            ensure!(!ids.is_empty(), "请选择要备份的游戏");
            let mut failed = Vec::new();
            let mut done = 0;
            for id in ids {
                let source = vault.source(id)?;
                let Ok(_guard) = vault.game_lock(id) else {
                    failed.push(format!("{} 正在同步，请稍后重试", source.name));
                    continue;
                };
                match vault
                    .ensure_idle(id, &source)
                    .and_then(|_| vault.backup(id, &note, "manual"))
                {
                    Ok(_) => done += 1,
                    Err(e) => failed.push(format!("{} 备份失败，{e:#}", source.name)),
                }
            }
            reply.message = format!("已备份并校验 {done} 个存档目录");
            if !failed.is_empty() {
                reply.message.push_str(&format!("\n{}", failed.join("\n")));
            }
        }
        Action::Restore { id, version } => {
            let safety = vault.restore(id, version)?;
            vault.mark_local_change(id)?;
            reply.message = if safety.is_some() {
                "已恢复，恢复前的存档保存在版本历史中"
            } else {
                "已从备份恢复文件"
            }
            .into();
        }
        Action::Verify { id, version } => {
            vault.verify(id, version)?;
            reply.message = "SHA-256 校验通过，所有备份文件完整".into();
            return Ok(reply);
        }
        Action::Export { id, version, base } => {
            let folder = vault.export(id, version, &base)?;
            reply.message = format!("已导出到 {}", folder.display());
            return Ok(reply);
        }
        Action::Reveal { id, version } => {
            let path = match (id, version) {
                (Some(id), None) => vault.source(id)?.path,
                (_, Some(v)) => vault.folder(v).join("files"),
                _ => vault.root.join("backups"),
            };
            ensure!(path.is_dir(), "目录不存在或当前账户没有访问权限");
            Command::new("explorer.exe")
                .arg(dunce::canonicalize(path)?)
                .spawn()?;
            return Ok(reply);
        }
    }
    reply.games = Some(vault.list()?);
    Ok(reply)
}

#[tauri::command]
async fn perform(action: Action) -> Result<Reply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = dirs::data_local_dir()
            .ok_or("找不到本地数据目录")?
            .join("SaveVault");
        execute(action, root).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn choose_folder() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(windows_host::choose_folder)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn artwork(app: u32, hero: bool) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || scan::artwork(app, hero))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn inventory(id: i64) -> Result<Vec<(PathBuf, u64, u64)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = dirs::data_local_dir()
            .ok_or("找不到本地数据目录")?
            .join("SaveVault");
        Vault::open(&root)
            .and_then(|vault| vault.source(id))
            .and_then(|s| vault::inventory(&s.path))
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn license() -> &'static str {
    include_str!("../LUDUSAVI-LICENSE.txt")
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let root = dirs::data_local_dir()
                .context("找不到本地数据目录")?
                .join("SaveVault");
            for network in [false, true] {
                let root = root.clone();
                let handle = app.handle().clone();
                thread::spawn(move || loop {
                    thread::sleep(Duration::from_secs(3));
                    let send = |action| {
                        if let Ok(reply) = execute(action, root.clone()) {
                            if !reply.message.is_empty() {
                                let _ = handle.emit("vault-update", &reply);
                            }
                        }
                    };
                    if network {
                        if let Ok(ids) = Vault::open(&root).and_then(|v| v.due()) {
                            for id in ids {
                                send(Action::Retry { id });
                            }
                        }
                    } else {
                        send(Action::Tick);
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            perform,
            choose_folder,
            artwork,
            inventory,
            license
        ])
        .run(tauri::generate_context!())
        .expect("启动失败");
}
