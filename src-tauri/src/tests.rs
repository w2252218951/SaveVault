use super::*;
use crate::scan::Source;
use tempfile::TempDir;

fn fixture() -> (TempDir, Vault, Source, i64) {
    let temp = tempfile::tempdir().unwrap();
    let vault = Vault::open(&temp.path().join("vault")).unwrap();
    let path = temp.path().join("模拟存档");
    fs::create_dir_all(path.join("子目录")).unwrap();
    fs::write(path.join("DS30000.sl2"), b"BND4-save-1").unwrap();
    fs::write(path.join("子目录/slot.sav"), b"slot").unwrap();
    fs::write(path.join("steam_autocloud.vdf"), b"ignore").unwrap();
    let s = Source {
        path,
        name: "演示游戏".into(),
        kind: "manual".into(),
        owner: String::new(),
        app: 0,
        exe: String::new(),
    };
    let id = vault.register(&s).unwrap();
    (temp, vault, s, id)
}

#[test]
fn snapshot_restore_and_undo() -> Result<()> {
    let (_temp, vault, s, id) = fixture();
    let first = vault.backup(id, "第一章", "manual")?;
    let slot = s.path.join("DS30000.sl2");
    fs::write(&slot, b"save-2")?;
    fs::write(s.path.join("extra.sav"), b"new")?;
    fs::remove_file(s.path.join("子目录/slot.sav"))?;
    let safety = vault.restore(id, first)?.unwrap();
    assert_eq!(fs::read(&slot)?, b"BND4-save-1");
    assert_eq!(fs::read(s.path.join("子目录/slot.sav"))?, b"slot");
    assert_eq!(fs::read(s.path.join("extra.sav"))?, b"new");
    assert_eq!(fs::read(s.path.join("steam_autocloud.vdf"))?, b"ignore");
    let games = vault.list()?;
    assert_eq!(games[0].versions.len(), 2);
    assert_eq!(games[0].versions[1].count, 2);
    assert_eq!(games[0].versions[1].note, "第一章");
    assert_eq!(games[0].versions[0].kind, "safety");
    vault.restore(id, safety)?;
    assert_eq!(fs::read(slot)?, b"save-2");
    Ok(())
}

#[test]
fn corrupt_version_and_cross_game_restore_are_rejected() -> Result<()> {
    let (_temp, vault, s, id) = fixture();
    let v = vault.backup(id, "", "manual")?;
    let mut other = s.clone();
    other.path = s.path.join("子目录");
    let other_id = vault.register(&other)?;
    assert!(vault.restore(other_id, v).is_err());
    fs::write(vault.folder(v).join("files/子目录/slot.sav"), b"tampered")?;
    fs::write(s.path.join("DS30000.sl2"), b"current")?;
    assert!(vault.restore(id, v).is_err());
    assert_eq!(fs::read(s.path.join("DS30000.sl2"))?, b"current");
    assert_eq!(vault.list()?[0].versions.len(), 1);
    fs::write(vault.folder(v).join("manifest.json"), b"[]")?;
    assert!(vault.verify(id, v).is_err());
    Ok(())
}

#[test]
fn read_only_supports_verified_export_only() -> Result<()> {
    let (temp, vault, mut s, _) = fixture();
    s.kind = "other".into();
    s.path = s.path.join("子目录");
    let id = vault.register(&s)?;
    let v = vault.backup(id, "旧用户", "manual")?;
    assert!(vault.restore(id, v).is_err());
    assert!(vault.preferences(id, false, true).is_err());
    let out = vault.export(id, v, temp.path())?;
    assert_eq!(fs::read(out.join("slot.sav"))?, b"slot");
    assert!(vault.export(id, v, temp.path()).is_err());
    assert!(vault.export(id, v, &s.path).is_err());
    Ok(())
}

#[test]
fn prevent_recursive_backup_and_persist_preferences() -> Result<()> {
    let (temp, vault, mut s, id) = fixture();
    assert_eq!(id, vault.register(&s)?);
    vault.preferences(id, true, false)?;
    s.path = temp.path().to_owned();
    assert!(vault.register(&s).is_err());
    s.path = vault.root.join("backups");
    assert!(vault.register(&s).is_err());
    let reopened = Vault::open(&vault.root)?;
    assert!(reopened.list()?[0].favorite);
    reopened.remove_custom(id)?;
    assert!(reopened.list()?.is_empty());
    assert!(temp.path().join("模拟存档/DS30000.sl2").exists());
    Ok(())
}

#[test]
fn missing_folder_can_be_recovered() -> Result<()> {
    let (_temp, vault, s, id) = fixture();
    let v = vault.backup(id, "", "manual")?;
    fs::rename(&s.path, s.path.with_file_name("moved"))?;
    assert!(vault.restore(id, v)?.is_none());
    assert_eq!(fs::read(s.path.join("子目录/slot.sav"))?, b"slot");
    Ok(())
}

#[test]
fn fails_cleanly_if_a_later_file_is_locked() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let (_temp, vault, s, id) = fixture();
    let v = vault.backup(id, "", "manual")?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(vault.folder(v).join("manifest.json"))?)?;
    let a = s.path.join(manifest[0]["path"].as_str().unwrap());
    let b = s.path.join(manifest[1]["path"].as_str().unwrap());
    fs::write(&a, b"changed a")?;
    fs::write(&b, b"changed b")?;
    let _lock = fs::OpenOptions::new().read(true).share_mode(1).open(&b)?;
    assert!(vault.restore(id, v).is_err());
    assert_eq!(fs::read(&a)?, b"changed a");
    assert_eq!(fs::read(&b)?, b"changed b");
    assert_eq!(vault.list()?[0].versions[0].kind, "safety");
    Ok(())
}

#[test]
fn automatic_backup_after_exit() -> Result<()> {
    let (_temp, vault, mut s, _) = fixture();
    s.kind = "local".into();
    s.path = s.path.join("子目录");
    s.exe = "fictional-qa-game.exe".into();
    let id = vault.register(&s)?;
    vault.preferences(id, false, true)?;
    vault.observe(&[s.exe.clone()].into_iter().collect())?;
    execute(Action::Tick, vault.root.clone())?;
    execute(Action::Tick, vault.root.clone())?;
    let games = vault.list()?;
    assert_eq!(games[1].versions.len(), 1);
    assert_eq!(games[1].versions[0].kind, "auto");
    Ok(())
}

#[test]
fn desktop_action_flow_for_two_games() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("application");
    let call = |args| execute(serde_json::from_value(args)?, root.clone());
    let mut ids = Vec::new();
    for n in ["A", "B"] {
        let path = temp.path().join(n);
        fs::create_dir(&path)?;
        fs::write(path.join("Save.sav"), n)?;
        let response = call(serde_json::json!({"type":"add","name":n,"path":path}))?;
        ids.push(response.selected.unwrap());
    }
    let result = call(serde_json::json!({"type":"backup","ids":ids,"note":"模拟联机前"}))?;
    let games = result.games.unwrap();
    assert_eq!(games.len(), 2);
    assert!(games.iter().all(|g| g.versions.len() == 1));
    let version = games[0].versions[0].id;
    call(serde_json::json!({"type":"verify","id":ids[0],"version":version}))?;
    let file = temp.path().join("A/Save.sav");
    fs::write(&file, "新进度")?;
    call(serde_json::json!({"type":"restore","id":ids[0],"version":version}))?;
    assert_eq!(fs::read_to_string(&file)?, "A");
    assert_eq!(fs::read_to_string(temp.path().join("B/Save.sav"))?, "B");
    call(serde_json::json!({"type":"export","id":ids[0],"version":version,"base":temp.path()}))?;
    assert_eq!(
        fs::read_to_string(temp.path().join("SaveVault-A-000001/Save.sav"))?,
        "A"
    );
    Ok(())
}

#[test]
#[ignore = "read-only discovery on this Windows PC"]
fn local_discovery() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let reply = execute(Action::Scan, temp.path().to_owned())?;
    for game in reply.games.unwrap() {
        println!(
            "{} | {} | {} | {:?}",
            game.source.name,
            game.source.kind,
            game.source.path.display(),
            game.info
        );
    }
    Ok(())
}
