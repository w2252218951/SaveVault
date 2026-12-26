use super::*;
use crate::{execute, Action};
use tempfile::TempDir;

const EXE: &str = "savevault-fictional-qa.exe";
const FILE: &str = "DS30000.sl2";

struct Client {
    vault: Vault,
    source: Source,
    id: i64,
}

impl Client {
    fn new(root: &Path, shared: &Path) -> Result<Self> {
        let vault = Vault::open(&root.join("library"))?;
        let source = Source {
            path: root.join("AppData/Roaming/DarkSoulsIII/test-account-a"),
            name: "Dark Souls III".into(),
            app: 374320,
            kind: "local".into(),
            owner: "test".into(),
            exe: EXE.into(),
        };
        fs::create_dir_all(source.path.join("子目录"))?;
        fs::write(source.path.join(FILE), "initial")?;
        fs::write(source.path.join("子目录/slot.sav"), "second")?;
        fs::write(source.path.join("steam_autocloud.vdf"), "ignored")?;
        let id = vault.register(&source)?;
        vault.configure(id, shared, EXE)?;
        Ok(Self { vault, id, source })
    }
    fn write(&self, value: &str) -> Result<()> {
        Ok(fs::write(self.source.path.join(FILE), value)?)
    }
    fn read(&self) -> Result<String> {
        Ok(fs::read_to_string(self.source.path.join(FILE))?)
    }
    fn sync(&self) -> Result<Outcome> {
        self.vault.synchronize(self.id, false, None)
    }
    fn resolve(&self, c: &Conflict, take: Side) -> Result<Outcome> {
        self.vault.synchronize(
            self.id,
            false,
            Some(Choice {
                take,
                local: c.local.hash.clone(),
                remote: c.remote.hash.clone(),
            }),
        )
    }
    fn status(&self) -> String {
        self.vault.binding(self.id).unwrap().unwrap().status
    }
    fn exit(&self) -> Result<()> {
        self.vault
            .observe(&[EXE.to_owned()].into_iter().collect())?;
        execute(Action::Tick, self.vault.root.clone())?;
        Ok(())
    }
}

struct Pair {
    a: Client,
    b: Client,
    shared: PathBuf,
    channel: PathBuf,
    _temp: TempDir,
}

impl Pair {
    fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let shared = temp.path().join("共享");
        fs::create_dir(&shared)?;
        let a = Client::new(&temp.path().join("alice"), &shared)?;
        let b = Client::new(&temp.path().join("bob"), &shared)?;
        let channel = shared.join("SaveVault").join(channel(&a.source));
        assert_eq!(fs::read_dir(&shared)?.count(), 0);
        a.sync()?;
        Ok(Self {
            a,
            b,
            shared,
            channel,
            _temp: temp,
        })
    }
    fn version(&self) -> Result<PathBuf> {
        Ok(self
            .channel
            .join("versions")
            .join(head(&self.channel)?.unwrap()))
    }
}

#[test]
fn sync_both_directions_and_launch_only_after_verified_download() -> Result<()> {
    let p = Pair::new()?;
    let (a, b) = (&p.a, &p.b);
    assert_eq!(a.status(), "synced");
    let initial = p.version()?;
    assert!(b.sync()?.conflict.is_none());
    assert_eq!(initial, p.version()?);
    a.write("changed")?;
    fs::remove_file(a.source.path.join("子目录/slot.sav"))?;
    fs::write(a.source.path.join("new.sav"), "added")?;
    a.sync()?;
    assert_ne!(initial, p.version()?);
    let mut launched = false;
    b.vault.sync_then(b.id, true, None, |cfg, source| {
        assert_eq!(cfg.program, EXE);
        assert_eq!(b.read()?, "changed");
        assert_eq!(b.status(), "synced");
        assert!(!source.path.join("子目录/slot.sav").exists());
        assert_eq!(fs::read_to_string(source.path.join("new.sav"))?, "added");
        assert_eq!(
            fs::read_to_string(source.path.join("steam_autocloud.vdf"))?,
            "ignored"
        );
        launched = true;
        Ok(())
    })?;
    assert!(launched);
    let history = &b.vault.list()?[0].versions;
    let pre = history.iter().find(|v| v.kind == "safety").unwrap();
    assert_eq!(
        fs::read_to_string(b.vault.folder(pre.id).join("files/子目录/slot.sav"))?,
        "second"
    );
    b.write("B newer")?;
    b.sync()?;
    a.sync()?;
    assert_eq!(a.read()?, "B newer");
    assert_eq!(
        fs::read_to_string(initial.join("files").join(FILE))?,
        "initial"
    );
    Ok(())
}

#[test]
fn first_pairing_conflict_defer_and_choose_nas() -> Result<()> {
    let p = Pair::new()?;
    let b = &p.b;
    b.write("mine")?;
    let initial = p.version()?;
    let c = b
        .vault
        .sync_then(b.id, true, None, |_, _| {
            panic!("conflict must not start a game")
        })?
        .conflict
        .unwrap();
    assert!(c.launch);
    assert_eq!(b.read()?, "mine");
    assert_eq!(b.status(), "conflict");
    assert!(b.vault.due()?.is_empty());
    assert!(b.vault.list()?[0].versions.is_empty());
    assert_eq!(p.version()?, initial);
    let next = b.sync()?.conflict.unwrap();
    assert_eq!(c.local.hash, next.local.hash);
    b.resolve(&next, Side::Nas)?;
    assert_eq!(b.read()?, "initial");
    let pre = b.vault.list()?[0].versions[0].id;
    assert_eq!(
        fs::read_to_string(b.vault.folder(pre).join("files").join(FILE))?,
        "mine"
    );
    assert!(b.sync()?.conflict.is_none());
    Ok(())
}

#[test]
fn both_changed_stale_choices_blocked_then_keep_local_and_both_histories() -> Result<()> {
    let p = Pair::new()?;
    let (a, b) = (&p.a, &p.b);
    b.sync()?;
    a.write("A1")?;
    a.sync()?;
    b.write("B1")?;
    let first = b.sync()?.conflict.unwrap();
    a.write("A2")?;
    a.sync()?;
    let remote = p.version()?;
    assert!(b.resolve(&first, Side::Local).is_err());
    let second = b.sync()?.conflict.unwrap();
    b.write("B2")?;
    assert!(b.resolve(&second, Side::Nas).is_err());
    assert_eq!(b.read()?, "B2");
    assert_eq!(p.version()?, remote);
    b.resolve(&b.sync()?.conflict.unwrap(), Side::Local)?;
    a.sync()?;
    assert_eq!(a.read()?, "B2");
    assert_eq!(fs::read_to_string(remote.join("files").join(FILE))?, "A2");
    let history = &b.vault.list()?[0].versions;
    let previous = history.iter().find(|v| v.note.contains("冲突")).unwrap();
    assert_eq!(
        fs::read_to_string(b.vault.folder(previous.id).join("files").join(FILE))?,
        "A2"
    );
    Ok(())
}

#[test]
fn offline_exit_is_backed_up_once_then_retried_after_restart() -> Result<()> {
    let p = Pair::new()?;
    let a = &p.a;
    let offline = p.shared.with_file_name("offline");
    fs::rename(&p.shared, &offline)?;
    a.write("newer")?;
    a.exit()?;
    assert_eq!(a.status(), "pending");
    assert_eq!(a.vault.due()?, [a.id]);
    let retry = || execute(Action::Retry { id: a.id }, a.vault.root.clone());
    assert!(retry()?.failed);
    assert!(a.vault.due()?.is_empty());
    assert!(!p.shared.exists());
    assert_eq!(a.status(), "pending");
    assert!(a
        .vault
        .sync_then(a.id, true, None, |_, _| panic!("offline launch"))
        .is_err());
    let history = &a.vault.list()?[0].versions;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].kind, "auto");
    a.vault.verify(a.id, history[0].id)?;
    fs::rename(offline, &p.shared)?;
    let reopened = Vault::open(&a.vault.root)?;
    reopened.db.execute("UPDATE nas SET retry=0", [])?;
    assert!(!retry()?.failed);
    assert!(reopened.due()?.is_empty());
    assert_eq!(a.status(), "synced");
    assert_eq!(reopened.list()?[0].versions.len(), 2);
    assert_eq!(
        fs::read_to_string(p.version()?.join("files").join(FILE))?,
        "newer"
    );
    Ok(())
}

#[test]
fn exit_conflict_never_retries_or_picks_a_side() -> Result<()> {
    let p = Pair::new()?;
    let (a, b) = (&p.a, &p.b);
    b.sync()?;
    a.write("A")?;
    a.sync()?;
    b.write("B")?;
    b.exit()?;
    let reply = execute(Action::Retry { id: b.id }, b.vault.root.clone())?;
    assert!(reply.conflict.is_some());
    assert!(b.vault.due()?.is_empty());
    assert_eq!(b.status(), "conflict");
    assert_eq!(b.read()?, "B");
    assert_eq!(
        fs::read_to_string(p.version()?.join("files").join(FILE))?,
        "A"
    );
    Ok(())
}

#[test]
fn shared_lock_corruption_missing_index_and_tampered_data_block_launch() -> Result<()> {
    let p = Pair::new()?;
    let b = &p.b;
    let blocked = || {
        b.vault
            .sync_then(b.id, true, None, |_, _| panic!("unsafe launch"))
            .is_err()
    };
    let lock = exclusive(&p.channel.join("sync.lock"))?;
    assert!(blocked());
    drop(lock);
    let v = p.version()?;
    fs::write(v.join("files").join(FILE), "corrupt")?;
    assert!(blocked());
    fs::write(v.join("files").join(FILE), "initial")?;
    fs::write(v.join("manifest.json"), "{}")?;
    assert!(blocked());
    fs::write(p.channel.join("HEAD"), "../oops")?;
    assert!(blocked());
    fs::remove_file(p.channel.join("HEAD"))?;
    assert!(blocked());
    assert_eq!(b.read()?, "initial");
    assert!(b.vault.list()?[0].versions.is_empty());
    Ok(())
}

#[test]
fn readonly_overlapping_paths_and_different_steam_accounts() -> Result<()> {
    let p = Pair::new()?;
    let a = &p.a;
    assert_eq!(channel(&a.source), channel(&p.b.source));
    let mut other = a.source.clone();
    other.path = other.path.with_file_name("test-account-b");
    assert_ne!(channel(&a.source), channel(&other));
    other.kind = "other".into();
    let id = a.vault.register(&other)?;
    assert!(a.vault.configure(id, &p.shared, EXE).is_err());
    other.path = other.path.with_file_name("xbox");
    other.kind = "xbox".into();
    let id = a.vault.register(&other)?;
    assert!(a.vault.configure(id, &p.shared, EXE).is_err());
    assert!(a.vault.test_folder(&a.source.path).is_err());
    assert!(a.vault.test_folder(&a.vault.root).is_err());
    assert!(a.vault.configure(a.id, &p.shared, "").is_err());
    a.vault.disconnect(a.id)?;
    assert!(a.vault.automatic_sources()?.is_empty());
    assert!(a.vault.binding(a.id)?.is_none());
    assert!(p.version()?.exists());
    Ok(())
}

#[test]
fn running_process_blocks_sync_and_empty_slot_never_overwrites_nas() -> Result<()> {
    let p = Pair::new()?;
    let a = &p.a;
    let first = p.version()?;
    let current = env::current_exe()?;
    let exe = current.file_name().unwrap().to_string_lossy();
    assert!(a.vault.configure(a.id, &p.shared, &exe).is_err());
    a.vault
        .db
        .execute("UPDATE nas SET program=?1", [exe.as_ref()])?;
    assert!(a.sync().is_err());
    a.vault.db.execute("UPDATE nas SET program=?1", [EXE])?;
    a.write("")?;
    assert!(a.sync().is_err());
    assert_eq!(first, p.version()?);
    Ok(())
}

#[test]
fn empty_local_conflicts_after_pairing_and_can_be_recovered() -> Result<()> {
    let p = Pair::new()?;
    let (a, b) = (&p.a, &p.b);
    b.sync()?;
    fs::remove_file(b.source.path.join(FILE))?;
    fs::remove_file(b.source.path.join("子目录/slot.sav"))?;
    a.write("other PC")?;
    a.sync()?;
    let c = b.sync()?.conflict.unwrap();
    assert_eq!(c.local.info.count, 0);
    assert!(b.resolve(&c, Side::Local).is_err());
    assert!(!b.source.path.join(FILE).exists());
    b.resolve(&c, Side::Nas)?;
    assert_eq!(b.read()?, "other PC");
    Ok(())
}

#[test]
fn locked_deletion_rolls_back_all_written_and_pruned_slots() -> Result<()> {
    let p = Pair::new()?;
    let (a, b) = (&p.a, &p.b);
    let extra = "a-slot.sav";
    for c in [a, b] {
        fs::write(c.source.path.join(extra), "keep")?;
    }
    a.sync()?;
    b.sync()?;
    a.write("remote")?;
    fs::remove_file(a.source.path.join(extra))?;
    fs::remove_file(a.source.path.join("子目录/slot.sav"))?;
    a.sync()?;
    let file = b.source.path.join("子目录/slot.sav");
    let locked = File::options().read(true).share_mode(1).open(&file)?;
    assert!(b.sync().is_err());
    assert_eq!(b.read()?, "initial");
    assert_eq!(fs::read_to_string(b.source.path.join(extra))?, "keep");
    assert_eq!(fs::read_to_string(file)?, "second");
    drop(locked);
    b.sync()?;
    assert_eq!(b.read()?, "remote");
    Ok(())
}

#[test]
fn desktop_configure_sync_and_disconnect_actions() -> Result<()> {
    let p = Pair::new()?;
    let b = &p.b;
    b.vault.disconnect(b.id)?;
    let call = |args| execute(serde_json::from_value(args)?, b.vault.root.clone());
    b.write("mismatch")?;
    let reply =
        call(serde_json::json!({"type":"configure","id":b.id,"folder":p.shared,"program":EXE}))?;
    let payload = serde_json::to_value(reply)?;
    let c = &payload["conflict"];
    assert_eq!(c["id"], b.id);
    let reply = call(serde_json::json!({"type":"sync","id":b.id,"launch":false,
        "choice":{"take":"nas","local":c["local"]["hash"],"remote":c["remote"]["hash"]}}))?;
    assert!(!reply.failed && reply.conflict.is_none());
    assert_eq!(b.read()?, "initial");
    call(serde_json::json!({"type":"disconnect","id":b.id}))?;
    assert!(b.vault.binding(b.id)?.is_none());
    assert!(p.version()?.exists());
    Ok(())
}
