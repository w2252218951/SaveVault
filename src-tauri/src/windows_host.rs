use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_NO_MORE_FILES},
    System::{Com::*, Diagnostics::ToolHelp::*},
    UI::Shell::*,
};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

pub fn steam() -> Option<PathBuf> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .ok()?;
    let path: String = key.get_value("SteamPath").ok()?;
    dunce::canonicalize(path).ok()
}

pub fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_owned()];
    let vdf = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    for line in vdf.lines().filter(|l| l.trim().starts_with("\"path\"")) {
        if let Some(value) = line.split('"').nth(3) {
            let dir = PathBuf::from(value.replace("\\\\", "\\"));
            if dir.is_dir() && !paths.contains(&dir) {
                paths.push(dir);
            }
        }
    }
    paths
}

pub fn running() -> Result<HashSet<String>> {
    let mut result = HashSet::new();
    // The snapshot owns a single handle. Always release it, including on enumeration errors.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut step = Process32FirstW(h, &mut entry);
        while step.is_ok() {
            let end = entry
                .szExeFile
                .iter()
                .position(|n| *n == 0)
                .unwrap_or(entry.szExeFile.len());
            result.insert(String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase());
            step = Process32NextW(h, &mut entry);
        }
        CloseHandle(h)?;
        if let Err(e) = step {
            if e.code() != ERROR_NO_MORE_FILES.to_hresult() {
                return Err(e.into());
            }
        }
    }
    Ok(result)
}

pub fn choose_folder() -> Result<Option<String>> {
    // File dialogs need an STA. Keep COM objects and the returned shell string on this thread.
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let picker: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            picker.SetOptions(
                picker.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
            )?;
            if let Err(err) = picker.Show(None) {
                if err.code() == ERROR_CANCELLED.to_hresult() {
                    return Ok(None);
                }
                return Err(err.into());
            }
            let path = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = path.to_string();
            CoTaskMemFree(Some(path.as_ptr().cast()));
            Ok(Some(text?))
        })();
        CoUninitialize();
        result
    })
    .join()
    .ok()
    .context("无法打开文件夹选择窗口")?
}
