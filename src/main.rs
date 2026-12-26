#![windows_subsystem = "windows"]

mod theme;

use cleaner::engine::{self, human, Category, Report, Scan, DAY};
use cleaner::review::{self, Item};
use cleaner::system;
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use theme::*;

const LARGE: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum Page { Temp, Downloads, Large, Bin, Heat }

struct Row { cat: Category, scan: Scan, on: bool, running: bool }

#[derive(Clone, Copy, PartialEq)]
enum Sort { Size, Oldest, Name }

struct Review { items: Vec<Item>, picked: HashSet<PathBuf>, filter: String, sort: Sort, loading: bool, note: Option<(bool, String)> }

impl Review {
    fn new() -> Self {
        Self { items: vec![], picked: HashSet::new(), filter: String::new(), sort: Sort::Size, loading: true, note: None }
    }
    fn chosen(&self) -> Vec<Item> {
        self.items.iter().filter(|i| self.picked.contains(&i.path)).cloned().collect()
    }
}

#[derive(Default, Clone)]
struct Health { cpu: f32, used: u64, total: u64, apps: Vec<(String, f32, u64)> }

enum Msg {
    Temp(Vec<Row>),
    Cleaned(Report, Vec<&'static str>),
    Downloads(Vec<Item>),
    Large(Vec<Item>),
    Bin(Option<(u64, u64)>),
    Recycled { page: Page, moved: Vec<PathBuf>, bytes: u64, errors: Vec<String> },
    Emptied(bool),
    Health(Health),
    Disk(Option<(u64, u64)>),
}

enum Ask { Recycle(Page, Vec<Item>), EmptyBin(u64, u64) }

struct App {
    page: Page,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    rows: Vec<Row>,
    min_days: u32,
    busy: Option<&'static str>,
    temp_note: Option<String>,
    downloads: Review,
    large: Review,
    bin: Option<(u64, u64)>,
    bin_note: Option<String>,
    moving: bool,
    health: Health,
    health_on: Arc<AtomicBool>,
    disk: Option<(u64, u64)>,
    ask: Option<Ask>,
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 680.0])
            .with_min_inner_size([820.0, 520.0])
            .with_title("Laptop Cleaner")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()),
        ..Default::default()
    };
    eframe::run_native("Laptop Cleaner", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

fn windows_dir() -> PathBuf {
    std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into())
}

/// If the list of programs cannot be read, the answer is "running", so nothing is touched.
fn is_running(exe: &str) -> bool {
    use sysinfo::*;
    let what = RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing());
    let Ok(s) = System::new_with_specifics(what) else { return true };
    let mut names = s.processes().values().map(|p| p.name().to_string_lossy().to_lowercase()).peekable();
    names.peek().is_none() || names.any(|n| n == exe)
}

fn system_disk() -> Option<(u64, u64)> {
    system::disk_space(&dirs::home_dir()?)
}

fn log_path() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("LaptopCleaner").join("cleaning-log.txt"))
}

fn open_log() -> Option<std::io::BufWriter<std::fs::File>> {
    let p = log_path()?;
    std::fs::create_dir_all(p.parent()?).ok()?;
    let f = std::fs::File::options().create(true).append(true).open(p).ok()?;
    Some(std::io::BufWriter::new(f))
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let (tx, rx) = channel();
        let health_on = Arc::new(AtomicBool::new(false));
        let mut app = Self {
            page: Page::Temp, tx, rx, rows: vec![], min_days: 3, busy: None, temp_note: None,
            downloads: Review::new(), large: Review::new(), bin: None, bin_note: None, moving: false,
            health: Health::default(), health_on: health_on.clone(), disk: None, ask: None,
        };
        let ctx = cc.egui_ctx.clone();
        app.scan_temp(&ctx);
        app.scan_downloads(&ctx);
        app.scan_large(&ctx);
        app.check_bin(&ctx);
        app.spawn(&ctx, |tx| watch_health(tx, health_on));
        app
    }

    /// Runs slow work off the window's thread and wakes the window after each result.
    fn spawn(&self, ctx: &egui::Context, job: impl FnOnce(&dyn Fn(Msg)) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            job(&|m| {
                let _ = tx.send(m);
                ctx.request_repaint();
            })
        });
    }

    fn scan_temp(&mut self, ctx: &egui::Context) {
        self.busy = Some("Scanning");
        let days = self.min_days;
        // Keep the user's ticks across scans.
        let ticks: Vec<(String, bool)> = self.rows.iter().map(|r| (r.cat.name.clone(), r.on)).collect();
        self.spawn(ctx, move |send| {
            let (Some(local), Some(home)) = (dirs::data_local_dir(), dirs::home_dir()) else {
                return send(Msg::Temp(vec![]));
            };
            let pd = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| r"C:\ProgramData".into());
            let personal = engine::personal_folders();
            let rows = engine::categories(&local, &home, &windows_dir(), &pd).into_iter().map(|cat| {
                let scan = engine::scan(&cat, DAY * days, &home, &personal);
                let running = cat.owner.is_some_and(|(exe, _)| is_running(exe));
                let on = ticks.iter().find(|t| t.0 == cat.name).map_or(cat.on_by_default, |t| t.1);
                Row { cat, scan, on, running }
            }).collect();
            send(Msg::Temp(rows));
            send(Msg::Disk(system_disk()));
        });
    }

    fn clean_temp(&mut self, ctx: &egui::Context) {
        self.busy = Some("Cleaning");
        self.temp_note = None;
        let jobs: Vec<(Category, Scan)> = self.rows.iter()
            .filter(|r| r.on && !r.running)
            .map(|r| (r.cat.clone(), r.scan.clone()))
            .collect();
        self.spawn(ctx, move |send| {
            let mut total = Report::default();
            let mut opened = vec![];
            let mut log = open_log();
            for (cat, scan) in jobs {
                // The browser may have been opened since the scan.
                if let Some((exe, name)) = cat.owner {
                    if is_running(exe) {
                        opened.push(name);
                        continue;
                    }
                }
                let r = engine::clean(&scan, |p, size| {
                    if let Some(l) = &mut log {
                        let _ = writeln!(l, "deleted\t{size}\t{}", p.display());
                    }
                });
                total.deleted += r.deleted;
                total.freed += r.freed;
                total.in_use += r.in_use;
                total.changed += r.changed;
            }
            send(Msg::Cleaned(total, opened));
        });
    }

    fn scan_downloads(&mut self, ctx: &egui::Context) {
        self.downloads.loading = true;
        self.spawn(ctx, |send| {
            send(Msg::Downloads(dirs::download_dir().map(|d| review::list_downloads(&d)).unwrap_or_default()))
        });
    }

    fn scan_large(&mut self, ctx: &egui::Context) {
        self.large.loading = true;
        self.spawn(ctx, |send| {
            // Personal folders are listed too, because they can live on another drive.
            let roots: Vec<PathBuf> = [
                dirs::home_dir(), dirs::document_dir(), dirs::desktop_dir(), dirs::video_dir(),
                dirs::picture_dir(), dirs::audio_dir(),
            ].into_iter().flatten().collect();
            send(Msg::Large(review::list_large(&roots, dirs::download_dir().as_deref(), LARGE)));
        });
    }

    fn check_bin(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, |send| send(Msg::Bin(system::recycle_bin_size())));
    }

    fn recycle(&mut self, ctx: &egui::Context, page: Page, items: Vec<Item>) {
        self.moving = true;
        self.spawn(ctx, move |send| {
            let mut protected = engine::personal_folders();
            protected.extend(dirs::home_dir().and_then(|h| std::fs::canonicalize(h).ok()));
            let mut log = open_log();
            let (mut moved, mut bytes, mut errors) = (vec![], 0, vec![]);
            for i in items {
                match review::recycle(&i, &protected) {
                    Ok(()) => {
                        if let Some(l) = &mut log {
                            let _ = writeln!(l, "to recycle bin\t{}\t{}", i.size, i.path.display());
                        }
                        bytes += i.size;
                        moved.push(i.path);
                    }
                    Err(why) => errors.push(format!("{}: {why}", i.name)),
                }
            }
            send(Msg::Recycled { page, moved, bytes, errors });
            send(Msg::Bin(system::recycle_bin_size()));
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Temp(rows) => { self.rows = rows; self.busy = None; }
                Msg::Cleaned(r, opened) => {
                    let mut t = if r.deleted == 0 {
                        "Nothing was deleted.".to_string()
                    } else {
                        format!("Freed {} by deleting {}.", human(r.freed), count(r.deleted, "file"))
                    };
                    if r.in_use > 0 {
                        t += &format!(" {} in use or locked by Windows, so left alone.", count(r.in_use, "file"));
                    }
                    if r.changed > 0 {
                        t += &format!(" {} changed since the scan, so kept.", count(r.changed, "file"));
                    }
                    for b in opened {
                        t += &format!(" {b} was open, so its cache was skipped.");
                    }
                    self.temp_note = Some(t);
                    self.scan_temp(ctx);
                }
                Msg::Downloads(v) => fill(&mut self.downloads, v),
                Msg::Large(v) => fill(&mut self.large, v),
                Msg::Bin(b) => self.bin = b,
                Msg::Recycled { page, moved, bytes, errors } => {
                    self.moving = false;
                    for r in [&mut self.downloads, &mut self.large] {
                        r.items.retain(|i| !moved.contains(&i.path));
                        r.picked.retain(|p| !moved.contains(p));
                    }
                    let mut t = String::new();
                    if !moved.is_empty() {
                        t = format!("Moved {} ({}) to the Recycle Bin. Empty the bin to free the space.",
                            count(moved.len() as u64, "item"), human(bytes));
                    }
                    if !errors.is_empty() {
                        t += &format!(" Not moved: {}", errors[..errors.len().min(3)].join("; "));
                        if errors.len() > 3 {
                            t += &format!("; and {} more", errors.len() - 3);
                        }
                    }
                    let r = if page == Page::Downloads { &mut self.downloads } else { &mut self.large };
                    r.note = Some((errors.is_empty(), t.trim().into()));
                    // "Exact copy of ..." may no longer be true, so build the list again.
                    self.scan_downloads(ctx);
                }
                Msg::Emptied(ok) => {
                    self.moving = false;
                    self.bin_note = Some(if ok { "The Recycle Bin is now empty." } else { "Windows could not empty the Recycle Bin." }.into());
                    self.check_bin(ctx);
                    self.spawn(ctx, |send| send(Msg::Disk(system_disk())));
                }
                Msg::Health(h) => self.health = h,
                Msg::Disk(d) => self.disk = d,
            }
        }
    }
}

fn fill(r: &mut Review, items: Vec<Item>) {
    r.items = items;
    r.loading = false;
    let have: HashSet<_> = r.items.iter().map(|i| &i.path).collect();
    r.picked.retain(|p| have.contains(p));
    sort(r);
}

fn sort(r: &mut Review) {
    match r.sort {
        Sort::Size => r.items.sort_by(|a, b| b.size.cmp(&a.size)),
        Sort::Oldest => r.items.sort_by_key(|i| i.modified),
        Sort::Name => r.items.sort_by_key(|i| i.name.to_lowercase()),
    }
}

fn watch_health(send: &dyn Fn(Msg), on: Arc<AtomicBool>) {
    use sysinfo::*;
    let Ok(mut s) = System::new() else { return };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    let mut last = system::cpu_times();
    loop {
        if on.load(Ordering::Relaxed) {
            let now = system::cpu_times();
            let (idle, all) = (now.0.saturating_sub(last.0), now.1.saturating_sub(last.1));
            let cpu = if all == 0 { 0.0 } else { 100.0 * (1.0 - idle as f32 / all as f32) };
            last = now;
            s.refresh_memory();
            s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
            let mut apps: std::collections::HashMap<String, (f32, u64)> = Default::default();
            for p in s.processes().values().filter(|p| p.pid().as_u32() > 4) {
                let e = apps.entry(p.name().to_string_lossy().into_owned()).or_default();
                e.0 += p.cpu_usage() / cores;
                e.1 += p.memory();
            }
            let mut apps: Vec<_> = apps.into_iter().map(|(n, (c, m))| (n, c.min(100.0), m)).collect();
            apps.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)));
            apps.truncate(12);
            send(Msg::Health(Health { cpu, used: s.used_memory(), total: s.total_memory(), apps }));
        }
        std::thread::sleep(Duration::from_millis(if on.load(Ordering::Relaxed) { 2000 } else { 300 }));
    }
}

fn count(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn ago(t: SystemTime) -> String {
    let days = SystemTime::now().duration_since(t).map_or(0, |d| d.as_secs() / 86_400);
    match days {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=59 => format!("{days} days ago"),
        60..=729 => format!("{} months ago", days / 30),
        _ => format!("{} years ago", days / 365),
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        self.health_on.store(self.page == Page::Heat, Ordering::Relaxed);

        egui::Panel::left("nav").exact_size(212.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(14))
            .show(ui, |ui| self.nav(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 28, right: 28, top: 22, bottom: 18 }))
            .show(ui, |ui| match self.page {
                Page::Temp => self.temp_page(ui, &ctx),
                Page::Downloads | Page::Large => self.review_page(ui, &ctx),
                Page::Bin => self.bin_page(ui, &ctx),
                Page::Heat => self.heat_page(ui),
            });
        self.dialog(&ctx);
    }
}

impl App {
    fn nav(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.label(bold("Laptop Cleaner", 18.0));
        ui.add_space(16.0);
        let temp: u64 = self.rows.iter().map(|r| r.scan.bytes).sum();
        let sum = |r: &Review| r.items.iter().map(|i| i.size).sum::<u64>();
        let entries = [
            (Page::Temp, "Temporary files", (!self.rows.is_empty()).then(|| human(temp))),
            (Page::Downloads, "Downloads", (!self.downloads.loading).then(|| human(sum(&self.downloads)))),
            (Page::Large, "Large files", (!self.large.loading).then(|| human(sum(&self.large)))),
            (Page::Bin, "Recycle Bin", self.bin.map(|b| human(b.0))),
            (Page::Heat, "Heat and speed", None),
        ];
        for (page, name, size) in entries {
            if nav_item(ui, self.page == page, name, size.as_deref().unwrap_or("")).clicked() {
                self.page = page;
                if page == Page::Bin {
                    let ctx = ui.ctx().clone();
                    self.check_bin(&ctx);
                }
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if let Some((free, total)) = self.disk {
                ui.label(small(&format!("{} free of {}", human(free), human(total))));
                ui.add_space(2.0);
                bar(ui, 1.0 - free as f32 / total.max(1) as f32, ui.available_width(), 6.0);
                ui.add_space(2.0);
                ui.label(small("Main drive"));
            }
        });
    }

    fn temp_page(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        title(ui, "Temporary files", "Safe to delete. Files that are in use are skipped.");
        let idle = self.busy.is_none();
        let picked: u64 = self.rows.iter().filter(|r| r.on && !r.running).map(|r| r.scan.bytes).sum();
        ui.horizontal(|ui| {
            let text = match self.busy {
                Some(b) => format!("{b}..."),
                None if picked == 0 => "Nothing to clean".into(),
                None => format!("Clean {}", human(picked)),
            };
            if primary(ui, idle && picked > 0, &text).clicked() {
                self.clean_temp(ctx);
            }
            if ui.add_enabled(idle, secondary("Scan again")).clicked() {
                self.temp_note = None;
                self.scan_temp(ctx);
            }
            if !idle {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let before = self.min_days;
                ui.add_enabled_ui(idle, |ui| {
                    egui::ComboBox::from_id_salt("age").width(90.0).selected_text(count(self.min_days as u64, "day")).show_ui(ui, |ui| {
                        for d in [1, 3, 7, 30] {
                            ui.selectable_value(&mut self.min_days, d, count(d as u64, "day"));
                        }
                    });
                });
                ui.label("Only files older than");
                if before != self.min_days {
                    self.temp_note = None;
                    self.scan_temp(ctx);
                }
            });
        });
        ui.add_space(10.0);
        if let Some(n) = &self.temp_note {
            note(ui, true, n);
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for r in &mut self.rows {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut off = false;
                        ui.add_enabled(idle && !r.running, egui::Checkbox::without_text(if r.running { &mut off } else { &mut r.on }));
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 130.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(bold(&r.cat.name, 15.0));
                            ui.label(small(r.cat.about));
                            if let (true, Some((_, name))) = (r.running, r.cat.owner) {
                                ui.label(RichText::new(format!("Close {name} fully, then scan again to clean this")).size(13.0).color(WARN));
                            } else if r.scan.no_access > 0 {
                                ui.label(small("Some folders here need administrator rights and are not counted"));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                    ui.label(bold(&human(r.scan.bytes), 15.0));
                                    ui.label(small(&count(r.scan.files.len() as u64, "file")));
                                });
                            });
                        });
                    });
                });
            }
            if log_path().is_some_and(|p| p.exists()) && ui.link("See everything this app has deleted").clicked() {
                system::open(&log_path().unwrap().display().to_string());
            }
        });
    }

    fn review_page(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let page = self.page;
        if page == Page::Downloads {
            title(ui, "Downloads", "You decide here. Tick what you no longer need. It goes to the Recycle Bin first.");
        } else {
            title(ui, "Large files", "Files over 100 MB in your folders. Tick only the ones you recognise and do not need.");
        }
        let moving = self.moving;
        let mut rescan = false;
        let r = if page == Page::Downloads { &mut self.downloads } else { &mut self.large };
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut r.filter).hint_text("Find by name").desired_width(220.0).margin(egui::Margin::symmetric(8, 6)));
            let before = r.sort;
            for (s, t) in [(Sort::Size, "Largest"), (Sort::Oldest, "Oldest"), (Sort::Name, "Name")] {
                ui.selectable_value(&mut r.sort, s, t);
            }
            if before != r.sort {
                sort(r);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                rescan = ui.add_enabled(!r.loading && !moving, secondary("Scan again")).clicked();
                if r.loading {
                    ui.spinner();
                }
            });
        });
        ui.add_space(8.0);
        if let Some((ok, n)) = &r.note {
            note(ui, *ok, n);
        }

        let needle = r.filter.to_lowercase();
        let shown: Vec<usize> = (0..r.items.len()).filter(|&i| r.items[i].name.to_lowercase().contains(&needle)).collect();
        let list_h = ui.available_height() - 58.0;
        egui::Frame::new().fill(Color32::WHITE).stroke(LINE_STROKE).corner_radius(8).inner_margin(4).show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), list_h - 8.0));
            if shown.is_empty() {
                ui.centered_and_justified(|ui| ui.label(small(if r.loading { "Looking through your files..." } else { "Nothing to show" })));
                return;
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().max_height(list_h - 8.0).auto_shrink(false).show_rows(ui, 46.0, shown.len(), |ui, range| {
                for &i in &shown[range] {
                    let item = &r.items[i];
                    let mut on = r.picked.contains(&item.path);
                    let was = on;
                    if file_row(ui, item, &mut on, &ago(item.modified)) {
                        system::show_in_explorer(&item.path);
                    }
                    if on != was {
                        if on { r.picked.insert(item.path.clone()); } else { r.picked.remove(&item.path); }
                    }
                }
            });
        });
        ui.add_space(10.0);
        let chosen = r.chosen();
        let bytes: u64 = chosen.iter().map(|i| i.size).sum();
        let mut ask = None;
        ui.horizontal(|ui| {
            if chosen.is_empty() {
                ui.label(small("Nothing is ticked. Files stay where they are."));
            } else {
                ui.label(bold(&format!("{} ticked, {}", chosen.len(), human(bytes)), 15.0));
                if ui.link("Untick all").clicked() {
                    r.picked.clear();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let t = if moving { "Moving..." } else { "Move to Recycle Bin" };
                if primary(ui, !chosen.is_empty() && !moving, t).clicked() {
                    ask = Some(Ask::Recycle(page, chosen));
                }
            });
        });
        if ask.is_some() {
            self.ask = ask;
        }
        if rescan && page == Page::Downloads {
            self.scan_downloads(ctx);
        } else if rescan {
            self.scan_large(ctx);
        }
    }

    fn bin_page(&mut self, ui: &mut Ui, _ctx: &egui::Context) {
        title(ui, "Recycle Bin", "Deleted files wait here and still take up space until you empty it.");
        if let Some(n) = &self.bin_note {
            note(ui, true, n);
        }
        card(ui, |ui| match self.bin {
            None => { ui.label("Windows did not report the Recycle Bin's size."); }
            Some((_, 0)) => { ui.label("The Recycle Bin is empty."); }
            Some((bytes, n)) => {
                ui.label(bold(&human(bytes), 28.0));
                ui.label(small(&format!("{} on all drives", count(n, "item"))));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(secondary("Look inside")).clicked() {
                        system::open("shell:RecycleBinFolder");
                    }
                    let t = if self.moving { "Emptying..." } else { "Empty Recycle Bin" };
                    if primary(ui, !self.moving, t).clicked() {
                        self.ask = Some(Ask::EmptyBin(bytes, n));
                    }
                });
            }
        });
    }

    fn heat_page(&mut self, ui: &mut Ui) {
        title(ui, "Heat and speed", "Heat comes from programs working the processor, not from full storage. These are the busiest now.");
        let h = &self.health;
        ui.columns(2, |c| {
            card(&mut c[0], |ui| {
                ui.label(small("Processor in use"));
                ui.label(bold(&format!("{:.0}%", h.cpu), 26.0));
                bar(ui, h.cpu / 100.0, ui.available_width(), 6.0);
            });
            card(&mut c[1], |ui| {
                ui.label(small("Memory in use"));
                ui.label(bold(&format!("{} of {}", human(h.used), human(h.total)), 26.0));
                bar(ui, h.used as f32 / h.total.max(1) as f32, ui.available_width(), 6.0);
            });
        });
        ui.horizontal(|ui| {
            if primary(ui, true, "Close a program in Task Manager").clicked() {
                system::open(&windows_dir().join("System32").join("Taskmgr.exe").display().to_string());
            }
            if ui.add(secondary("Choose what starts with Windows")).clicked() {
                system::open("ms-settings:startupapps");
            }
        });
        ui.add_space(10.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            card(ui, |ui| {
                if h.apps.is_empty() {
                    ui.label(small("Measuring..."));
                }
                for (name, cpu, mem) in &h.apps {
                    ui.horizontal(|ui| {
                        ui.set_height(26.0);
                        let w = ui.available_width();
                        ui.allocate_ui_with_layout(egui::vec2(w - 330.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.set_min_width(w - 330.0);
                            ui.add(egui::Label::new(name).truncate());
                        });
                        bar(ui, cpu / 100.0, 120.0, 6.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_sized([80.0, 20.0], egui::Label::new(small(&human(*mem))).halign(Align::Max));
                            ui.add_sized([70.0, 20.0], egui::Label::new(format!("{cpu:.1}%")).halign(Align::Max));
                        });
                    });
                }
            });
            ui.label(small("If it stays hot while nothing is busy, clear dust from the vents, use it on a hard surface, and have the fan checked."));
        });
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = &self.ask else { return };
        let (head, body, names, yes) = match ask {
            Ask::Recycle(_, v) => (
                format!("Move {} to the Recycle Bin?", count(v.len() as u64, "item")),
                "You can restore them from the Recycle Bin until you empty it.".to_string(),
                v.iter().map(|i| format!("{}  ({})", i.name, human(i.size))).collect::<Vec<_>>(),
                "Move to Recycle Bin",
            ),
            Ask::EmptyBin(b, n) => (
                "Empty the Recycle Bin?".into(),
                format!("This permanently deletes {} ({}) on all drives. It cannot be undone.", count(*n, "item"), human(*b)),
                vec![],
                "Delete permanently",
            ),
        };
        let (mut go, mut close) = (false, false);
        let out = egui::Modal::new(egui::Id::unique("ask"))
            .frame(egui::Frame::new().fill(Color32::WHITE).corner_radius(10).inner_margin(22))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(bold(&head, 18.0));
                ui.add_space(4.0);
                ui.label(&body);
                ui.add_space(8.0);
                if !names.is_empty() {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for n in &names {
                            ui.add(egui::Label::new(small(n)).truncate());
                        }
                    });
                    ui.add_space(10.0);
                }
                ui.horizontal(|ui| {
                    close = ui.add(secondary("Cancel")).clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| go = primary(ui, true, yes).clicked());
                });
            });
        if go {
            match self.ask.take() {
                Some(Ask::Recycle(page, items)) => self.recycle(ctx, page, items),
                Some(Ask::EmptyBin(..)) => {
                    self.moving = true;
                    self.spawn(ctx, |send| send(Msg::Emptied(system::empty_recycle_bin())));
                }
                None => {}
            }
        } else if close || out.should_close() {
            self.ask = None;
        }
    }
}
