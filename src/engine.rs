//! Finds and deletes temporary files.
//!
//! Safety rules, all enforced here and covered by tests/safety.rs:
//!  1. Only folders in `categories()` are ever cleaned. There is no "whole disk" mode.
//!  2. A folder that is, contains, or sits inside a personal folder is refused.
//!  3. Links and junctions are never followed and never deleted.
//!  4. Every file is checked again right before deletion. If it changed since the
//!     scan, or no longer sits inside its folder, it is left alone.
//!  5. Files that Windows reports as in use are skipped, never forced.

use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const DAY: Duration = Duration::from_secs(86_400);

#[derive(Clone, Debug)]
pub struct Category {
    pub name: String,
    pub about: &'static str,
    /// Folders whose contents are cleaned. The folder itself is always kept.
    pub roots: Vec<PathBuf>,
    /// Only take files untouched for the age the user chose.
    pub use_age: bool,
    /// Ticked when the app opens.
    pub on_by_default: bool,
    /// Program that must be closed first, as (exe name, display name).
    pub owner: Option<(&'static str, &'static str)>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub root: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
}

#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub files: Vec<Found>,
    /// Old sub-folders, deepest first. Removed only if they end up empty.
    pub dirs: Vec<(PathBuf, PathBuf)>,
    pub bytes: u64,
    pub recent: u64,
    pub no_access: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub deleted: u64,
    pub freed: u64,
    pub in_use: u64,
    pub changed: u64,
}

fn subdirs(p: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(p) else { return vec![] };
    rd.flatten()
        .filter(|e| e.metadata().map(|m| m.is_dir() && !is_link(&m)).unwrap_or(false))
        .map(|e| e.path())
        .collect()
}

/// The complete list of places this program may clean automatically.
pub fn categories(local: &Path, home: &Path, windows: &Path, program_data: &Path) -> Vec<Category> {
    let mut out = vec![
        Category {
            name: "Temporary files".into(),
            about: "Leftovers that apps and installers put in your Temp folder",
            roots: vec![local.join("Temp")],
            use_age: true, on_by_default: true, owner: None,
        },
        Category {
            name: "Windows temporary files".into(),
            about: "Leftovers from Windows itself",
            roots: vec![windows.join("Temp")],
            use_age: true, on_by_default: true, owner: None,
        },
        Category {
            name: "Crash and error reports".into(),
            about: "Diagnostic files saved when an app crashed",
            roots: vec![
                local.join("CrashDumps"),
                local.join(r"Microsoft").join("Windows").join("WER").join("ReportArchive"),
                local.join(r"Microsoft").join("Windows").join("WER").join("ReportQueue"),
                program_data.join("Microsoft").join("Windows").join("WER").join("ReportArchive"),
                program_data.join("Microsoft").join("Windows").join("WER").join("ReportQueue"),
            ],
            use_age: true, on_by_default: true, owner: None,
        },
        Category {
            name: "Graphics shader cache".into(),
            about: "Rebuilt automatically by games and apps",
            roots: vec![local.join("D3DSCache")],
            use_age: true, on_by_default: true, owner: None,
        },
    ];

    let chromium: [(&str, &str, PathBuf); 3] = [
        ("Chrome", "chrome.exe", local.join("Google").join("Chrome").join("User Data")),
        ("Edge", "msedge.exe", local.join("Microsoft").join("Edge").join("User Data")),
        ("Brave", "brave.exe", local.join("BraveSoftware").join("Brave-Browser").join("User Data")),
    ];
    for (name, exe, data) in chromium {
        let mut roots = vec![];
        for profile in subdirs(&data) {
            for cache in ["Cache", "Code Cache", "GPUCache"] {
                roots.push(profile.join(cache));
            }
        }
        out.push(browser(name, exe, roots));
    }
    let ff = local.join("Mozilla").join("Firefox").join("Profiles");
    out.push(browser("Firefox", "firefox.exe", subdirs(&ff).iter().map(|p| p.join("cache2")).collect()));

    out.push(Category {
        name: "Developer download caches".into(),
        about: "npm, pip and Cargo packages. They download again when a project needs them",
        roots: vec![
            local.join("npm-cache").join("_cacache"),
            local.join("pip").join("cache"),
            home.join(".cargo").join("registry").join("cache"),
        ],
        use_age: false, on_by_default: false, owner: None,
    });

    for c in &mut out {
        c.roots.retain(|r| r.is_dir());
    }
    out.retain(|c| !c.roots.is_empty());
    out
}

fn browser(name: &'static str, exe: &'static str, roots: Vec<PathBuf>) -> Category {
    Category {
        name: format!("{name} cache"),
        about: "Saved copies of web pages. Passwords, history and logins stay",
        roots, use_age: false, on_by_default: true, owner: Some((exe, name)),
    }
}

/// Folders holding things a person made or chose to keep.
pub fn personal_folders() -> Vec<PathBuf> {
    [
        dirs::document_dir(), dirs::download_dir(), dirs::desktop_dir(), dirs::picture_dir(),
        dirs::video_dir(), dirs::audio_dir(),
    ]
    .into_iter()
    .flatten()
    .filter_map(|p| fs::canonicalize(p).ok())
    .collect()
}

/// Rule 2. `root`, `home` and `personal` must be canonical paths.
pub fn root_allowed(root: &Path, home: &Path, personal: &[PathBuf]) -> bool {
    let depth = root.components().filter(|c| matches!(c, Component::Normal(_))).count();
    depth >= 2
        && !home.starts_with(root)
        && !personal.iter().any(|p| p.starts_with(root) || root.starts_with(p))
}

#[cfg(windows)]
pub fn is_link(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
}
#[cfg(not(windows))]
pub fn is_link(m: &Metadata) -> bool {
    m.file_type().is_symlink()
}

/// Newest of created and modified. Installers unpack files that carry old
/// "modified" dates, so the created date matters just as much.
fn last_touched(m: &Metadata) -> SystemTime {
    let modified = m.modified().unwrap_or_else(|_| SystemTime::now());
    m.created().map_or(modified, |c| c.max(modified))
}

fn old_enough(m: &Metadata, min_age: Duration) -> bool {
    // A date in the future gives an error here and counts as new.
    min_age.is_zero()
        || SystemTime::now().duration_since(last_touched(m)).map_or(false, |a| a >= min_age)
}

pub fn scan(cat: &Category, min_age: Duration, home: &Path, personal: &[PathBuf]) -> Scan {
    let min_age = if cat.use_age { min_age } else { Duration::ZERO };
    let mut out = Scan::default();
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    for root in &cat.roots {
        let Ok(root) = fs::canonicalize(root) else { continue };
        if !root_allowed(&root, &home, personal) {
            continue;
        }
        walk(&root, &root, min_age, &mut out);
    }
    out
}

fn walk(dir: &Path, root: &Path, min_age: Duration, out: &mut Scan) {
    let mut stack = vec![dir.to_path_buf()];
    let mut found_dirs = vec![];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            out.no_access += 1;
            continue;
        };
        for entry in rd.flatten() {
            let Ok(m) = entry.metadata() else {
                out.no_access += 1;
                continue;
            };
            if is_link(&m) {
                continue;
            }
            let path = entry.path();
            if m.is_dir() {
                if old_enough(&m, min_age) {
                    found_dirs.push((path.clone(), root.to_path_buf()));
                }
                stack.push(path);
            } else if m.is_file() {
                if !old_enough(&m, min_age) {
                    out.recent += 1;
                    continue;
                }
                out.bytes += m.len();
                out.files.push(Found {
                    path,
                    root: root.to_path_buf(),
                    size: m.len(),
                    modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
            }
        }
    }
    // Parents were found before their children, so reversing gives deepest first.
    found_dirs.reverse();
    out.dirs.extend(found_dirs);
}

/// Rule 4: true only if the file is the same one the scan saw, in the same place.
fn still_safe(f: &Found) -> bool {
    let Ok(m) = fs::symlink_metadata(&f.path) else { return false };
    if is_link(&m) || !m.is_file() || m.len() != f.size || m.modified().ok() != Some(f.modified) {
        return false;
    }
    inside(&f.path, &f.root)
}

fn inside(path: &Path, root: &Path) -> bool {
    path.parent()
        .and_then(|p| fs::canonicalize(p).ok())
        .is_some_and(|p| p.starts_with(root))
}

/// Deletes what `scan` found. `on_file` receives each deleted path and size.
pub fn clean(scan: &Scan, mut on_file: impl FnMut(&Path, u64)) -> Report {
    let mut r = Report::default();
    for f in &scan.files {
        if !still_safe(f) {
            // Already gone is not worth reporting.
            if fs::symlink_metadata(&f.path).is_ok() {
                r.changed += 1;
            }
            continue;
        }
        match fs::remove_file(&f.path) {
            Ok(()) => {
                r.deleted += 1;
                r.freed += f.size;
                on_file(&f.path, f.size);
            }
            Err(_) => r.in_use += 1,
        }
    }
    for (d, root) in &scan.dirs {
        let real_dir = fs::symlink_metadata(d).map(|m| m.is_dir() && !is_link(&m)).unwrap_or(false);
        if real_dir && inside(d, root) {
            let _ = fs::remove_dir(d); // Fails, harmlessly, unless the folder is empty.
        }
    }
    r
}

pub fn human(bytes: u64) -> String {
    const U: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    match i {
        0 => format!("{bytes} bytes"),
        1 => format!("{v:.0} {}", U[i]),
        _ => format!("{v:.1} {}", U[i]),
    }
}
