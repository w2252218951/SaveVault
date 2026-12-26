use super::*;
use rusqlite::OptionalExtension;
use std::{env, os::windows::fs::OpenOptionsExt, process::Command};

#[cfg(test)]
mod tests;

#[derive(Serialize)]
pub struct Binding {
    pub folder: PathBuf,
    pub program: String,
    pub checked: Option<i64>,
    pub status: String,
    pub message: String,
    #[serde(skip)]
    baseline: Option<String>,
    #[serde(skip)]
    channel: String,
}

impl Binding {
    pub fn process(&self) -> Result<String> {
        Ok(Path::new(&self.program)
            .file_name()
            .context("请指定游戏进程")?
            .to_string_lossy()
            .to_lowercase())
    }

    fn launch(&self, source: &Source) -> Result<()> {
        let path = Path::new(&self.program);
        if path.is_absolute() {
            Command::new(path)
                .current_dir(path.parent().context("无效的程序目录")?)
                .spawn()
                .context("游戏程序启动失败")?;
        } else {
            ensure!(source.app != 0, "请指定游戏程序完整路径");
            let steam = windows_host::steam().context("未找到 Steam 客户端")?;
            Command::new(steam.join("steam.exe"))
                .arg(format!("steam://run/{}", source.app))
                .spawn()
                .context("Steam 启动失败")?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Local,
    Nas,
}

#[derive(Deserialize)]
pub struct Choice {
    pub take: Side,
    pub local: String,
    pub remote: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Summary {
    pub hash: String,
    pub device: String,
    pub info: Stats,
}

#[derive(Serialize, Debug)]
pub struct Conflict {
    pub id: i64,
    pub local: Summary,
    pub remote: Summary,
    pub launch: bool,
}

pub struct Outcome {
    pub message: String,
    pub conflict: Option<Conflict>,
}

struct Snapshot {
    summary: Summary,
    entries: Vec<Entry>,
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// A Windows profile name or a drive letter is not portable. Keep the relative
// save path, including Steam's userdata account or a game's own account folder.
pub fn channel(s: &Source) -> String {
    let path = s.key().replace('/', r"\");
    let suffix = if s.kind == "manual" {
        s.name.trim().to_lowercase()
    } else {
        [
            r"\steamapps\common\",
            r"\userdata\",
            r"\appdata\",
            r"\documents\",
        ]
        .iter()
        .find_map(|mark| path.rfind(mark).map(|pos| &path[pos..]))
        .unwrap_or_else(|| {
            path.rsplit_once('\\')
                .map_or(path.as_str(), |(_, last)| last)
        })
        .to_owned()
    };
    let key = hash(suffix.as_bytes());
    format!("{}-{}-{}", s.app, s.kind, &key[..24])
}

pub fn exclusive(path: &Path) -> Result<File> {
    no_redirect(path)?;
    let f = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(path)?;
    f.try_lock()?;
    Ok(f)
}

fn capture(dir: &Path) -> Result<Snapshot> {
    let mut entries = vec![];
    let info = files(dir, |rel| {
        // Only use names enumerated on disk, never paths supplied by a remote manifest.
        ensure!(
            rel.components().all(|c| matches!(c, Component::Normal(_)))
                && !rel.to_string_lossy().contains(':'),
            "存档路径无效"
        );
        entries.push(Entry {
            path: rel.to_owned(),
            hash: digest(&dir.join(rel))?,
        });
        Ok(())
    })?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let summary = Summary {
        hash: hash(&serde_json::to_vec(&entries)?),
        device: env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into()),
        info,
    };
    Ok(Snapshot { summary, entries })
}

fn check_data(s: &Source, files: &Path, snapshot: &Snapshot) -> Result<()> {
    ensure!(snapshot.summary.info.bytes > 0, "存档为空，已停止同步");
    let main = match s.app {
        374320 => "DS30000.sl2",
        1245620 => "ER0000.sl2",
        814380 => "S0000.sl2",
        _ => return Ok(()),
    };
    ensure!(
        files
            .join(main)
            .metadata()
            .is_ok_and(|f| f.is_file() && f.len() > 0),
        "缺少有效的 {main}，已停止同步"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    channel: String,
    created: i64,
    snapshot: Summary,
    files: Vec<Entry>,
}

struct Remote {
    dir: PathBuf,
    version: String,
    manifest: Manifest,
}

fn head(dir: &Path) -> Result<Option<String>> {
    let path = dir.join("HEAD");
    no_redirect(&path)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    ensure!(fs::metadata(&path)?.len() == 64, "NAS 版本索引损坏");
    let version = fs::read_to_string(path)?;
    ensure!(
        version.bytes().all(|b| b.is_ascii_hexdigit()),
        "NAS 版本索引无效"
    );
    Ok(Some(version))
}

fn read_remote(dir: &Path, s: &Source, config: &Binding) -> Result<Option<Remote>> {
    let Some(version) = head(dir)? else {
        ensure!(
            config.baseline.is_none() && !dir.join("versions").try_exists()?,
            "同步目录的版本索引缺失，请检查文件是否已完整同步"
        );
        return Ok(None);
    };
    let folder = dir.join("versions").join(&version);
    let manifest = folder.join("manifest.json");
    no_redirect(&manifest)?;
    ensure!(
        fs::metadata(&manifest)?.len() <= 64 * 1024 * 1024,
        "NAS 清单过大"
    );
    let raw = fs::read(manifest)?;
    ensure!(hash(&raw) == version, "NAS 清单校验失败");
    let manifest: Manifest = serde_json::from_slice(&raw)?;
    ensure!(
        manifest.channel == config.channel,
        "NAS 版本与当前存档不匹配"
    );
    let data = folder.join("files");
    let remote = capture(&data)?;
    check_data(s, &data, &remote)?;
    ensure!(
        remote.summary.hash == manifest.snapshot.hash
            && remote.entries == manifest.files
            && remote.summary.info.bytes == manifest.snapshot.info.bytes
            && remote.summary.info.count == manifest.snapshot.info.count,
        "NAS 文件校验失败，已停止同步"
    );
    Ok(Some(Remote {
        dir: data,
        version,
        manifest,
    }))
}

fn publish(
    dir: &Path,
    source: &Path,
    channel: &str,
    local: &Snapshot,
    prev: Option<&str>,
) -> Result<()> {
    let stage = tempfile::Builder::new()
        .prefix(".upload-")
        .tempdir_in(dir)?;
    for entry in &local.entries {
        let src = source.join(&entry.path);
        no_redirect(&src)?;
        copy_verified(
            &src,
            &stage.path().join("files").join(&entry.path),
            &entry.hash,
        )?;
    }
    let raw = serde_json::to_vec_pretty(&serde_json::json!({
        "channel": channel, "created": now(), "snapshot": local.summary, "files": local.entries,
    }))?;
    let revision = hash(&raw);
    let mut manifest = File::create_new(stage.path().join("manifest.json"))?;
    manifest.write_all(&raw)?;
    manifest.sync_all()?;
    drop(manifest);
    let mut marker = NamedTempFile::new_in(dir)?;
    marker.write_all(revision.as_bytes())?;
    marker.as_file().sync_all()?;
    let versions = dir.join("versions");
    no_redirect(&versions)?;
    fs::create_dir_all(&versions)?;
    ensure!(head(dir)?.as_deref() == prev, "NAS 进度已变化，请重新检查");
    fs::rename(stage.path(), versions.join(&revision))?;
    marker.persist(dir.join("HEAD"))?;
    Ok(())
}

impl Vault {
    pub fn binding(&self, id: i64) -> Result<Option<Binding>> {
        Ok(self.db.query_row(
            "SELECT folder,program,checked,status,message,baseline,channel FROM nas WHERE game=?1", [id],
            |r| Ok(Binding {folder: PathBuf::from(r.get::<_,String>(0)?), program:r.get(1)?, checked:r.get(2)?,
                status:r.get(3)?, message:r.get(4)?, baseline:r.get(5)?, channel:r.get(6)?}))
            .optional()?)
    }

    pub fn game_lock(&self, id: i64) -> Result<File> {
        exclusive(&self.root.join(format!("game-{id}.lock")))
            .context("这个游戏正在备份或同步，请稍后重试")
    }

    pub fn ensure_idle(&self, id: i64, s: &Source) -> Result<()> {
        let process = match self.binding(id)? {
            Some(config) => config.process()?,
            None => s.exe.to_lowercase(),
        };
        if !process.is_empty() {
            ensure!(
                !windows_host::running()?.contains(&process),
                "请先退出游戏再操作"
            );
        }
        Ok(())
    }

    fn destination(&self, folder: &Path) -> Result<PathBuf> {
        ensure!(
            folder.is_absolute(),
            r"请填写完整的共享路径，例如 \\NAS\Games"
        );
        no_redirect(folder)?;
        let base = dunce::canonicalize(folder)
            .context("无法连接同步目录，请检查路径、网络和 Windows 登录凭据")?;
        ensure!(base.is_dir(), "请选择一个已存在的共享文件夹");
        let dir = base.join("SaveVault");
        no_redirect(&dir)?;
        let overlaps = |p: &Path| inside(&dir, p) || inside(p, &dir) || inside(&base, p);
        ensure!(!overlaps(&self.root), "共享目录与本地备份库重叠");
        let mut query = self.db.prepare("SELECT path FROM games")?;
        for path in query.query_map([], |r| r.get::<_, String>(0))? {
            ensure!(!overlaps(Path::new(&path?)), "共享目录与游戏存档重叠");
        }
        Ok(dir)
    }

    pub fn test_folder(&self, folder: &Path) -> Result<()> {
        let dir = self.destination(folder)?;
        let probe = tempfile::Builder::new()
            .prefix(".savevault-check-")
            .tempdir_in(dir.parent().context("共享目录无效")?)
            .context("共享文件夹不可写")?;
        let path = probe.path().join("test");
        let lock = exclusive(&path).context("共享目录不支持文件锁")?;
        drop(lock);
        fs::write(&path, b"SaveVault")?;
        let target = probe.path().join("ready");
        fs::rename(path, &target)?;
        ensure!(fs::read(target)? == b"SaveVault", "共享目录读写测试失败");
        probe.close()?;
        Ok(())
    }

    pub fn configure(&self, id: i64, folder: &Path, program: &str) -> Result<()> {
        let s = self.source(id)?;
        ensure!(!s.read_only(), "只读目录不能启用同步");
        let program = program.trim().trim_matches('"');
        let exe = Path::new(program);
        ensure!(
            program.to_lowercase().ends_with(".exe"),
            "请填写游戏进程名或程序完整路径（.exe）"
        );
        if exe.is_absolute() {
            ensure!(
                matches!(exe.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
                    && exe.is_file(),
                "请选择本机上的游戏程序"
            );
            no_redirect(exe)?;
            let full = dunce::canonicalize(exe)?;
            ensure!(
                !inside(&full, &s.path)
                    && !inside(&full, &self.root)
                    && !inside(&full, &self.destination(folder)?),
                "不能从存档或备份目录启动程序"
            );
        } else {
            ensure!(
                s.app != 0 && !program.contains(['/', '\\', ':']),
                "请填写游戏程序的完整路径"
            );
        }
        self.ensure_idle(id, &s)?;
        ensure!(
            !windows_host::running()?.contains(
                &exe.file_name()
                    .context("程序名无效")?
                    .to_string_lossy()
                    .to_lowercase()
            ),
            "请先退出游戏再设置同步"
        );
        self.test_folder(folder)?;
        let key = channel(&s);
        let folder = folder.to_str().context("路径无效")?;
        self.db.execute("INSERT INTO nas(game,folder,channel,program,status,message)
            VALUES(?1,?2,?3,?4,'ready','尚未同步')
            ON CONFLICT(game) DO UPDATE SET program=excluded.program,folder=excluded.folder,
            baseline=CASE WHEN folder=excluded.folder THEN baseline END,
            checked=CASE WHEN folder=excluded.folder THEN checked END, status='ready',message='尚未同步',retry=NULL",
            params![id,folder,key,program]).context("该同步目录已绑定其他存档，请确认游戏名称和账号")?;
        Ok(())
    }

    pub fn disconnect(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM nas WHERE game=?1", [id])?;
        self.clear_session(id)?;
        Ok(())
    }
}

impl Vault {
    pub fn clear_session(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM playing WHERE game=?1", [id])?;
        Ok(())
    }

    // Keep observed sessions on disk so a minimized WebView or an app restart
    // cannot lose a pending exit. A failed local backup is retried on the next poll.
    pub fn observe(&self, processes: &HashSet<String>) -> Result<Vec<String>> {
        let mut messages = vec![];
        for (id, s) in self.automatic_sources()? {
            let running = processes.contains(&s.exe.to_lowercase());
            let seen: bool = self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM playing WHERE game=?1)",
                [id],
                |r| r.get(0),
            )?;
            if running == seen {
                continue;
            }
            let Ok(_lock) = self.game_lock(id) else {
                continue;
            };
            if running {
                self.db
                    .execute("INSERT OR IGNORE INTO playing(game) VALUES(?1)", [id])?;
                continue;
            }
            let result = (|| -> Result<bool> {
                self.ensure_idle(id, &s)?;
                self.backup(id, "退出游戏后自动备份", "auto")?;
                let tx = self.db.unchecked_transaction()?;
                self.clear_session(id)?;
                let queued = tx.execute("UPDATE nas SET status='pending',message='本地已备份，等待同步',retry=?2 WHERE game=?1",params![id,now()])?;
                tx.commit()?;
                Ok(queued != 0)
            })();
            messages.push(match result {
                Ok(true) => format!("{} 已备份，等待同步", s.name),
                Ok(false) => format!("{} 已自动备份", s.name),
                Err(e) => format!("{} 自动备份失败，稍后重试。{e:#}", s.name),
            });
        }
        Ok(messages)
    }

    pub fn due(&self) -> Result<Vec<i64>> {
        let mut query = self.db.prepare(
            "SELECT game FROM nas WHERE retry<=?1
            AND game NOT IN (SELECT game FROM playing) ORDER BY retry",
        )?;
        let ids = query
            .query_map([now()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    fn local_version(&self, id: i64, source: &Source, entries: &[Entry]) -> Result<i64> {
        let last = self
            .db
            .query_row(
                "SELECT id FROM versions WHERE game=?1 ORDER BY id DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(v) = last {
            if self.verified(id, v).is_ok_and(|old| old == entries) {
                return Ok(v);
            }
        }
        self.backup_from(id, &source.path, "同步前本地备份", "sync", Some(entries))
    }

    // A single SMB share serializes access across PCs. A replicated folder
    // only has a local lock. Never choose a winner based on timestamps.
    pub fn synchronize(&self, id: i64, launch: bool, choice: Option<Choice>) -> Result<Outcome> {
        self.sync_then(id, launch, choice, Binding::launch)
    }

    fn sync_then(
        &self,
        id: i64,
        launch: bool,
        choice: Option<Choice>,
        start: impl FnOnce(&Binding, &Source) -> Result<()>,
    ) -> Result<Outcome> {
        let s = self.source(id)?;
        ensure!(!s.read_only(), "只读来源无法同步");
        let config = self.binding(id)?.context("请先设置同步目录")?;
        self.ensure_idle(id, &s)?;
        let dir = self.destination(&config.folder)?.join(&config.channel);
        no_redirect(&dir)?;
        ensure!(
            config.baseline.is_none() || dir.try_exists()?,
            "同步目录中的存档丢失，请检查共享路径或网盘下载状态"
        );
        fs::create_dir_all(&dir)?;
        let _lock = exclusive(&dir.join("sync.lock")).context("存档正被占用或同步目录不可写")?;
        let remote = read_remote(&dir, &s, &config)?;
        let local = capture(&s.path)?;
        let ours = &local.summary.hash;
        let theirs = remote.as_ref().map(|r| &r.manifest.snapshot.hash);
        let previous = remote.as_ref().map(|r| r.version.as_str());
        if let Some(c) = &choice {
            ensure!(
                ours == &c.local && theirs == Some(&c.remote),
                "选择期间存档发生变化，请重新检查冲突"
            );
        }
        let (baseline, message) = if theirs == Some(ours) {
            (ours, "本地与同步目录一致")
        } else {
            let take = if let Some(c) = choice {
                c.take
            } else if remote.is_none()
                || (config.baseline.as_ref() == theirs && !local.entries.is_empty())
            {
                Side::Local
            } else if config.baseline.as_ref() == Some(ours)
                || (config.baseline.is_none() && local.entries.is_empty())
            {
                Side::Nas
            } else {
                let message = "两个版本不同，请选择要保留的进度";
                self.db.execute(
                    "UPDATE nas SET status='conflict',message=?2,retry=NULL WHERE game=?1",
                    params![id, message],
                )?;
                return Ok(Outcome {
                    message: message.into(),
                    conflict: Some(Conflict {
                        id,
                        local: local.summary,
                        remote: remote.context("找不到 NAS 版本")?.manifest.snapshot,
                        launch,
                    }),
                });
            };
            self.ensure_idle(id, &s)?;
            match take {
                Side::Local => {
                    check_data(&s, &s.path, &local)?;
                    if let Some(r) = &remote {
                        if config.baseline.as_ref() != theirs {
                            self.backup_from(
                                id,
                                &r.dir,
                                "冲突时保留的同步目录版本",
                                "sync",
                                Some(&r.manifest.files),
                            )?;
                        }
                    }
                    let v = self.local_version(id, &s, &local.entries)?;
                    let data = self.folder(v).join("files");
                    self.ensure_idle(id, &s)?;
                    publish(&dir, &data, &config.channel, &local, previous)?;
                    (ours, "已备份并写入同步目录")
                }
                Side::Nas => {
                    let r = remote.as_ref().context("找不到 NAS 版本")?;
                    let v = self.backup_from(
                        id,
                        &r.dir,
                        "从同步目录下载",
                        "sync",
                        Some(&r.manifest.files),
                    )?;
                    ensure!(
                        head(&dir)?.as_deref() == previous,
                        "NAS 进度已变化，请重新检查"
                    );
                    self.apply(id, v, Some(&local.entries))?;
                    (&r.manifest.snapshot.hash, "已应用同步目录的存档")
                }
            }
        };
        ensure!(
            capture(&s.path)?.summary.hash == *baseline,
            "本地存档发生变化，请重新检查"
        );
        self.db.execute("UPDATE nas SET status='synced',message=?2,baseline=?3,checked=?4,retry=NULL WHERE game=?1",
            params![id,message,baseline,now()])?;
        if launch {
            self.ensure_idle(id, &s)?;
            start(&config, &s)?;
        }
        Ok(Outcome {
            message: if launch {
                format!("{message}，已请求启动游戏")
            } else {
                message.into()
            },
            conflict: None,
        })
    }

    pub fn record_error(&self, id: i64, error: &str) -> Result<()> {
        self.db.execute("UPDATE nas SET message=?2,
            status=CASE WHEN retry IS NOT NULL THEN 'pending' WHEN status='conflict' THEN 'conflict' ELSE 'error' END,
            retry=CASE WHEN retry IS NOT NULL THEN ?3 END WHERE game=?1",params![id,error,now()+60_000])?;
        Ok(())
    }

    pub fn mark_local_change(&self, id: i64) -> Result<()> {
        self.db.execute("UPDATE nas SET status='ready',message='本地已恢复，等待重新检查',retry=NULL WHERE game=?1",[id])?;
        Ok(())
    }
}
