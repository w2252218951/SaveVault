use crate::{scan::Source, windows_host};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

pub mod nas;

#[derive(Default, Serialize, Deserialize, PartialEq, Debug)]
pub struct Stats {
    pub count: u64,
    pub bytes: u64,
    pub modified: u64,
    #[serde(skip)]
    pub has_data: bool,
}

#[derive(Serialize)]
pub struct Game {
    pub id: i64,
    #[serde(flatten)]
    pub source: Source,
    pub info: Option<Stats>,
    pub error: Option<String>,
    pub favorite: bool,
    pub automatic: bool,
    pub nas: Option<nas::Binding>,
    pub versions: Vec<Version>,
}

#[derive(Serialize)]
pub struct Version {
    pub id: i64,
    pub created: i64,
    pub note: String,
    pub count: i64,
    pub bytes: i64,
    pub kind: String,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Entry {
    path: PathBuf,
    hash: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn no_redirect(path: &Path) -> Result<()> {
    // Windows junctions, symlinks and cloud placeholders must not redirect a write.
    for dir in path.ancestors() {
        match fs::symlink_metadata(dir) {
            Ok(m) => ensure!(
                m.file_attributes() & 0x400 == 0,
                "路径含链接或重解析点，已停止操作：{}",
                dir.display()
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn files(root: &Path, mut visit: impl FnMut(&Path) -> Result<()>) -> Result<Stats> {
    no_redirect(root)?;
    ensure!(root.is_dir(), "存档目录不存在或无法访问");
    let mut info = Stats::default();
    for item in WalkDir::new(root).follow_root_links(false).min_depth(1) {
        let entry = item?;
        let meta = entry.metadata()?;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "发现链接，已停止操作：{}",
            entry.path().display()
        );
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if matches!(
            name.as_str(),
            "steam_autocloud.vdf" | "desktop.ini" | "thumbs.db"
        ) {
            continue;
        }
        let ext = name.rsplit('.').next().unwrap_or("");
        info.has_data |= !matches!(
            ext,
            "ini" | "xml" | "log" | "txt" | "cfg" | "vdf" | "png" | "jpg" | "dll" | "exe"
        ) && meta.len() > 0;
        info.bytes += meta.len();
        info.count += 1;
        info.modified = info.modified.max(
            meta.modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        );
        visit(entry.path().strip_prefix(root)?)?;
    }
    Ok(info)
}

pub fn inspect(path: &Path) -> Result<Stats> {
    files(path, |_| Ok(()))
}

pub fn inventory(path: &Path) -> Result<Vec<(PathBuf, u64, u64)>> {
    let mut output = Vec::new();
    files(path, |relative| {
        let meta = fs::metadata(path.join(relative))?;
        let modified = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        output.push((relative.to_owned(), meta.len(), modified.as_millis() as u64));
        Ok(())
    })?;
    output.sort_unstable_by_key(|a| std::cmp::Reverse(a.2));
    Ok(output)
}

fn digest(file: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut input = File::open(file)?;
    let mut buf = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn inside(child: &Path, parent: &Path) -> bool {
    Path::new(&child.to_string_lossy().to_lowercase())
        .starts_with(parent.to_string_lossy().to_lowercase())
}

fn copy_verified(from: &Path, to: &Path, expected: &str) -> Result<()> {
    let parent = to.parent().context("无效的目标目录")?;
    no_redirect(to)?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    let mut input = File::open(from)?;
    io::copy(&mut input, &mut temp)?;
    temp.flush()?;
    temp.as_file().set_modified(input.metadata()?.modified()?)?;
    temp.as_file().sync_all()?;
    ensure!(
        digest(temp.path())? == expected,
        "写入校验失败：{}",
        to.display()
    );
    temp.persist(to)?;
    Ok(())
}

pub struct Vault {
    pub root: PathBuf,
    db: Connection,
}

impl Vault {
    pub fn open(root: &Path) -> Result<Self> {
        no_redirect(root)?;
        fs::create_dir_all(root.join("backups"))?;
        let root = dunce::canonicalize(root)?;
        let db = Connection::open(root.join("library.sqlite3"))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS games (
            id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, source TEXT NOT NULL,
            favorite INTEGER DEFAULT 0, automatic INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS versions (
            id INTEGER PRIMARY KEY AUTOINCREMENT, game INTEGER NOT NULL REFERENCES games(id),
            created INTEGER NOT NULL, note TEXT NOT NULL, count INTEGER NOT NULL,
            bytes INTEGER NOT NULL, kind TEXT NOT NULL, checksum TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS nas (
            game INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
            folder TEXT NOT NULL, channel TEXT NOT NULL UNIQUE, program TEXT NOT NULL,
            baseline TEXT, checked INTEGER, status TEXT NOT NULL, message TEXT NOT NULL,
            retry INTEGER);
            CREATE TABLE IF NOT EXISTS playing (
            game INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE);",
        )?;
        Ok(Self { root, db })
    }

    pub fn register(&self, s: &Source) -> Result<i64> {
        ensure!(
            !inside(&s.path, &self.root) && !inside(&self.root, &s.path),
            "存档目录与备份库不能互相包含"
        );
        self.db.execute(
            "INSERT OR IGNORE INTO games(path,source) VALUES(?1,?2)",
            params![s.key(), serde_json::to_string(s)?],
        )?;
        Ok(self
            .db
            .query_row("SELECT id FROM games WHERE path=?1", [s.key()], |r| {
                r.get(0)
            })?)
    }

    pub fn add(&self, name: String, path: PathBuf) -> Result<i64> {
        ensure!(
            !name.trim().is_empty() && name.chars().count() <= 80,
            "请输入 1–80 字的游戏名称"
        );
        ensure!(path.is_absolute(), "请使用完整的存档文件夹路径");
        no_redirect(&path)?;
        let path = dunce::canonicalize(&path).context("找不到指定文件夹")?;
        ensure!(
            path.parent().is_some() && path.components().count() > 3,
            "请选择具体的游戏存档子目录"
        );
        let home = dirs::home_dir().context("找不到用户目录")?;
        if let Some(users) = home.parent() {
            ensure!(
                !inside(&path, users) || inside(&path, &home),
                "其他 Windows 用户的目录仅可通过扫描以只读方式查看"
            );
        }
        for dir in [
            Some(home),
            dirs::data_local_dir(),
            dirs::data_dir(),
            dirs::document_dir(),
            dirs::desktop_dir(),
            dirs::download_dir(),
        ]
        .into_iter()
        .flatten()
        {
            ensure!(!inside(&dir, &path), "请选择具体的游戏存档子目录");
        }
        ensure!(
            !path
                .to_string_lossy()
                .to_lowercase()
                .contains(r"\systemappdata\wgs"),
            "Xbox 容器仅支持自动扫描和备份"
        );
        ensure!(inspect(&path)?.count > 0, "所选文件夹中没有存档文件");
        self.register(&Source {
            path,
            name: name.trim().to_owned(),
            app: 0,
            kind: "manual".into(),
            owner: String::new(),
            exe: String::new(),
        })
    }

    pub fn source(&self, id: i64) -> Result<Source> {
        let raw: String = self
            .db
            .query_row("SELECT source FROM games WHERE id=?1", [id], |r| r.get(0))?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn preferences(&self, id: i64, favorite: bool, automatic: bool) -> Result<()> {
        let s = self.source(id)?;
        ensure!(
            !automatic || (!s.exe.is_empty() && !s.read_only()),
            "此来源暂不支持自动备份"
        );
        self.db.execute(
            "UPDATE games SET favorite=?2,automatic=?3 WHERE id=?1",
            params![id, favorite, automatic],
        )?;
        Ok(())
    }

    pub fn remove_custom(&self, id: i64) -> Result<()> {
        ensure!(self.source(id)?.kind == "manual", "仅可移除手动添加的目录");
        ensure!(self.binding(id)?.is_none(), "请先关闭这个目录的 NAS 同步");
        let rows = self.db.execute(
            "DELETE FROM games WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM versions WHERE game=?1)",
            [id],
        )?;
        ensure!(rows == 1, "已有备份的目录将保留在库中");
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Game>> {
        let mut games = Vec::new();
        let mut query = self
            .db
            .prepare("SELECT id, favorite, automatic FROM games ORDER BY id")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let source = self.source(id)?;
            let (info, error) = match inspect(&source.path) {
                Ok(stats) => (Some(stats), None),
                Err(e) => (None, Some(e.to_string())),
            };
            let mut history = self.db.prepare("SELECT id,created,note,count,bytes,kind FROM versions WHERE game=?1 ORDER BY id DESC")?;
            let versions = history
                .query_map([id], |r| {
                    Ok(Version {
                        id: r.get(0)?,
                        created: r.get(1)?,
                        note: r.get(2)?,
                        count: r.get(3)?,
                        bytes: r.get(4)?,
                        kind: r.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            games.push(Game {
                id,
                source,
                info,
                error,
                versions,
                favorite: row.get(1)?,
                automatic: row.get(2)?,
                nas: self.binding(id)?,
            });
        }
        Ok(games)
    }

    pub fn folder(&self, version: i64) -> PathBuf {
        self.root.join("backups").join(format!("{version:06}"))
    }

    pub fn automatic_sources(&self) -> Result<Vec<(i64, Source)>> {
        let mut stmt = self
            .db
            .prepare("SELECT id FROM games WHERE automatic=1 OR id IN (SELECT game FROM nas)")?;
        let ids = stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.into_iter()
            .map(|id| {
                let mut s = self.source(id)?;
                if let Some(config) = self.binding(id)? {
                    s.exe = config.process()?;
                }
                Ok((id, s))
            })
            .collect()
    }

    pub fn backup(&self, id: i64, note: &str, kind: &str) -> Result<i64> {
        self.backup_from(id, &self.source(id)?.path, note, kind, None)
    }

    fn backup_from(
        &self,
        id: i64,
        path: &Path,
        note: &str,
        kind: &str,
        expected: Option<&[Entry]>,
    ) -> Result<i64> {
        let s = self.source(id)?;
        ensure!(note.chars().count() <= 160, "备注最多 160 字");
        let parent = self.root.join("backups");
        no_redirect(&parent)?;
        let dir = tempfile::Builder::new()
            .prefix(".writing-")
            .tempdir_in(&parent)?;
        let data = dir.path().join("files");
        let mut entries = Vec::new();
        let info = files(path, |rel| {
            let src = path.join(rel);
            let dst = data.join(rel);
            let hash = digest(&src)?;
            copy_verified(&src, &dst, &hash)
                .with_context(|| format!("备份失败：{}", rel.display()))?;
            entries.push(Entry {
                path: rel.to_owned(),
                hash,
            });
            Ok(())
        })?;
        ensure!(info.count > 0, "没有可备份的文件");
        ensure!(
            inspect(path)? == info,
            "存档在备份期间发生变化，请退出游戏后重试"
        );
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        if let Some(expected) = expected {
            ensure!(entries == expected, "存档已变化，已停止同步，请重新检查");
        }
        let manifest = serde_json::to_vec_pretty(&entries)?;
        let checksum = format!("{:x}", Sha256::digest(&manifest));
        fs::write(dir.path().join("manifest.json"), manifest)?;
        fs::write(
            dir.path().join("source.json"),
            serde_json::to_vec_pretty(&s)?,
        )?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute("INSERT INTO versions(game,created,note,count,bytes,kind,checksum) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,now(),note.trim(),i64::try_from(info.count)?,i64::try_from(info.bytes)?,kind,checksum])?;
        let version = tx.last_insert_rowid();
        let folder = self.folder(version);
        ensure!(!folder.exists(), "发现未登记的同名备份，已停止写入");
        fs::rename(dir.path(), &folder)?;
        tx.commit()?;
        Ok(version)
    }

    fn verified(&self, id: i64, version: i64) -> Result<Vec<Entry>> {
        let checksum: String = self
            .db
            .query_row(
                "SELECT checksum FROM versions WHERE id=?1 AND game=?2",
                params![version, id],
                |r| r.get(0),
            )
            .context("该版本不属于所选存档")?;
        let dir = self.folder(version);
        let manifest = dir.join("manifest.json");
        no_redirect(&manifest)?;
        let buf = fs::read(manifest).context("无法读取备份清单")?;
        ensure!(
            format!("{:x}", Sha256::digest(&buf)) == checksum,
            "备份清单校验失败"
        );
        let entries: Vec<Entry> = serde_json::from_slice(&buf)?;
        ensure!(!entries.is_empty(), "空备份");
        for e in &entries {
            ensure!(
                e.path
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                    && !e.path.to_string_lossy().contains(':'),
                "备份路径无效"
            );
            let file = dir.join("files").join(&e.path);
            no_redirect(&file)?;
            ensure!(
                digest(&file).with_context(|| format!("无法读取备份文件：{}", e.path.display()))?
                    == e.hash,
                "备份文件校验失败：{}",
                e.path.display()
            );
        }
        Ok(entries)
    }

    pub fn verify(&self, id: i64, version: i64) -> Result<()> {
        self.verified(id, version).map(|_| ())
    }

    pub fn export(&self, id: i64, version: i64, base: &Path) -> Result<PathBuf> {
        let entries = self.verified(id, version)?;
        let base = dunce::canonicalize(base)?;
        let s = self.source(id)?;
        ensure!(
            !inside(&base, &self.root) && !inside(&base, &s.path),
            "请在存档和备份库之外选择导出位置"
        );
        let name: String = s
            .name
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == ' ')
            .take(38)
            .collect();
        let target = base.join(format!("SaveVault-{}-{:06}", name.trim(), version));
        ensure!(!target.try_exists()?, "同名导出已存在，请选择其他文件夹");
        let temp = tempfile::tempdir_in(base)?;
        for e in entries {
            copy_verified(
                &self.folder(version).join("files").join(&e.path),
                &temp.path().join(&e.path),
                &e.hash,
            )?;
        }
        fs::rename(temp.path(), &target)?;
        Ok(target)
    }

    // Restore only files recorded in this version. Never delete newer, unrelated files.
    pub fn restore(&self, id: i64, version: i64) -> Result<Option<i64>> {
        self.apply(id, version, None)
    }

    // NAS snapshots represent a complete tree. Only prune files captured in the
    // checked safety backup. A regular restore retains its original overlay semantics.
    fn apply(&self, id: i64, version: i64, exact: Option<&[Entry]>) -> Result<Option<i64>> {
        let s = self.source(id)?;
        ensure!(!s.read_only(), "该目录受到保护，请导出到新文件夹");
        self.ensure_idle(id, &s)?;
        let entries = self.verified(id, version)?;
        no_redirect(&s.path)?;
        let mut current = HashSet::new();
        if s.path.try_exists()? {
            files(&s.path, |p| {
                current.insert(p.to_owned());
                Ok(())
            })?;
        } else {
            ensure!(
                s.path.parent().is_some_and(Path::is_dir),
                "原存档的上级目录不存在，请先导出备份"
            );
        }
        for e in &entries {
            let path = s.path.join(&e.path);
            no_redirect(&path)?;
            if path.try_exists()? {
                ensure!(
                    path.is_file() && !fs::metadata(&path)?.permissions().readonly(),
                    "目标文件不可写：{}",
                    e.path.display()
                );
            }
        }
        let safety = if current.is_empty() {
            ensure!(
                exact.is_none_or(|e| e.is_empty()),
                "本地存档已变化，请重新检查"
            );
            None
        } else {
            Some(self.backup_from(id, &s.path, "恢复前自动保存", "safety", exact)?)
        };
        self.ensure_idle(id, &s)?;
        let mut written = Vec::new();
        let mut removed = Vec::new();
        let result = (|| -> Result<()> {
            for e in &entries {
                let from = self.folder(version).join("files").join(&e.path);
                copy_verified(&from, &s.path.join(&e.path), &e.hash)?;
                written.push(e);
            }
            if let Some(originals) = exact {
                let keep: HashSet<_> = entries
                    .iter()
                    .map(|e| e.path.to_string_lossy().to_lowercase())
                    .collect();
                for e in originals {
                    if !keep.contains(&e.path.to_string_lossy().to_lowercase()) {
                        let file = s.path.join(&e.path);
                        no_redirect(&file)?;
                        ensure!(digest(&file)? == e.hash, "待移除的文件已变化");
                        fs::remove_file(file)?;
                        removed.push(e);
                    }
                }
            }
            Ok(())
        })();
        if let Err(err) = result {
            let mut ok = true;
            if let Some(v) = safety {
                for e in removed {
                    let from = self.folder(v).join("files").join(&e.path);
                    ok &= copy_verified(&from, &s.path.join(&e.path), &e.hash).is_ok();
                }
            }
            for prev in written.into_iter().rev() {
                let target = s.path.join(&prev.path);
                let result = digest(&target).and_then(|hash| {
                    ensure!(hash == prev.hash, "文件已变化");
                    if let Some(v) = safety.filter(|_| current.contains(&prev.path)) {
                        let old = self.folder(v).join("files").join(&prev.path);
                        copy_verified(&old, &target, &digest(&old)?)
                    } else {
                        Ok(fs::remove_file(target)?)
                    }
                });
                ok &= result.is_ok();
            }
            if ok {
                bail!("恢复失败，已撤回本次写入。{err}");
            }
            bail!("恢复中断且部分文件未能撤回，请检查恢复前的备份。{err}");
        }
        Ok(safety)
    }
}
