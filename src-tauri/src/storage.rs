//! File sizes ("Custom functions" in Settings): what takes up space on the
//! owner's drives, sorted into categories, with the installed games found
//! through their launchers.
//!
//! Read-only, always: Elise never deletes, moves or uninstalls anything (the
//! owner's rule). The only action is opening a folder in File Explorer.
//!
//! Speed: one parallel walk per drive (rayon, half the cores). Every directory
//! is read once; on Windows the size comes with the directory listing, so no
//! file is opened. Each directory's numbers are added up locally and merged
//! into the shared totals once, which keeps the threads from waiting on locks.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Files below this size never make a "biggest" list, so they skip the heaps.
const BIG_ENOUGH: u64 = 5 * 1024 * 1024;
const TOP_FILES: usize = 200;
const TOP_PER_CATEGORY: usize = 100;
const TOP_FOLDERS: usize = 60;
/// Folder totals are kept this deep below the drive root.
const FOLDER_DEPTH: usize = 7;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Cat {
    Games,
    Videos,
    Images,
    Music,
    Archives,
    Installers,
    Documents,
    Development,
    Apps,
    Caches,
    System,
    Other,
}

pub const CATS: [Cat; 12] = [
    Cat::Games,
    Cat::Videos,
    Cat::Images,
    Cat::Music,
    Cat::Archives,
    Cat::Installers,
    Cat::Documents,
    Cat::Development,
    Cat::Apps,
    Cat::Caches,
    Cat::System,
    Cat::Other,
];

fn cat_index(c: Cat) -> usize {
    CATS.iter().position(|x| *x == c).unwrap()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub letter: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Last modified, unix seconds.
    pub modified: Option<i64>,
    pub category: Cat,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub name: String,
    /// "Steam", "Epic", "Riot", "EA", "Ubisoft", "GOG" or "Xbox".
    pub launcher: String,
    pub path: String,
    pub size: u64,
    pub app_id: Option<String>,
    /// Unix seconds (Steam only).
    pub last_played: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatTotal {
    pub category: Cat,
    pub size: u64,
    pub files: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hint {
    pub text: String,
    pub size: u64,
    /// Category the hint is about, so the UI can open that list.
    pub category: Option<Cat>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub finished_at: i64,
    pub duration_ms: u64,
    pub drives: Vec<Drive>,
    pub scanned: Vec<String>,
    pub files: u64,
    pub bytes: u64,
    /// Folders that couldn't be read (no permission).
    pub skipped: u64,
    pub categories: Vec<CatTotal>,
    pub biggest_files: Vec<Item>,
    pub biggest_folders: Vec<Item>,
    pub by_category: HashMap<String, Vec<Item>>,
    pub games: Vec<Game>,
    pub hints: Vec<Hint>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub files: u64,
    pub bytes: u64,
    pub drive: String,
}

// ---------------------------------------------------------------- drives

#[cfg(windows)]
pub fn drives() -> Vec<Drive> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
    let mut out = vec![];
    for l in b'A'..=b'Z' {
        let root = format!("{}:\\", l as char);
        let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
        let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        // 2 = removable, 3 = fixed; skip CD drives, network shares, RAM disks.
        if kind != 2 && kind != 3 {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None) }.is_ok() && total > 0 {
            out.push(Drive { letter: (l as char).to_string(), total, free, removable: kind == 2 });
        }
    }
    out
}

#[cfg(not(windows))]
pub fn drives() -> Vec<Drive> {
    vec![]
}

// ---------------------------------------------------------------- games

fn quoted_pairs(text: &str) -> Vec<(String, String)> {
    // Valve's KeyValues: lines like   "name"		"Some Game"
    text.lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split('"').collect();
            (parts.len() >= 5).then(|| (parts[1].to_string(), parts[3].replace("\\\\", "\\")))
        })
        .collect()
}

fn steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(out) = std::process::Command::new("reg")
            .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
            .creation_flags(0x0800_0000)
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Some(line) = s.lines().find(|l| l.contains("SteamPath")) {
                if let Some(p) = line.split("REG_SZ").nth(1) {
                    let p = PathBuf::from(p.trim().replace('/', "\\"));
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    let d = PathBuf::from(r"C:\Program Files (x86)\Steam");
    d.exists().then_some(d)
}

pub fn steam_games(root: &Path) -> Vec<Game> {
    let mut libs = vec![root.to_path_buf()];
    if let Ok(t) = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
        for (k, v) in quoted_pairs(&t) {
            if k == "path" {
                let p = PathBuf::from(v);
                if !libs.iter().any(|x| x.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
                    libs.push(p);
                }
            }
        }
    }
    let mut games = vec![];
    for lib in libs {
        let apps = lib.join("steamapps");
        let Ok(rd) = fs::read_dir(&apps) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = fs::read_to_string(e.path()) else { continue };
            let kv: HashMap<String, String> = quoted_pairs(&t).into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
            let (Some(name), Some(dir)) = (kv.get("name"), kv.get("installdir")) else { continue };
            if kv.get("appid").map(String::as_str) == Some("228980") {
                continue; // Steamworks Common Redistributables
            }
            games.push(Game {
                name: name.clone(),
                launcher: "Steam".into(),
                path: apps.join("common").join(dir).to_string_lossy().to_string(),
                size: kv.get("sizeondisk").and_then(|s| s.parse().ok()).unwrap_or(0),
                app_id: kv.get("appid").cloned(),
                last_played: kv.get("lastplayed").and_then(|s| s.parse().ok()).filter(|t: &i64| *t > 0),
            });
        }
    }
    games
}

fn epic_games() -> Vec<Game> {
    let dir = PathBuf::from(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    rd.flatten()
        .filter(|e| e.path().extension().map_or(false, |x| x.eq_ignore_ascii_case("item")))
        .filter_map(|e| {
            let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()?;
            Some(Game {
                name: v.get("DisplayName")?.as_str()?.to_string(),
                launcher: "Epic".into(),
                path: v.get("InstallLocation")?.as_str()?.replace('/', "\\"),
                size: v.get("InstallSize").and_then(|s| s.as_u64()).unwrap_or(0),
                app_id: v.get("AppName").and_then(|s| s.as_str()).map(str::to_string),
                last_played: None,
            })
        })
        .collect()
}

/// Launchers that keep each game in its own folder under a known place.
fn folder_games(drives: &[String]) -> Vec<Game> {
    let places: [(&str, &str); 8] = [
        ("Riot Games", "Riot"),
        ("EA Games", "EA"),
        (r"Program Files\EA Games", "EA"),
        (r"Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games", "Ubisoft"),
        ("GOG Games", "GOG"),
        (r"Program Files (x86)\GOG Galaxy\Games", "GOG"),
        ("XboxGames", "Xbox"),
        (r"Program Files\ModifiableWindowsApps", "Xbox"),
    ];
    let mut out = vec![];
    for d in drives {
        for (rel, launcher) in places {
            let base = PathBuf::from(format!("{d}:\\")).join(rel);
            let Ok(rd) = fs::read_dir(&base) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                // The launchers' own folders aren't games ("Riot Client", "Riot Client.old", ...).
                let lc = name.to_lowercase();
                if !e.file_type().map_or(false, |t| t.is_dir()) || lc.starts_with("riot client") || lc == "gamesave" {
                    continue;
                }
                out.push(Game { name, launcher: launcher.into(), path: e.path().to_string_lossy().to_string(), size: 0, app_id: None, last_played: None });
            }
        }
    }
    out
}

pub fn find_games(drives: &[String]) -> Vec<Game> {
    let mut g = steam_root().map(|r| steam_games(&r)).unwrap_or_default();
    g.extend(epic_games());
    g.extend(folder_games(drives));
    // The same folder can show up twice (e.g. an Epic game under "EA Games").
    let mut seen = std::collections::HashSet::new();
    g.retain(|x| seen.insert(x.path.to_lowercase()));
    g
}

// ---------------------------------------------------------------- classification

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ctx {
    None,
    Game(usize),
    Dev,
    System,
    Apps,
    Caches,
    Downloads,
}

const DEV_DIRS: [&str; 12] = ["node_modules", ".git", ".venv", "venv", "__pycache__", ".gradle", ".next", ".nuxt", ".cargo", ".rustup", ".npm", ".m2"];
const CACHE_DIRS: [&str; 7] = ["cache", "cache2", "code cache", "gpucache", "shadercache", "crashpad", "crashdumps"];

/// What a directory is, from its name and place (children inherit it).
fn dir_ctx(path: &Path, name_lc: &str, depth: usize, parent: Ctx, games: &HashMap<String, usize>) -> Ctx {
    if let Some(i) = games.get(&path.to_string_lossy().to_lowercase()) {
        return Ctx::Game(*i);
    }
    if matches!(parent, Ctx::Game(_) | Ctx::Dev | Ctx::System) {
        return parent;
    }
    if DEV_DIRS.contains(&name_lc) || (name_lc == "target" && path.parent().map_or(false, |p| p.join("Cargo.toml").exists())) {
        return Ctx::Dev;
    }
    if depth == 1 && name_lc == "windows" {
        return Ctx::System;
    }
    if CACHE_DIRS.contains(&name_lc) || (name_lc == "temp" && depth >= 2) {
        return Ctx::Caches;
    }
    if depth == 1 && matches!(name_lc, "program files" | "program files (x86)" | "programdata") {
        return Ctx::Apps;
    }
    if name_lc == "programs" && path.parent().map_or(false, |p| p.file_name().map_or(false, |n| n.eq_ignore_ascii_case("local"))) {
        return Ctx::Apps;
    }
    if name_lc == "downloads" && parent == Ctx::None {
        return Ctx::Downloads;
    }
    parent
}

fn ext_cat(name_lc: &str) -> Option<Cat> {
    let ext = name_lc.rsplit_once('.').map(|(_, e)| e)?;
    Some(match ext {
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "ts" | "m2ts" => Cat::Videos,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "tif" | "tiff" | "raw" | "cr2" | "nef" | "psd" | "svg" => Cat::Images,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" => Cat::Music,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "img" | "cab" => Cat::Archives,
        "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" => Cat::Installers,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "txt" | "md" | "epub" | "rtf" | "csv" => Cat::Documents,
        _ => return None,
    })
}

fn file_cat(ctx: Ctx, name_lc: &str, depth: usize) -> Cat {
    match ctx {
        Ctx::Game(_) => Cat::Games,
        Ctx::Dev => Cat::Development,
        Ctx::System => Cat::System,
        Ctx::Apps => Cat::Apps,
        Ctx::Caches => Cat::Caches,
        Ctx::Downloads | Ctx::None => {
            if depth == 1 && matches!(name_lc, "pagefile.sys" | "hiberfil.sys" | "swapfile.sys") {
                return Cat::System;
            }
            if ctx == Ctx::Downloads && name_lc.ends_with(".exe") {
                return Cat::Installers;
            }
            ext_cat(name_lc).unwrap_or(Cat::Other)
        }
    }
}

// ---------------------------------------------------------------- the walk

struct Shared {
    games: HashMap<String, usize>,
    files: AtomicU64,
    bytes: AtomicU64,
    skipped: AtomicU64,
    cancel: Arc<AtomicBool>,
    totals: Mutex<[(u64, u64); 12]>,
    game_sizes: Mutex<Vec<u64>>,
    folders: Mutex<HashMap<String, u64>>,
    top: Mutex<BinaryHeap<Reverse<(u64, String, Cat, Option<i64>)>>>,
    top_cat: Mutex<Vec<BinaryHeap<Reverse<(u64, String, Option<i64>)>>>>,
    downloads_installers: Mutex<(u64, u64)>,
}

fn push_top<T: Ord>(heap: &mut BinaryHeap<Reverse<T>>, item: T, cap: usize) {
    heap.push(Reverse(item));
    if heap.len() > cap {
        heap.pop();
    }
}

fn unix(t: SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

fn walk<'s>(sh: &'s Shared, dir: PathBuf, depth: usize, ctx: Ctx, scope: &rayon::Scope<'s>) {
    if sh.cancel.load(Ordering::Relaxed) {
        return;
    }
    let Ok(rd) = fs::read_dir(&dir) else {
        sh.skipped.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let mut local = [(0u64, 0u64); 12];
    let mut own = 0u64;
    let mut big: Vec<(u64, String, Cat, Option<i64>)> = vec![];
    let mut dl = (0u64, 0u64);
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue; // links and junctions point at things counted elsewhere
        }
        let name = e.file_name().to_string_lossy().to_lowercase();
        if ft.is_dir() {
            if depth == 0 && matches!(name.as_str(), "$recycle.bin" | "system volume information" | "$windows.~bt" | "$winreagent") {
                continue;
            }
            let path = e.path();
            let c = dir_ctx(&path, &name, depth + 1, ctx, &sh.games);
            scope.spawn(move |s| walk(sh, path, depth + 1, c, s));
        } else if let Ok(md) = e.metadata() {
            let size = md.len();
            let cat = file_cat(ctx, &name, depth + 1);
            let i = cat_index(cat);
            local[i].0 += size;
            local[i].1 += 1;
            own += size;
            if cat == Cat::Installers && ctx == Ctx::Downloads {
                dl.0 += size;
                dl.1 += 1;
            }
            if size >= BIG_ENOUGH {
                big.push((size, e.path().to_string_lossy().to_string(), cat, md.modified().ok().and_then(unix)));
            }
        }
    }
    let n: u64 = local.iter().map(|x| x.1).sum();
    sh.files.fetch_add(n, Ordering::Relaxed);
    sh.bytes.fetch_add(own, Ordering::Relaxed);
    if own == 0 && big.is_empty() {
        return;
    }
    {
        let mut t = sh.totals.lock().unwrap();
        for (k, v) in local.iter().enumerate() {
            t[k].0 += v.0;
            t[k].1 += v.1;
        }
    }
    if let Ctx::Game(gi) = ctx {
        sh.game_sizes.lock().unwrap()[gi] += own;
    }
    if dl.1 > 0 {
        let mut d = sh.downloads_installers.lock().unwrap();
        d.0 += dl.0;
        d.1 += dl.1;
    }
    {
        // This folder's files count for it and for every folder above it.
        let mut f = sh.folders.lock().unwrap();
        let mut p: Option<&Path> = Some(&dir);
        let mut d = depth;
        while let Some(x) = p {
            if d == 0 {
                break;
            }
            if d <= FOLDER_DEPTH {
                *f.entry(x.to_string_lossy().to_string()).or_default() += own;
            }
            p = x.parent();
            d -= 1;
        }
    }
    if !big.is_empty() {
        let mut top = sh.top.lock().unwrap();
        let mut tc = sh.top_cat.lock().unwrap();
        for (size, path, cat, m) in big {
            push_top(&mut tc[cat_index(cat)], (size, path.clone(), m), TOP_PER_CATEGORY);
            push_top(&mut top, (size, path, cat, m), TOP_FILES);
        }
    }
}

fn name_of(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// Biggest folders worth showing: a folder that's almost all one subfolder
/// (C:\Users when everything is in C:\Users\you\Videos) gives its place to
/// that subfolder, so the list points at where the space really is.
pub fn biggest_folders(sizes: &HashMap<String, u64>, n: usize) -> Vec<(String, u64)> {
    let mut by_parent: HashMap<String, u64> = HashMap::new();
    for (p, s) in sizes {
        if let Some(parent) = Path::new(p).parent() {
            let e = by_parent.entry(parent.to_string_lossy().to_string()).or_default();
            *e = (*e).max(*s);
        }
    }
    let mut v: Vec<(String, u64)> = sizes
        .iter()
        .filter(|(p, s)| {
            let depth = Path::new(p).components().count();
            depth >= 3 && by_parent.get(*p).map_or(true, |biggest_child| (*biggest_child as f64) < 0.8 * (**s as f64))
        })
        .map(|(p, s)| (p.clone(), *s))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    // Don't list a folder inside one that's already listed.
    let mut out: Vec<(String, u64)> = vec![];
    for (p, s) in v {
        let lp = p.to_lowercase();
        if out.iter().any(|(q, _)| lp.starts_with(&format!("{}\\", q.to_lowercase()))) {
            continue;
        }
        out.push((p, s));
        if out.len() >= n {
            break;
        }
    }
    out
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1_073_741_824.0)
}

pub fn scan(letters: &[String], cancel: Arc<AtomicBool>, progress: impl Fn(Progress) + Send + Sync) -> Result<ScanResult, String> {
    let t0 = Instant::now();
    let all_drives = drives();
    let letters: Vec<String> = letters.iter().map(|l| l.trim_end_matches([':', '\\']).to_uppercase()).filter(|l| all_drives.iter().any(|d| &d.letter == l)).collect();
    if letters.is_empty() {
        return Err("Pick at least one drive.".into());
    }
    let mut games = find_games(&letters);
    games.retain(|g| letters.iter().any(|l| g.path.to_uppercase().starts_with(&format!("{l}:"))));
    let sh = Shared {
        games: games.iter().enumerate().map(|(i, g)| (g.path.to_lowercase(), i)).collect(),
        files: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        skipped: AtomicU64::new(0),
        cancel,
        totals: Mutex::new([(0, 0); 12]),
        game_sizes: Mutex::new(vec![0; games.len()]),
        folders: Mutex::new(HashMap::new()),
        top: Mutex::new(BinaryHeap::new()),
        top_cat: Mutex::new((0..12).map(|_| BinaryHeap::new()).collect()),
        downloads_installers: Mutex::new((0, 0)),
    };
    let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(2, 12);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().map_err(|e| e.to_string())?;
    let done = AtomicBool::new(false);
    let current = Mutex::new(String::new());
    std::thread::scope(|ts| {
        ts.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                progress(Progress { files: sh.files.load(Ordering::Relaxed), bytes: sh.bytes.load(Ordering::Relaxed), drive: current.lock().unwrap().clone() });
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        for l in &letters {
            *current.lock().unwrap() = format!("{l}:");
            let root = PathBuf::from(format!("{l}:\\"));
            let shr = &sh;
            pool.install(|| rayon::scope(|s| walk(shr, root, 0, Ctx::None, s)));
        }
        done.store(true, Ordering::Relaxed);
    });
    if sh.cancel.load(Ordering::Relaxed) {
        return Err("Scan stopped.".into());
    }

    let totals = sh.totals.into_inner().unwrap();
    let sizes = sh.game_sizes.into_inner().unwrap();
    for (g, s) in games.iter_mut().zip(sizes) {
        if s > 0 {
            g.size = s;
        }
    }
    games.retain(|g| g.size > 0);
    games.sort_by(|a, b| b.size.cmp(&a.size));

    let to_items = |heap: BinaryHeap<Reverse<(u64, String, Option<i64>)>>, cat: Cat| -> Vec<Item> {
        let mut v: Vec<Item> = heap.into_iter().map(|Reverse((size, path, modified))| Item { name: name_of(&path), path, size, modified, category: cat }).collect();
        v.sort_by(|a, b| b.size.cmp(&a.size));
        v
    };
    let mut by_category = HashMap::new();
    for (i, heap) in sh.top_cat.into_inner().unwrap().into_iter().enumerate() {
        let items = to_items(heap, CATS[i]);
        if !items.is_empty() {
            by_category.insert(serde_json::to_value(CATS[i]).unwrap().as_str().unwrap().to_string(), items);
        }
    }
    let mut biggest_files: Vec<Item> = sh
        .top
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|Reverse((size, path, category, modified))| Item { name: name_of(&path), path, size, modified, category })
        .collect();
    biggest_files.sort_by(|a, b| b.size.cmp(&a.size));
    let folders = sh.folders.into_inner().unwrap();
    let biggest_folders: Vec<Item> = biggest_folders(&folders, TOP_FOLDERS)
        .into_iter()
        .map(|(path, size)| {
            let ctx_cat = games.iter().find(|g| path.to_lowercase().starts_with(&g.path.to_lowercase())).map(|_| Cat::Games).unwrap_or(Cat::Other);
            Item { name: name_of(&path), path, size, modified: None, category: ctx_cat }
        })
        .collect();

    let mut hints = vec![];
    let (dl_size, dl_n) = sh.downloads_installers.into_inner().unwrap();
    if dl_n > 0 && dl_size > 200 * 1024 * 1024 {
        hints.push(Hint { text: format!("{dl_n} installers in Downloads take {}", gb(dl_size)), size: dl_size, category: Some(Cat::Installers) });
    }
    let dev = totals[cat_index(Cat::Development)].0;
    if dev > 1024 * 1024 * 1024 {
        hints.push(Hint { text: format!("Development folders (node_modules, build output, ...) take {}; most can be rebuilt", gb(dev)), size: dev, category: Some(Cat::Development) });
    }
    let caches = totals[cat_index(Cat::Caches)].0;
    if caches > 1024 * 1024 * 1024 {
        hints.push(Hint { text: format!("Caches and temporary files take {}", gb(caches)), size: caches, category: Some(Cat::Caches) });
    }
    let now = unix(SystemTime::now()).unwrap_or(0);
    let stale: Vec<&Game> = games.iter().filter(|g| g.last_played.map_or(false, |t| now - t > 180 * 86400)).collect();
    if !stale.is_empty() {
        let s: u64 = stale.iter().map(|g| g.size).sum();
        hints.push(Hint { text: format!("{} {} not played in 6 months {} {}", stale.len(), if stale.len() == 1 { "game" } else { "games" }, if stale.len() == 1 { "takes" } else { "take" }, gb(s)), size: s, category: Some(Cat::Games) });
    }

    let mut categories: Vec<CatTotal> = CATS.iter().enumerate().map(|(i, c)| CatTotal { category: *c, size: totals[i].0, files: totals[i].1 }).filter(|c| c.size > 0).collect();
    categories.sort_by(|a, b| b.size.cmp(&a.size));
    Ok(ScanResult {
        finished_at: now,
        duration_ms: t0.elapsed().as_millis() as u64,
        drives: all_drives,
        scanned: letters,
        files: sh.files.load(Ordering::Relaxed),
        bytes: sh.bytes.load(Ordering::Relaxed),
        skipped: sh.skipped.load(Ordering::Relaxed),
        categories,
        biggest_files,
        biggest_folders,
        by_category,
        games,
        hints,
    })
}

// ---------------------------------------------------------------- saved result, actions

pub fn save(dir: &Path, r: &ScanResult) -> Result<(), String> {
    fs::write(dir.join("storage-scan.json"), serde_json::to_string(r).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn load(dir: &Path) -> Option<ScanResult> {
    serde_json::from_str(&fs::read_to_string(dir.join("storage-scan.json")).ok()?).ok()
}

/// Open File Explorer with the item selected.
pub fn show(path: &str) -> Result<(), String> {
    if !Path::new(path).exists() {
        return Err("It isn't there any more.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify() {
        assert_eq!(ext_cat("clip.MKV".to_lowercase().as_str()), Some(Cat::Videos));
        assert_eq!(file_cat(Ctx::Downloads, "setup.exe", 4), Cat::Installers);
        assert_eq!(file_cat(Ctx::None, "setup.exe", 4), Cat::Other);
        assert_eq!(file_cat(Ctx::None, "pagefile.sys", 1), Cat::System);
        assert_eq!(file_cat(Ctx::Game(0), "movie.mp4", 5), Cat::Games);
        let g: HashMap<String, usize> = [("d:\\games\\foo".to_string(), 0)].into();
        assert_eq!(dir_ctx(Path::new("D:\\Games\\Foo"), "foo", 2, Ctx::Apps, &g), Ctx::Game(0));
        assert_eq!(dir_ctx(Path::new("C:\\x\\node_modules"), "node_modules", 2, Ctx::None, &g), Ctx::Dev);
        assert_eq!(dir_ctx(Path::new("C:\\Windows"), "windows", 1, Ctx::None, &g), Ctx::System);
        assert_eq!(dir_ctx(Path::new("C:\\Users\\a\\Downloads"), "downloads", 3, Ctx::None, &g), Ctx::Downloads);
    }

    #[test]
    fn steam_manifests() {
        let root = std::env::temp_dir().join(format!("elise-steam-{}", std::process::id()));
        let lib2 = root.join("lib2");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(lib2.join("steamapps")).unwrap();
        fs::write(root.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}", lib2.to_string_lossy().replace('\\', "\\\\"))).unwrap();
        fs::write(lib2.join("steamapps/appmanifest_10.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"10\"\n\t\"name\"\t\t\"Some Game\"\n\t\"installdir\"\t\t\"SomeGame\"\n\t\"LastPlayed\"\t\t\"1700000000\"\n\t\"SizeOnDisk\"\t\t\"123\"\n}").unwrap();
        fs::write(lib2.join("steamapps/appmanifest_228980.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"228980\"\n\t\"name\"\t\t\"Steamworks Common Redistributables\"\n\t\"installdir\"\t\t\"Steamworks Shared\"\n}").unwrap();
        let g = steam_games(&root);
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].name, "Some Game");
        assert_eq!(g[0].app_id.as_deref(), Some("10"));
        assert_eq!(g[0].last_played, Some(1_700_000_000));
        assert!(g[0].path.ends_with("SomeGame"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folders_point_at_the_space() {
        let s: HashMap<String, u64> = [
            ("C:\\Users".into(), 100),
            ("C:\\Users\\a".into(), 98),
            ("C:\\Users\\a\\Videos".into(), 90),
            ("C:\\Users\\a\\Videos\\Trip".into(), 40),
            ("C:\\Users\\a\\Videos\\Other".into(), 40),
            ("C:\\Games".into(), 50),
            ("C:\\Games\\Big".into(), 49),
        ]
        .into();
        let v = biggest_folders(&s, 10);
        let names: Vec<&str> = v.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names[0], "C:\\Users\\a\\Videos", "{names:?}");
        assert!(names.contains(&"C:\\Games\\Big"));
        assert!(!names.contains(&"C:\\Users\\a\\Videos\\Trip"), "inside a listed folder: {names:?}");
    }

    #[test]
    fn scan_a_folder_tree() {
        // A real walk over a small tree, through the same code as a drive.
        let root = std::env::temp_dir().join(format!("elise-scan-{}", std::process::id()));
        fs::create_dir_all(root.join("Downloads")).unwrap();
        fs::create_dir_all(root.join("proj/node_modules/x")).unwrap();
        fs::write(root.join("Downloads/setup.exe"), vec![0u8; 6 * 1024 * 1024]).unwrap();
        fs::write(root.join("proj/node_modules/x/a.js"), vec![0u8; 1000]).unwrap();
        fs::write(root.join("film.mp4"), vec![0u8; 7 * 1024 * 1024]).unwrap();
        let sh = Shared {
            games: HashMap::new(),
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            cancel: Arc::new(AtomicBool::new(false)),
            totals: Mutex::new([(0, 0); 12]),
            game_sizes: Mutex::new(vec![]),
            folders: Mutex::new(HashMap::new()),
            top: Mutex::new(BinaryHeap::new()),
            top_cat: Mutex::new((0..12).map(|_| BinaryHeap::new()).collect()),
            downloads_installers: Mutex::new((0, 0)),
        };
        let shr = &sh;
        rayon::scope(|s| walk(shr, root.clone(), 1, Ctx::None, s));
        let t = sh.totals.lock().unwrap();
        assert_eq!(t[cat_index(Cat::Installers)], (6 * 1024 * 1024, 1));
        assert_eq!(t[cat_index(Cat::Development)], (1000, 1));
        assert_eq!(t[cat_index(Cat::Videos)], (7 * 1024 * 1024, 1));
        assert_eq!(sh.files.load(Ordering::Relaxed), 3);
        assert_eq!(sh.top.lock().unwrap().len(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod real {
    /// Times a scan of this PC's drives (counts only). `cargo test real_scan -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_scan() {
        let drives: Vec<String> = super::drives().iter().map(|d| d.letter.clone()).collect();
        let r = super::scan(&drives, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)), |_| {}).unwrap();
        println!("drives {:?}: {} files, {:.1} GB in {:.1} s, {} unreadable folders, {} games, {} biggest files, {} folders",
            r.scanned, r.files, r.bytes as f64 / 1e9, r.duration_ms as f64 / 1000.0, r.skipped, r.games.len(), r.biggest_files.len(), r.biggest_folders.len());
        for c in &r.categories { println!("  {:?}: {:.1} GB, {} files", c.category, c.size as f64 / 1e9, c.files); }
        for g in &r.games { println!("  game via {}: {:.1} GB", g.launcher, g.size as f64 / 1e9); }
        println!("  hints: {}", r.hints.len());
    }
}
