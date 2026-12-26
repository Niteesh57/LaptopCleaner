use cleaner::engine::*;
use cleaner::review::*;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn sandbox(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lc-test-{}-{name}", std::process::id())).join("a").join("b");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::canonicalize(d).unwrap()
}

fn file(p: &Path, bytes: &[u8], age_days: u64) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
    let t = SystemTime::now() - DAY * age_days as u32;
    #[allow(unused_mut)]
    let mut ft = FileTimes::new().set_modified(t).set_accessed(t);
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        ft = ft.set_created(t);
    }
    File::options().write(true).open(p).unwrap().set_times(ft).unwrap();
}

fn cat(root: &Path, use_age: bool) -> Category {
    Category { name: "t".into(), about: "", roots: vec![root.into()], use_age, on_by_default: true, owner: None }
}

fn home() -> PathBuf { PathBuf::from("/nowhere/home") }

#[test]
fn deletes_found_files_and_keeps_the_root() {
    let d = sandbox("basic");
    file(&d.join("t").join("sub").join("old.tmp"), b"12345", 30);
    let s = scan(&cat(&d.join("t"), false), DAY, &home(), &[]);
    assert_eq!((s.files.len(), s.bytes), (1, 5));
    let r = clean(&s, |_, _| {});
    assert_eq!((r.deleted, r.freed), (1, 5));
    assert!(d.join("t").is_dir());
    assert!(!d.join("t").join("sub").exists());
}

#[cfg(windows)] // Only Windows lets a test set the created date.
#[test]
fn keeps_recent_files() {
    let d = sandbox("age");
    file(&d.join("t").join("old.tmp"), b"x", 10);
    file(&d.join("t").join("new.tmp"), b"x", 1);
    let s = scan(&cat(&d.join("t"), true), DAY * 3, &home(), &[]);
    assert_eq!((s.files.len(), s.recent), (1, 1));
    clean(&s, |_, _| {});
    assert!(d.join("t").join("new.tmp").exists());
    assert!(!d.join("t").join("old.tmp").exists());
}

#[test]
fn old_modified_date_alone_is_not_old() {
    // A file created just now with an old modified date, as installers do.
    let d = sandbox("created");
    let p = d.join("t").join("unpacked.dll");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, b"x").unwrap();
    let f = File::options().write(true).open(&p).unwrap();
    f.set_times(FileTimes::new().set_modified(SystemTime::now() - DAY * 400)).unwrap();
    drop(f);
    let m = fs::metadata(&p).unwrap();
    if m.created().ok() == m.modified().ok() {
        return; // Wine does not store a created date, so there is nothing to test there.
    }
    assert_eq!(scan(&cat(&d.join("t"), true), DAY, &home(), &[]).files.len(), 0);
}

#[test]
fn file_changed_after_scan_is_kept() {
    let d = sandbox("changed");
    let p = d.join("t").join("a.tmp");
    file(&p, b"one", 30);
    let s = scan(&cat(&d.join("t"), false), DAY, &home(), &[]);
    fs::write(&p, b"new important text").unwrap();
    let r = clean(&s, |_, _| {});
    assert_eq!((r.deleted, r.changed), (0, 1));
    assert!(p.exists());
}

#[test]
fn personal_folders_are_refused() {
    let d = sandbox("personal");
    let (home, docs) = (d.join("home"), d.join("home").join("Documents"));
    file(&docs.join("sub").join("cv.docx"), b"x", 900);
    file(&home.join("AppData").join("Temp").join("x.tmp"), b"x", 900);
    let personal = vec![docs.clone()];
    for bad in [&docs, &docs.join("sub"), &home, &d] {
        assert!(!root_allowed(bad, &home, &personal), "{bad:?}");
        assert_eq!(scan(&cat(bad, false), DAY, &home, &personal).files.len(), 0);
    }
    assert!(root_allowed(&home.join("AppData").join("Temp"), &home, &personal));
    #[cfg(windows)]
    for bad in [r"\\?\C:\", r"\\?\C:\Windows"] {
        assert!(!root_allowed(Path::new(bad), &home, &personal));
    }
}

#[cfg(unix)]
#[test]
fn links_are_not_followed_even_if_swapped_in_after_the_scan() {
    let d = sandbox("link");
    file(&d.join("keep").join("x.tmp"), b"abc", 30);
    fs::create_dir_all(d.join("t")).unwrap();
    std::os::unix::fs::symlink(d.join("keep"), d.join("t").join("link")).unwrap();
    assert_eq!(scan(&cat(&d.join("t"), false), DAY, &home(), &[]).files.len(), 0);

    let m = fs::metadata(d.join("keep").join("x.tmp")).unwrap();
    let forged = Scan {
        files: vec![Found { path: d.join("t").join("link").join("x.tmp"), root: d.join("t"), size: 3, modified: m.modified().unwrap() }],
        ..Default::default()
    };
    assert_eq!(clean(&forged, |_, _| {}).deleted, 0);
    assert!(d.join("keep").join("x.tmp").exists());
}

#[cfg(windows)]
#[test]
fn files_in_use_are_skipped() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = sandbox("inuse");
    let p = d.join("t").join("busy.tmp");
    file(&p, b"x", 30);
    let _hold = File::options().read(true).share_mode(1).open(&p).unwrap();
    let r = clean(&scan(&cat(&d.join("t"), false), DAY, &home(), &[]), |_, _| {});
    assert_eq!((r.deleted, r.in_use), (0, 1));
    assert!(p.exists());
}

#[test]
fn browser_logins_are_never_in_a_category() {
    let d = sandbox("browser");
    let prof = d.join("Local").join("Google").join("Chrome").join("User Data").join("Default");
    for f in ["Login Data", "History", "Bookmarks", "Preferences"] { file(&prof.join(f), b"x", 900); }
    file(&prof.join("Network").join("Cookies"), b"x", 900);
    file(&prof.join("Cache").join("Cache_Data").join("f_1"), b"x", 900);
    let cats = categories(&d.join("Local"), &d.join("home"), &d.join("Win"), &d.join("PD"));
    assert_eq!(cats.len(), 1);
    let s = scan(&cats[0], DAY, &home(), &[]);
    assert_eq!(s.files.len(), 1);
    clean(&s, |_, _| {});
    for f in ["Login Data", "History", "Bookmarks", "Preferences"] { assert!(prof.join(f).exists()); }
    assert!(prof.join("Network").join("Cookies").exists());
}

#[test]
fn downloads_list_marks_only_true_copies() {
    let d = sandbox("dl");
    file(&d.join("cv.pdf"), b"same", 1);
    file(&d.join("cv (1).pdf"), b"same", 1);
    file(&d.join("cv (2).pdf"), b"diff", 1);
    let l = list_downloads(&d);
    let hint = |n: &str| l.iter().find(|i| i.name == n).unwrap().hint.clone();
    assert_eq!(hint("cv (1).pdf"), "Exact copy of cv.pdf");
    assert_eq!(hint("cv (2).pdf"), "Document");
    assert_eq!(original_name("a (final).pdf"), None);
}

#[test]
fn large_list_skips_software_folders_and_downloads() {
    let d = sandbox("large");
    let big = vec![0u8; 2000];
    for p in ["v.mp4", "node_modules/x.bin", ".git/pack", "AppData/y.bin", "dl/z.iso", "lib.dll"] {
        file(&d.join(p), &big, 1);
    }
    let l = list_large(&[d.clone(), d.clone()], Some(&d.join("dl")), 1000);
    assert_eq!(l.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["v.mp4"]);
}

#[cfg(windows)]
#[test]
fn chosen_item_goes_to_recycle_bin_and_main_folders_do_not() {
    let d = sandbox("bin");
    file(&d.join("a.zip"), b"zip", 1);
    file(&d.join("Main").join("x"), b"x", 1);
    let l = list_downloads(&d);
    let get = |n: &str| l.iter().find(|i| i.name == n).unwrap();
    let main = fs::canonicalize(d.join("Main")).unwrap();
    assert!(recycle(get("Main"), &[main.join("inner")]).is_err());
    assert!(recycle(get("Main"), &[main.clone()]).is_err());
    assert!(main.exists());
    let mut a = get("a.zip").clone();
    // Explorer paths do not carry the \\?\ prefix.
    a.path = PathBuf::from(a.path.to_string_lossy().trim_start_matches(r"\\?\").to_string());
    recycle(&a, &[main]).unwrap();
    assert!(!a.path.exists());
}

