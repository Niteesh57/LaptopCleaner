//! Lists files that only the user can decide about: Downloads and large files.
//! Nothing here is ever ticked or removed automatically. What the user picks goes
//! to the Recycle Bin, so it can be restored.

use std::collections::HashMap;
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: SystemTime,
    pub is_dir: bool,
    /// A fact to help the user decide, such as "Exact copy of report.pdf".
    pub hint: String,
}

/// Online-only cloud files take no space here, and deleting one deletes it from the cloud.
#[cfg(windows)]
fn cloud_only(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}
#[cfg(not(windows))]
fn cloud_only(_: &Metadata) -> bool {
    false
}

fn folder_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(e.path());
            } else if !cloud_only(&m) {
                total += m.len();
            }
        }
    }
    total
}

pub fn list_downloads(dir: &Path) -> Vec<Item> {
    let mut out = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if m.file_type().is_symlink() || cloud_only(&m) || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let path = e.path();
        let is_dir = m.is_dir();
        out.push(Item {
            size: if is_dir { folder_size(&path) } else { m.len() },
            modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            hint: kind(&name, is_dir),
            path, name, is_dir,
        });
    }
    mark_copies(&mut out);
    out
}

fn ext(name: &str) -> String {
    Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn kind(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "Folder".into();
    }
    match ext(name).as_str() {
        "exe" | "msi" | "msix" | "appx" => "Installer or program",
        "zip" | "rar" | "7z" | "gz" | "tar" | "tgz" => "Archive",
        "iso" | "vhd" | "vhdx" | "vmdk" => "Disk image",
        "mp4" | "mkv" | "mov" | "avi" | "webm" => "Video",
        "mp3" | "wav" | "m4a" | "flac" => "Audio",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" => "Picture",
        "pdf" | "doc" | "docx" | "txt" | "ppt" | "pptx" | "md" => "Document",
        "xls" | "xlsx" | "csv" => "Spreadsheet",
        "crdownload" | "part" | "partial" => "Unfinished download",
        "gguf" | "safetensors" | "onnx" | "pt" | "pth" | "bin" => "Model or data file",
        "" => "File",
        other => return format!("{} file", other.to_uppercase()),
    }
    .into()
}

/// "report (2).pdf" -> "report.pdf"
pub fn original_name(name: &str) -> Option<String> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) => name.split_at(i),
        None => (name, ""),
    };
    let open = stem.rfind(" (")?;
    let num = stem[open + 2..].strip_suffix(')')?;
    (!num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}{ext}", &stem[..open]))
}

fn mark_copies(items: &mut [Item]) {
    let by_name: HashMap<String, (PathBuf, u64)> = items
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| (i.name.to_lowercase(), (i.path.clone(), i.size)))
        .collect();
    for i in items.iter_mut().filter(|i| !i.is_dir) {
        let Some(orig) = original_name(&i.name) else { continue };
        if let Some((p, size)) = by_name.get(&orig.to_lowercase()) {
            if *size == i.size && same_bytes(p, &i.path) {
                i.hint = format!("Exact copy of {orig}");
            }
        }
    }
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(mut a), Ok(mut b)) = (File::open(a), File::open(b)) else { return false };
    let mut x = vec![0; 1 << 16];
    let mut y = vec![0; 1 << 16];
    loop {
        let Ok(n) = a.read(&mut x) else { return false };
        if n == 0 {
            return matches!(b.read(&mut y), Ok(0));
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// Folders that hold installed software or project internals. Removing one file
/// from these breaks something, so large files inside them are not offered.
fn skip_folder(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with('.')
        || matches!(
            n.as_str(),
            "appdata" | "node_modules" | "site-packages" | "venv" | "env" | "anaconda3"
                | "miniconda3" | "miniforge3" | "__pycache__" | "$recycle.bin"
        )
}

pub fn list_large(roots: &[PathBuf], downloads: Option<&Path>, min: u64) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut stack = roots.to_vec();
    while let Some(dir) = stack.pop() {
        if Some(dir.as_path()) == downloads || !seen.insert(dir.clone()) {
            continue;
        }
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if m.is_dir() {
                if !skip_folder(&name) {
                    stack.push(e.path());
                }
            } else if m.len() >= min
                && !cloud_only(&m)
                && !matches!(ext(&name).as_str(), "dll" | "pyd" | "sys" | "lib" | "so")
                && !name.to_lowercase().starts_with("ntuser")
            {
                out.push(Item {
                    path: e.path(),
                    size: m.len(),
                    modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    is_dir: false,
                    hint: dir.display().to_string(),
                    name,
                });
            }
        }
    }
    out
}

/// Sends one user-chosen item to the Recycle Bin, if it is still the item they saw.
pub fn recycle(item: &Item, protected: &[PathBuf]) -> Result<(), String> {
    let m = fs::symlink_metadata(&item.path).map_err(|_| "it is no longer there".to_string())?;
    if m.file_type().is_symlink() || m.is_dir() != item.is_dir {
        return Err("it changed since the list was made".into());
    }
    if !item.is_dir && (m.len() != item.size || m.modified().ok() != Some(item.modified)) {
        return Err("it changed since the list was made".into());
    }
    let real = fs::canonicalize(&item.path).map_err(|e| e.to_string())?;
    if protected.iter().any(|p| p.starts_with(&real)) {
        return Err("it is one of your main folders".into());
    }
    crate::system::move_to_recycle_bin(&item.path)
}
