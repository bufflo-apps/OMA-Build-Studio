use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use studio_core as core;
use tauri::{Emitter, Manager, State};

/// Running jobs by UI job id -> (process-group id, cancel already sent).
#[derive(Default)]
struct Jobs(std::sync::Arc<Mutex<HashMap<String, (i32, bool)>>>);

/// v56 파일 자동 이동: 현재 설정 사본. save_data가 갱신하고 감시
/// 스레드가 읽는다. 기본 꺼짐이라 Bufflo가 설정에서 켜야 동작한다.
struct FileRouterShared(Mutex<core::Settings>);

/// Cache of zip inspection results, keyed by path+size+mtime, so repeated
/// scans do not re-open every zip. Bounded; cleared when full.
#[derive(Clone, Default)]
struct CachedZip {
    methods: Vec<core::RunMethod>,
    /// Raw *-studio.json / studio.json text inside the zip ("" if none).
    studio_json: String,
    studio_json_name: String,
    /// v10: every studio json text in the zip (a zip may carry several).
    studio_texts: Vec<String>,
    /// v10: non-empty when unzip could not list the zip (damaged etc.).
    /// v9 swallowed this, so a damaged zip looked like "no studio json".
    inspect_error: String,
    /// v41: app zips inside a bundle zip, each inspected like a
    /// standalone zip (methods + studio json read from the inner zip).
    inner: Vec<InnerZip>,
}

#[derive(Clone, Default)]
struct InnerZip {
    name: String,
    size: u64,
    methods: Vec<core::RunMethod>,
    studio_json: String,
    studio_json_name: String,
    studio_texts: Vec<String>,
    inspect_error: String,
}
static ZIP_CACHE: std::sync::OnceLock<Mutex<HashMap<core::ZipCacheKey, CachedZip>>> =
    std::sync::OnceLock::new();
fn zip_cache() -> &'static Mutex<HashMap<core::ZipCacheKey, CachedZip>> {
    ZIP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/share/bufflostudio")
}
fn data_path() -> PathBuf {
    data_dir().join("data.json")
}
fn db_path() -> PathBuf {
    data_dir().join("studio.db")
}

fn parse_data_file(p: &Path) -> Option<core::StudioData> {
    let text = std::fs::read_to_string(p).ok()?;
    core::db::import_json(&text).ok()
}

fn stamp_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// v11: SQLite (studio.db) is the store. First run with an existing
/// data.json migrates it automatically and keeps data.json as a
/// `data.json.backup-<stamp>` file (never deleted). A corrupt data.json
/// falls back to data.json.bak, then to the seed.
#[tauri::command]
fn load_data() -> Result<core::StudioData, String> {
    let db = db_path();
    if db.exists() {
        if let Ok(existing) = core::db::load_db(&db) {
            if existing.settings.fresh_started {
                return Ok(existing);
            }
        }
    }
    if core::db::db_has_data(&db) {
        let merged = core::merge_with_seed(core::db::load_db(&db)?);
        save_data_inner(&merged)?;
        return Ok(merged);
    }
    let p = data_path();
    if p.exists() {
        if let Some(d) = parse_data_file(&p) {
            let merged = core::merge_with_seed(d);
            save_data_inner(&merged)?;
            // Keep the migrated JSON as a backup, do not delete it.
            let _ = std::fs::rename(
                &p,
                data_dir().join(format!("data.json.backup-{}", stamp_now())),
            );
            return Ok(merged);
        }
        let bak = data_dir().join("data.json.bak");
        if let Some(d) = parse_data_file(&bak) {
            let merged = core::merge_with_seed(d);
            save_data_inner(&merged)?;
            let _ = std::fs::rename(
                &p,
                data_dir().join(format!("data.json.corrupt-{}", stamp_now())),
            );
            return Ok(merged);
        }
        let _ = std::fs::rename(
            &p,
            data_dir().join(format!("data.json.corrupt-{}", stamp_now())),
        );
    }
    let d = core::seed_data();
    save_data_inner(&d)?;
    Ok(d)
}

/// v11: save into SQLite in one transaction (apps/versions/memos/
/// settings replaced together; scan_records history is kept).
fn save_data_inner(d: &core::StudioData) -> Result<(), String> {
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    core::db::save_db(&db_path(), d)
}
#[tauri::command]
fn save_data(data: core::StudioData, router: State<FileRouterShared>) -> Result<(), String> {
    save_data_inner(&data)?;
    if let Ok(mut shared) = router.0.lock() {
        *shared = data.settings.clone();
    }
    Ok(())
}

/// v56 파일 자동 이동 감시 스레드. Studio 실행 중에만 돈다.
/// 설정이 꺼져 있으면 아무것도 하지 않고, 켜면 1초마다 감시 폴더를
/// 보고 oma-/bufflo- 파일을 각 폴더로 이동한다. 이동·오류는
/// "file-router-log" 이벤트로 알림창에 표시한다.
fn spawn_file_router(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let emit = |line: String| {
            let _ = app.emit("file-router-log", line);
        };
        let mut state = core::FileRouterState::default();
        let mut was_enabled = false;
        let mut last_signature = String::new();
        let mut last_error = String::new();
        loop {
            let settings = app
                .try_state::<FileRouterShared>()
                .and_then(|s| s.0.lock().ok().map(|g| g.clone()))
                .unwrap_or_default();
            if !settings.file_router_enabled {
                if was_enabled {
                    emit("[파일 자동 이동] 껐어요. 감시를 중지해요.".into());
                    state.clear();
                    last_signature.clear();
                    last_error.clear();
                }
                was_enabled = false;
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let watch = core::expand_home(&settings.file_router_watch_dir);
            let oma = core::expand_home(&settings.file_router_oma_dir);
            let bufflo = core::expand_home(&settings.file_router_bufflo_dir);
            let signature = format!(
                "{}|{}|{}",
                watch.display(),
                oma.display(),
                bufflo.display()
            );
            if !was_enabled || signature != last_signature {
                state.clear();
                last_error.clear();
                let _ = std::fs::create_dir_all(&watch);
                let _ = std::fs::create_dir_all(&oma);
                let _ = std::fs::create_dir_all(&bufflo);
                emit(format!(
                    "[파일 자동 이동] 감시 시작: {} (oma- -> {}, bufflo- -> {})",
                    watch.display(),
                    oma.display(),
                    bufflo.display()
                ));
                last_signature = signature;
            }
            was_enabled = true;
            let result = core::file_router_scan(
                &watch,
                &oma,
                &bufflo,
                &mut state,
                std::time::Instant::now(),
                Duration::from_secs(2),
            );
            for (from, to) in &result.moved {
                emit(format!(
                    "[파일 자동 이동] {} -> {}",
                    from.file_name().unwrap_or_default().to_string_lossy(),
                    to.display()
                ));
            }
            for err in &result.errors {
                if *err != last_error {
                    emit(format!("[파일 자동 이동] {err}"));
                    last_error = err.clone();
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// v11: JSON export/import kept (OneMoreApp upload shape).
#[tauri::command]
fn export_json() -> Result<String, String> {
    core::db::export_json(&core::db::load_db(&db_path())?)
}
#[tauri::command]
fn import_json(text: String) -> Result<core::StudioData, String> {
    let merged = core::merge_with_seed(core::db::import_json(&text)?);
    save_data_inner(&merged)?;
    Ok(merged)
}

#[derive(Serialize)]
struct ZipInfo {
    name: String,
    path: String,
    size: u64,
    modified_ms: u64,
    app_id: String,
    blocked: bool,
    web: bool,
    has_deploy: bool,
    /// Every build/run method detected inside this zip (dropdown).
    methods: Vec<core::RunMethod>,
    /// "v28" when this zip is newer than the recorded latest and the
    /// alarm for it was not dismissed yet.
    new_version: String,
    /// Newer than recorded latest (버전업 list; stays after alarm 확인).
    upgraded_version: String,
    /// studio json entry name inside the zip ("" if none), e.g.
    /// "omaview/omaview-studio.json". Recognized on scan (v6).
    studio_json_name: String,
    /// Raw studio json text, merged by the import_studio_json command.
    studio_json: String,
    /// v10: all studio json texts inside, for recognition.
    studio_texts: Vec<String>,
    /// v10: filename version label ("v29"), "" when unparseable.
    version_label: String,
    /// v10: why this zip could not be fully recognized ("" = fine).
    failure_reason: String,
    /// v41: inner app zip names for a bundle zip (empty otherwise).
    inner_zips: Vec<String>,
    /// v41: non-empty when this row is an app zip inside a bundle;
    /// `path` is the bundle and this is the entry to extract on click.
    bundle_inner: String,
    /// v45: "release" (배포용 폴더) | "internal" (내부용 폴더).
    source: String,
}

struct ZipContents {
    entries: Vec<String>,
    executables: Vec<String>,
    /// Absolute / parent-escaping / symlink entries: extraction refused.
    unsafe_entry: bool,
    readme: String,
    readme_dir: String,
    package_json: String,
    package_dir: String,
    makefile: String,
    makefile_dir: String,
    studio_json: String,
    studio_json_name: String,
    studio_texts: Vec<String>,
    inspect_error: String,
}

/// Read at most 256KiB of a zip entry (README/package.json/Makefile),
/// so a huge or hostile entry cannot exhaust memory.
fn zip_entry_text(path: &Path, entry: &str) -> String {
    zip_entry_text_capped(path, entry, 256 * 1024)
}
fn zip_entry_text_capped(path: &Path, entry: &str, cap: u64) -> String {
    let mut child = match Command::new("unzip")
        .args(["-p", &path.to_string_lossy(), entry])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let mut buf = Vec::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(cap).read_to_end(&mut buf);
    }
    let _ = child.kill();
    let _ = child.wait();
    String::from_utf8_lossy(&buf).into_owned()
}

/// List a zip once and read the shallowest README/package.json/Makefile,
/// so run methods are detected from what is actually inside the zip.
fn inspect_zip(path: &Path) -> ZipContents {
    let mut entries = Vec::new();
    let mut executables = Vec::new();
    let mut unsafe_entry = false;
    let mut inspect_error = String::new();
    match Command::new("unzip")
        .args(["-Z", "-l", &path.to_string_lossy()])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Err(e) => inspect_error = format!("unzip을 실행할 수 없어요: {e}"),
        Ok(mut child) => {
            if let Some(out) = child.stdout.take() {
                // Stream the listing; keep at most 50k entries so a zip with a
                // huge central directory cannot exhaust memory. Extra lines are
                // drained and discarded.
                let mut reader = BufReader::new(out);
                let mut raw: Vec<u8> = Vec::new();
                loop {
                    raw.clear();
                    match read_capped_line(&mut reader, &mut raw, 8192) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&raw);
                            if let Some((name, exec)) = core::parse_zipinfo_line(&line) {
                                if line.starts_with('l')
                                    || name.starts_with('/')
                                    || name.split('/').any(|seg| seg == "..")
                                {
                                    unsafe_entry = true;
                                }
                                if entries.len() < 50_000 {
                                    if exec {
                                        executables.push(name.clone());
                                    }
                                    entries.push(name);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            match child.wait() {
                Ok(st) if !st.success() && entries.is_empty() => {
                    inspect_error = format!(
                        "unzip 종료 코드 {:?} (zip이 손상됐거나 아직 복사 중일 수 있어요)",
                        st.code()
                    );
                }
                Err(e) => inspect_error = format!("unzip 확인 실패: {e}"),
                _ => {}
            }
        }
    }
    if entries.is_empty() && inspect_error.is_empty() {
        inspect_error = "zip 안에 파일이 없어요".into();
    }
    let shallowest = |names: &[&str]| -> Option<String> {
        entries
            .iter()
            .filter(|e| names.contains(&e.rsplit('/').next().unwrap_or(e)))
            .min_by_key(|e| e.matches('/').count())
            .cloned()
    };
    let dir_of = |e: &str| match e.rfind('/') {
        Some(p) => e[..p].to_string(),
        None => String::new(),
    };
    let (readme, readme_dir) = match shallowest(&["README.md", "README.txt", "README"]) {
        Some(e) => (zip_entry_text(path, &e), dir_of(&e)),
        None => (String::new(), String::new()),
    };
    let (package_json, package_dir) = match shallowest(&["package.json"]) {
        Some(e) => (zip_entry_text(path, &e), dir_of(&e)),
        None => (String::new(), String::new()),
    };
    let (makefile, makefile_dir) = match shallowest(&["Makefile", "makefile"]) {
        Some(e) => (zip_entry_text(path, &e), dir_of(&e)),
        None => (String::new(), String::new()),
    };
    // v6/v10: every *-studio.json / studio.json (shallowest first, up
    // to 20, 1MiB each). v9 read only the shallowest one.
    let mut studio_entries: Vec<String> = entries
        .iter()
        .filter(|e| core::is_studio_json_entry(e))
        .cloned()
        .collect();
    studio_entries.sort_by(|a, b| {
        a.matches('/')
            .count()
            .cmp(&b.matches('/').count())
            .then(a.cmp(b))
    });
    studio_entries.truncate(20);
    let studio_texts: Vec<String> = studio_entries
        .iter()
        .map(|e| zip_entry_text_capped(path, e, 1024 * 1024))
        .collect();
    let studio_json = studio_texts.first().cloned().unwrap_or_default();
    let studio_json_name = studio_entries.first().cloned().unwrap_or_default();
    ZipContents {
        entries,
        executables,
        unsafe_entry,
        readme,
        readme_dir,
        package_json,
        package_dir,
        makefile,
        makefile_dir,
        studio_json,
        studio_json_name,
        studio_texts,
        inspect_error,
    }
}

/// Read one line (without the newline) into `buf`, keeping at most `cap`
/// bytes; the rest of an over-long line is drained. Returns bytes read
/// from the stream (0 = EOF). Invalid UTF-8 never stops the drain, so a
/// child process cannot deadlock on a full pipe.
fn read_capped_line(
    reader: &mut impl std::io::BufRead,
    buf: &mut Vec<u8>,
    cap: usize,
) -> std::io::Result<usize> {
    let mut total = 0usize;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(total);
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (chunk.len(), false),
        };
        let keep = take.min(cap.saturating_sub(buf.len()));
        if keep > 0 {
            buf.extend_from_slice(&chunk[..keep]);
        }
        reader.consume(take);
        total += take;
        if done {
            if buf.last() == Some(&b'\n') {
                buf.pop();
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(total);
        }
    }
}

fn zip_inspect_uncached(path: &Path, web: bool) -> CachedZip {
    let c = inspect_zip(path);
    // v41: bundle zip — app zips inside (분리본-5개-261223.zip 등).
    // Detection only: each inner zip is read via a temp file so its
    // studio json and run methods are known; nothing is extracted
    // into the zip folder and nothing runs.
    let mut inner: Vec<InnerZip> = Vec::new();
    let inner_names: Vec<String> = c.entries.iter()
        .filter(|e| e.to_lowercase().ends_with(".zip"))
        .cloned().collect();
    if !inner_names.is_empty() && inner_names.len() <= 30 {
        for entry in &inner_names {
            let base = entry.rsplit('/').next().unwrap_or(entry).to_string();
            let tmp = std::env::temp_dir().join(format!(
                "bufflostudio-inner-{}-{base}", std::process::id()));
            let ok = Command::new("unzip")
                .args(["-p", &path.to_string_lossy(), entry])
                .stdout(std::fs::File::create(&tmp).map(Stdio::from).unwrap_or_else(|_| Stdio::null()))
                .stderr(Stdio::null())
                .status().map(|s| s.success()).unwrap_or(false);
            if ok && tmp.is_file() {
                let ic = inspect_zip(&tmp);
                let imethods = core::detect_run_methods(
                    &ic.entries, &ic.executables, core::is_web_zip(&base),
                    &ic.readme, &ic.readme_dir, &ic.package_json,
                    &ic.package_dir, &ic.makefile, &ic.makefile_dir);
                inner.push(InnerZip {
                    size: std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0),
                    name: base,
                    methods: imethods,
                    studio_json: ic.studio_json,
                    studio_json_name: ic.studio_json_name,
                    studio_texts: ic.studio_texts,
                    inspect_error: ic.inspect_error,
                });
            }
            let _ = std::fs::remove_file(&tmp);
        }
    }
    let methods = core::detect_run_methods(
        &c.entries,
        &c.executables,
        web,
        &c.readme,
        &c.readme_dir,
        &c.package_json,
        &c.package_dir,
        &c.makefile,
        &c.makefile_dir,
    );
    CachedZip {
        methods,
        studio_json: c.studio_json,
        studio_json_name: c.studio_json_name,
        studio_texts: c.studio_texts,
        inspect_error: c.inspect_error,
        inner,
    }
}

/// v41: extract one app zip out of a bundle zip into the zip folder.
/// Only ever called from an explicit button click (단계/풀기), never
/// during scan. An existing file is kept as-is, never overwritten.
#[tauri::command]
fn extract_bundle_zip(bundle_path: String, inner_name: String, dest_dir: String)
    -> Result<String, String> {
    let base = Path::new(&inner_name).file_name()
        .map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if base.is_empty() || !base.to_lowercase().ends_with(".zip")
        || inner_name.contains("..") {
        return Err("묶음 안 파일 이름이 올바르지 않아요".into());
    }
    let dest = Path::new(&dest_dir).join(&base);
    if dest.is_file() {
        return Ok(dest.to_string_lossy().into_owned());
    }
    std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let tmp = Path::new(&dest_dir).join(format!(".{base}.part"));
    let out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let st = Command::new("unzip")
        .args(["-p", &bundle_path, &inner_name])
        .stdout(Stdio::from(out)).stderr(Stdio::null())
        .status().map_err(|e| format!("unzip 실행 실패: {e}"))?;
    if !st.success() || !tmp.is_file() {
        let _ = std::fs::remove_file(&tmp);
        return Err("묶음에서 개별 zip을 풀지 못했어요".into());
    }
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().into_owned())
}

fn zip_methods(path: &Path, web: bool) -> Vec<core::RunMethod> {
    zip_inspect_cached(path, web, false).methods
}

/// Cache is keyed by path+size+mtime: a new or replaced zip (different
/// size or mtime) is always re-inspected. `force` (manual 다시 스캔)
/// bypasses the cache entirely, covering even a same-size/same-mtime
/// replacement. Stale entries for the same path are dropped on insert.
fn zip_inspect_cached(path: &Path, web: bool, force: bool) -> CachedZip {
    let key = std::fs::metadata(path).ok().and_then(|m| {
        let mtime = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(core::zip_cache_key(&path.to_string_lossy(), m.len(), mtime))
    });
    if !force {
        if let Some(k) = &key {
            if let Ok(cache) = zip_cache().lock() {
                if let Some(hit) = cache.get(k) {
                    return hit.clone();
                }
            }
        }
    }
    let found = zip_inspect_uncached(path, web);
    if let Some(k) = key {
        if let Ok(mut cache) = zip_cache().lock() {
            if cache.len() >= 1024 {
                cache.clear();
            }
            cache.retain(|old, _| old.path != k.path);
            cache.insert(k, found.clone());
        }
    }
    found
}

/// v6: merge studio json texts recognized inside zips into the app list.
/// Pure merge in studio-core; the UI decides auto-save vs save button
/// (settings.studio_json_auto_save) and persists via save_data.
#[derive(Serialize)]
struct StudioImportResult {
    data: core::StudioData,
    reports: Vec<core::StudioImportReport>,
    errors: Vec<String>,
}
#[tauri::command]
fn import_studio_json(
    mut data: core::StudioData,
    texts: Vec<String>,
) -> Result<StudioImportResult, String> {
    if texts.len() > 200 {
        return Err(format!("studio json이 너무 많아요: {}개", texts.len()));
    }
    let (reports, errors) = core::merge_studio_json_texts(&mut data.apps, &texts);
    Ok(StudioImportResult {
        data,
        reports,
        errors,
    })
}

#[tauri::command]
async fn scan_zips(
    dir: String,
    internal_dir: Option<String>,
    apps: Vec<core::AppEntry>,
    force: Option<bool>,
) -> Result<Vec<ZipInfo>, String> {
    // Inspecting many zips spawns unzip per zip; keep it off the UI thread.
    // v45: release folder and internal folder are scanned separately;
    // a missing internal folder is simply empty, not an error.
    tauri::async_runtime::spawn_blocking(move || {
        let force = force.unwrap_or(false);
        let internal = internal_dir.unwrap_or_default();
        let exclude = if internal.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(internal.trim()))
        };
        let mut out = scan_zips_blocking(dir, &apps, force, "release", exclude.as_deref())?;
        if let Some(idir) = &exclude {
            if idir.is_dir() {
                let mut inner = scan_zips_blocking(
                    idir.to_string_lossy().into_owned(), &apps, force, "internal", None)?;
                out.append(&mut inner);
                out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then(a.path.cmp(&b.path)));
            }
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Collect zip files deterministically (sorted by path). Recurses into
/// subfolders up to depth 4, but never into backup folders, so old
/// versions moved to backup/ and whole-folder backups are not
/// re-recognized. Symlinked directories are not followed.
fn collect_zip_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    collect_zip_files_excluding(dir, depth, out, None);
}

fn collect_zip_files_excluding(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    exclude: Option<&Path>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let Ok(ft) = std::fs::symlink_metadata(&path).map(|m| m.file_type()) else {
            continue;
        };
        if ft.is_dir() {
            let excluded = exclude
                .map(|e| path == e || path.starts_with(e))
                .unwrap_or(false);
            if depth < 4 && !excluded && !core::is_backup_dir_name(&name) && !name.starts_with('.') {
                collect_zip_files_excluding(&path, depth + 1, out, exclude);
            }
        } else if ft.is_file() && name.to_lowercase().ends_with(".zip") {
            out.push(path);
        }
    }
}

fn file_meta_ms(path: &Path) -> (u64, u64) {
    let meta = std::fs::metadata(path).ok();
    let modified_ms = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (meta.map(|m| m.len()).unwrap_or(0), modified_ms)
}

fn scan_zips_blocking(
    dir: String,
    apps: &[core::AppEntry],
    force: bool,
    source: &str,
    exclude: Option<&Path>,
) -> Result<Vec<ZipInfo>, String> {
    let root = Path::new(&dir);
    if !root.is_dir() {
        return Err(format!("zip 폴더를 열 수 없어요: {dir}"));
    }
    // v10: the whole folder, every time, in a fixed order. v9 read the
    // top level only, lowercase ".zip" only, in directory order.
    let mut files = Vec::new();
    collect_zip_files_excluding(root, 0, &mut files, exclude);
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let (size, modified_ms) = file_meta_ms(&path);
        let web = core::is_web_zip(&name);
        let found = zip_inspect_cached(&path, web, force);
        let inner_names: Vec<String> =
            found.inner.iter().map(|i| i.name.clone()).collect();
        // v41: studio-json identity decides app/version when the
        // filename alone does not (whatever the filename looks like).
        let studio_app = found.studio_texts.iter().find_map(|t| {
            core::parse_studio_json(t).ok().and_then(|mut v| {
                if v.is_empty() { None } else { Some(v.remove(0)) }
            })
        });
        // v48: fall back to the studio-json identity (id, zip_prefix,
        // name) so a renamed OMA- zip still belongs to its app even
        // before the recognition pass canonicalizes the entry.
        let app = core::app_for_zip(apps, &name).or_else(|| {
            studio_app.as_ref().and_then(|imp| {
                apps.iter().find(|a| {
                    a.id == imp.id
                        || core::normalize_name(&a.zip_prefix)
                            == core::normalize_name(&imp.zip_prefix)
                        || core::normalize_name(&a.id)
                            == core::normalize_name(&imp.zip_prefix)
                })
            })
        });
        let methods = found.methods.clone();
        let parsed = core::parse_zip_filename(&name);
        let failure_reason = if !found.inspect_error.is_empty() {
            format!("zip 손상/읽을 수 없음: {}", found.inspect_error)
        } else if parsed.is_none() && found.studio_texts.is_empty()
            && inner_names.is_empty() {
            "파일명 패턴 불일치 (예: 이름-YYMMDD-v10.zip)이고 studio json도 없어요".into()
        } else {
            String::new()
        };
        let version_label = parsed.map(|p| p.version_label)
            .unwrap_or_else(|| studio_app.as_ref()
                .map(|imp| imp.latest.clone()).unwrap_or_default());
        out.push(ZipInfo {
            blocked: app.map(|a| core::zip_blocked(a, &name)).unwrap_or(false),
            app_id: app.map(|a| a.id.clone())
                .unwrap_or_else(|| studio_app.as_ref()
                    .map(|imp| imp.id.clone()).unwrap_or_default()),
            web,
            has_deploy: methods.iter().any(|m| m.group == "배포"),
            new_version: app
                .and_then(|a| core::zip_new_version(a, &name))
                .unwrap_or_default(),
            upgraded_version: app
                .and_then(|a| core::zip_upgraded_version(a, &name))
                .unwrap_or_default(),
            methods,
            studio_json_name: found.studio_json_name.clone(),
            studio_json: found.studio_json.clone(),
            studio_texts: found.studio_texts.clone(),
            version_label,
            failure_reason,
            size,
            path: path.to_string_lossy().into_owned(),
            name: name.clone(),
            modified_ms,
            inner_zips: inner_names,
            bundle_inner: String::new(),
            source: source.to_string(),
        });
        // v41: each app zip inside a bundle gets its own row, matched
        // and versioned like a standalone zip. `path` stays the bundle;
        // the UI extracts it on an explicit click before building.
        for inn in &found.inner {
            let iapp = core::app_for_zip(apps, &inn.name).or_else(|| {
                inn.studio_texts.iter().find_map(|t| {
                    core::parse_studio_json(t).ok().and_then(|v| {
                        v.into_iter().find_map(|imp| {
                            apps.iter().find(|a| {
                                a.id == imp.id
                                    || core::normalize_name(&a.zip_prefix)
                                        == core::normalize_name(&imp.zip_prefix)
                                    || core::normalize_name(&a.id)
                                        == core::normalize_name(&imp.zip_prefix)
                            })
                        })
                    })
                })
            });
            let iparsed = core::parse_zip_filename(&inn.name);
            out.push(ZipInfo {
                blocked: iapp.map(|a| core::zip_blocked(a, &inn.name)).unwrap_or(false),
                app_id: iapp.map(|a| a.id.clone()).unwrap_or_else(|| {
                    inn.studio_texts.iter().find_map(|t| {
                        core::parse_studio_json(t).ok().and_then(|mut v| {
                            if v.is_empty() { None } else { Some(v.remove(0).id) }
                        })
                    }).unwrap_or_default()
                }),
                web: core::is_web_zip(&inn.name),
                has_deploy: inn.methods.iter().any(|m| m.group == "배포"),
                new_version: iapp
                    .and_then(|a| core::zip_new_version(a, &inn.name))
                    .unwrap_or_default(),
                upgraded_version: iapp
                    .and_then(|a| core::zip_upgraded_version(a, &inn.name))
                    .unwrap_or_default(),
                methods: inn.methods.clone(),
                studio_json_name: inn.studio_json_name.clone(),
                studio_json: inn.studio_json.clone(),
                studio_texts: inn.studio_texts.clone(),
                version_label: iparsed.map(|p| p.version_label).unwrap_or_default(),
                failure_reason: if inn.inspect_error.is_empty() {
                    String::new()
                } else {
                    format!("zip 손상/읽을 수 없음: {}", inn.inspect_error)
                },
                size: inn.size,
                path: path.to_string_lossy().into_owned(),
                name: inn.name.clone(),
                modified_ms,
                inner_zips: Vec::new(),
                bundle_inner: inn.name.clone(),
                source: source.to_string(),
            });
        }
    }
    out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then(a.path.cmp(&b.path)));
    // v11: keep a scan history in studio.db (detection record only).
    for z in &out {
        core::db::record_scan(
            &db_path(),
            &z.path,
            &z.app_id,
            &z.version_label,
            if z.failure_reason.is_empty() {
                "인식"
            } else {
                "실패"
            },
            &z.failure_reason,
        );
    }
    Ok(out)
}

/// v10: recognize one scan (filename + studio json) into the app list.
/// Detection only: adds new apps / records version-ups, builds nothing.
#[derive(Serialize)]
struct RecognizeResult {
    data: core::StudioData,
    recognition: core::ScanRecognition,
}
#[tauri::command]
fn recognize_scan(
    mut data: core::StudioData,
    inputs: Vec<core::ZipScanInput>,
    apply_studio_json: bool,
) -> Result<RecognizeResult, String> {
    if inputs.len() > 5000 {
        return Err(format!("zip이 너무 많아요: {}개", inputs.len()));
    }
    let recognition = core::recognize_scan(&mut data.apps, &inputs, apply_studio_json);
    Ok(RecognizeResult { data, recognition })
}

// ---------- v10: 옛 버전 정리 / 복원, 폴더 통째 백업 ----------

fn top_level_zip_inputs(dir: &Path) -> Result<Vec<core::ZipScanInput>, String> {
    if !dir.is_dir() {
        return Err(format!("zip 폴더를 열 수 없어요: {}", dir.display()));
    }
    let rd = std::fs::read_dir(dir).map_err(|e| format!("zip 폴더를 열 수 없어요: {e}"))?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.to_lowercase().ends_with(".zip") {
            continue;
        }
        if !std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            continue;
        }
        let (size, modified_ms) = file_meta_ms(&path);
        out.push(core::ZipScanInput {
            name,
            path: path.to_string_lossy().into_owned(),
            size,
            modified_ms,
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// v45: folders to clean: release dir, plus internal dir when it
/// exists and is not the same folder.
fn cleanup_dirs(dir: &str, internal_dir: &Option<String>) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(dir)];
    if let Some(idir) = internal_dir {
        let idir = idir.trim();
        if !idir.is_empty() {
            let p = PathBuf::from(idir);
            if p.is_dir() && p != dirs[0] {
                dirs.push(p);
            }
        }
    }
    dirs
}

#[tauri::command]
fn cleanup_preview(
    dir: String,
    internal_dir: Option<String>,
    apps: Vec<core::AppEntry>,
) -> Result<core::CleanupPlan, String> {
    let mut plan = core::CleanupPlan::default();
    for d in cleanup_dirs(&dir, &internal_dir) {
        let inputs = top_level_zip_inputs(&d)?;
        let one = core::plan_old_zip_cleanup(&apps, &inputs);
        plan.keep.extend(one.keep);
        plan.move_items.extend(one.move_items);
        plan.skipped.extend(one.skipped);
        plan.move_bytes += one.move_bytes;
        plan.keep_bytes += one.keep_bytes;
    }
    Ok(plan)
}

#[derive(Serialize)]
struct MoveResult {
    name: String,
    from: String,
    to: String,
    ok: bool,
    reason: String,
}

/// Move one file without ever overwriting: rename, or copy+verify+
/// remove across filesystems. Destination name is made unique first.
fn move_file_unique(src: &Path, dest_dir: &Path, file_name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("백업 폴더를 만들 수 없어요: {e}"))?;
    let existing: Vec<String> = std::fs::read_dir(dest_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let dest = dest_dir.join(core::unique_dest_name(file_name, &existing));
    if std::fs::rename(src, &dest).is_ok() {
        return Ok(dest);
    }
    let src_size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    std::fs::copy(src, &dest).map_err(|e| format!("복사 실패: {e}"))?;
    let dest_size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    if dest_size != src_size {
        let _ = std::fs::remove_file(&dest);
        return Err("복사한 파일 크기가 달라 원본을 그대로 뒀어요".into());
    }
    std::fs::remove_file(src).map_err(|e| format!("원본 삭제 실패: {e}"))?;
    Ok(dest)
}

/// Execute the cleanup after the UI preview + confirm. The plan is
/// recomputed here from the folder, so the latest zip per app can
/// never be moved even if the preview went stale. Move only, no delete.
#[tauri::command]
async fn cleanup_move(
    dir: String,
    internal_dir: Option<String>,
    apps: Vec<core::AppEntry>,
) -> Result<Vec<MoveResult>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // v45: plan per folder so the latest zip in each folder stays;
        // old versions move to that folder's own backup/<앱이름>/.
        let mut plan = core::CleanupPlan::default();
        let mut roots: Vec<PathBuf> = Vec::new();
        for d in cleanup_dirs(&dir, &internal_dir) {
            let inputs = top_level_zip_inputs(&d)?;
            let one = core::plan_old_zip_cleanup(&apps, &inputs);
            plan.keep.extend(one.keep);
            plan.move_items.extend(one.move_items);
            roots.push(d);
        }
        let keep_paths: std::collections::HashSet<&str> =
            plan.keep.iter().map(|k| k.path.as_str()).collect();
        let mut results = Vec::new();
        for item in &plan.move_items {
            let src = Path::new(&item.path);
            // Safety: only top-level files of the zip folder, never a
            // keep item, never anything already inside backup/.
            let parent_ok = src.parent().map(|par| roots.iter().any(|r| r == par)).unwrap_or(false);
            if !parent_ok || keep_paths.contains(item.path.as_str()) || !src.is_file() {
                results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: String::new(),
                    ok: false,
                    reason: "이동 대상이 아니어서 건너뛰었어요".into(),
                });
                continue;
            }
            let dest_dir = src.parent().unwrap_or(Path::new("")).join("backup").join(
                Path::new(&item.dest_rel)
                    .parent()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default(),
            );
            match move_file_unique(src, &dest_dir, &item.name) {
                Ok(dest) => results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: dest.to_string_lossy().into_owned(),
                    ok: true,
                    reason: String::new(),
                }),
                Err(e) => results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: String::new(),
                    ok: false,
                    reason: e,
                }),
            }
        }
        Ok(results)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- v44: 새로 시작 (옛 이름 정리) ----------

fn fresh_stamp() -> String {
    // YYMMDD from the system clock without a date crate: days since epoch
    // -> civil date (Howard Hinnant algorithm), UTC+9 (Asia/Seoul).
    let secs = stamp_now() as i64 + 9 * 3600;
    let days = secs.div_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:02}{:02}{:02}", y % 100, m, d)
}

#[derive(Serialize)]
struct FreshPreview {
    plan: core::FreshStartPlan,
    old_apps: Vec<String>,
    db_backup_name: String,
}

#[tauri::command]
fn fresh_start_preview(
    dir: String,
    internal_dir: Option<String>,
    apps: Vec<core::AppEntry>,
) -> Result<FreshPreview, String> {
    // v45: plan the release folder and the internal folder together;
    // each folder's old zips move into its own backup/<날짜>-옛이름/.
    let stamp = fresh_stamp();
    let mut plan = core::FreshStartPlan::default();
    for d in cleanup_dirs(&dir, &internal_dir) {
        let inputs = top_level_zip_inputs(&d)?;
        let one = core::plan_fresh_start(&inputs, &stamp);
        plan.keep.extend(one.keep);
        plan.move_items.extend(one.move_items);
        plan.keep_bytes += one.keep_bytes;
        plan.move_bytes += one.move_bytes;
        plan.backup_rel = one.backup_rel;
        if plan.rules.is_empty() {
            plan.rules = one.rules;
            plan.rules.push("내부용 폴더도 같은 규칙으로 정리해요. 내부용 최신 zip은 내부용 폴더에 남아요.".into());
        }
    }
    Ok(FreshPreview {
        plan,
        old_apps: apps.iter().map(|a| format!("{} ({})", a.name, a.latest)).collect(),
        db_backup_name: format!("studio.db.backup-{}-fresh", fresh_stamp()),
    })
}

#[derive(Serialize)]
struct FreshResult {
    moved: Vec<MoveResult>,
    backup_dir: String,
    db_backup: String,
    data: core::StudioData,
}

/// Execute fresh start after preview + confirm. Order matters:
/// 1) back up studio.db to a new file (never overwrite),
/// 2) move old zips to backup/<날짜>-옛이름/ (move only, no delete),
/// 3) clear apps + pipeline/publish records, keep settings.
/// The plan is recomputed here so a stale preview cannot move a keep zip.
#[tauri::command]
async fn fresh_start_run(dir: String, internal_dir: Option<String>) -> Result<FreshResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = Path::new(&dir);
        let stamp = fresh_stamp();
        let mut plan = core::FreshStartPlan::default();
        let mut roots: Vec<PathBuf> = Vec::new();
        for d in cleanup_dirs(&dir, &internal_dir) {
            let inputs = top_level_zip_inputs(&d)?;
            let one = core::plan_fresh_start(&inputs, &stamp);
            plan.keep.extend(one.keep);
            plan.move_items.extend(one.move_items);
            plan.backup_rel = one.backup_rel;
            roots.push(d);
        }
        let keep_paths: std::collections::HashSet<&str> =
            plan.keep.iter().map(|k| k.path.as_str()).collect();
        // 1) DB backup first; abort before moving anything if it fails.
        let db = db_path();
        let mut db_backup = String::new();
        if db.exists() {
            let dest_dir = data_dir();
            std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
            let base = format!("studio.db.backup-{stamp}-fresh");
            let existing: Vec<String> = std::fs::read_dir(&dest_dir)
                .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            let dest = dest_dir.join(core::unique_dest_name(&base, &existing));
            std::fs::copy(&db, &dest)
                .map_err(|e| format!("studio.db 백업 실패로 아무것도 안 옮겼어요: {e}"))?;
            db_backup = dest.to_string_lossy().into_owned();
        }
        // 2) Move old zips.
        let backup_dir = root.join(&plan.backup_rel);
        let mut moved = Vec::new();
        for item in &plan.move_items {
            let src = Path::new(&item.path);
            let parent_ok = src.parent().map(|par| roots.iter().any(|r| r == par)).unwrap_or(false);
            if !parent_ok || keep_paths.contains(item.path.as_str()) || !src.is_file() {
                moved.push(MoveResult {
                    name: item.name.clone(), from: item.path.clone(),
                    to: String::new(), ok: false,
                    reason: "이동 대상이 아니어서 건너뛰었어요".into(),
                });
                continue;
            }
            let item_backup = src.parent().unwrap_or(root).join(&plan.backup_rel);
            match move_file_unique(src, &item_backup, &item.name) {
                Ok(dest) => moved.push(MoveResult {
                    name: item.name.clone(), from: item.path.clone(),
                    to: dest.to_string_lossy().into_owned(), ok: true, reason: String::new(),
                }),
                Err(e) => moved.push(MoveResult {
                    name: item.name.clone(), from: item.path.clone(),
                    to: String::new(), ok: false, reason: e,
                }),
            }
        }
        // 3) Clear apps/records, keep settings. history_merged stays true
        // so the old seed list does not come back on next load.
        let mut data = core::db::load_db(&db).unwrap_or_default();
        data.apps.clear();
        data.history_merged = true;
        data.settings.pipeline_state = "{}".into();
        data.settings.github_publish_state = "{}".into();
        data.settings.alarm_expanded = false;
        data.settings.fresh_started = true;
        save_data_inner(&data)?;
        Ok(FreshResult {
            moved,
            backup_dir: backup_dir.to_string_lossy().into_owned(),
            db_backup,
            data,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct RestoreItem {
    name: String,
    path: String,
    dest: String,
    size: u64,
    conflict: bool,
}

fn restore_items(dir: &Path) -> Vec<RestoreItem> {
    let backup = dir.join("backup");
    let mut files = Vec::new();
    if backup.is_dir() {
        // Everything under backup/, regardless of app subfolder names.
        fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                let Ok(ft) = std::fs::symlink_metadata(&p).map(|m| m.file_type()) else {
                    continue;
                };
                if ft.is_dir() && depth < 4 {
                    walk(&p, depth + 1, out);
                } else if ft.is_file()
                    && p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                        .ends_with(".zip")
                {
                    out.push(p);
                }
            }
        }
        walk(&backup, 0, &mut files);
    }
    files.sort();
    files
        .iter()
        .map(|p| {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let dest = dir.join(&name);
            RestoreItem {
                conflict: dest.exists(),
                name,
                path: p.to_string_lossy().into_owned(),
                dest: dest.to_string_lossy().into_owned(),
                size: file_meta_ms(p).0,
            }
        })
        .collect()
}

#[tauri::command]
fn cleanup_restore_preview(
    dir: String,
    internal_dir: Option<String>,
) -> Result<Vec<RestoreItem>, String> {
    let root = Path::new(&dir);
    if !root.is_dir() {
        return Err(format!("zip 폴더를 열 수 없어요: {dir}"));
    }
    let mut out = Vec::new();
    for d in cleanup_dirs(&dir, &internal_dir) {
        out.extend(restore_items(&d));
    }
    Ok(out)
}

/// Move backed-up zips back to the zip folder. A name that already
/// exists there is skipped, never overwritten.
#[tauri::command]
async fn cleanup_restore(dir: String, internal_dir: Option<String>) -> Result<Vec<MoveResult>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = Path::new(&dir);
        if !root.is_dir() {
            return Err(format!("zip 폴더를 열 수 없어요: {dir}"));
        }
        let mut items = Vec::new();
        for d in cleanup_dirs(&dir, &internal_dir) {
            items.extend(restore_items(&d));
        }
        let mut results = Vec::new();
        for item in items {
            if item.conflict {
                results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: item.dest.clone(),
                    ok: false,
                    reason: "같은 이름 파일이 zip 폴더에 이미 있어 건너뛰었어요".into(),
                });
                continue;
            }
            let src = Path::new(&item.path);
            // move_file_unique also guards against a race-created name.
            let dest_root = Path::new(&item.dest).parent().unwrap_or(root).to_path_buf();
            match move_file_unique(src, &dest_root, &item.name) {
                Ok(dest) => results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: dest.to_string_lossy().into_owned(),
                    ok: true,
                    reason: String::new(),
                }),
                Err(e) => results.push(MoveResult {
                    name: item.name.clone(),
                    from: item.path.clone(),
                    to: item.dest.clone(),
                    ok: false,
                    reason: e,
                }),
            }
        }
        Ok(results)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct FolderBackupPreview {
    source: String,
    dest: String,
    dest_name: String,
    format: String,
    file_count: usize,
    total_bytes: u64,
    free_bytes: u64,
    enough: bool,
}

fn folder_stats(dir: &Path) -> (usize, u64) {
    fn walk(d: &Path, count: &mut usize, bytes: &mut u64) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_dir() {
                walk(&p, count, bytes);
            } else {
                *count += 1;
                *bytes += md.len();
            }
        }
    }
    let (mut c, mut b) = (0usize, 0u64);
    walk(dir, &mut c, &mut b);
    (c, b)
}

fn free_bytes_at(path: &Path) -> u64 {
    // df on the nearest existing ancestor.
    let mut cur: &Path = path;
    while !cur.exists() {
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }
    Command::new("df")
        .args(["-Pk", &cur.to_string_lossy()])
        .output()
        .ok()
        .and_then(|o| core::parse_df_available_kb(&String::from_utf8_lossy(&o.stdout)))
        .map(|kb| kb.saturating_mul(1024))
        .unwrap_or(0)
}

fn backup_stamp() -> String {
    Command::new("date")
        .arg("+%y%m%d-%H%M")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| s.len() == 11)
        .unwrap_or_else(|| "000000-0000".into())
}

/// Resolve (source, dest_parent, unique dest name) for a whole-folder
/// backup. Destination must not be inside the source folder.
fn folder_backup_target(
    dir: &str,
    dest_parent_setting: &str,
    format: &str,
    wanted_name: &str,
) -> Result<(PathBuf, PathBuf, String), String> {
    let source = Path::new(dir);
    if !source.is_dir() {
        return Err(format!("zip 폴더를 열 수 없어요: {dir}"));
    }
    if !matches!(format, "folder" | "zip" | "tar") {
        return Err("백업 형식을 확인해주세요 (폴더 복사/zip/tar.gz)".into());
    }
    let folder_name = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let dest_parent = if dest_parent_setting.trim().is_empty() {
        source
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or("zip 폴더의 상위 폴더를 찾을 수 없어요")?
    } else {
        PathBuf::from(dest_parent_setting.trim())
    };
    let src_canon = source
        .canonicalize()
        .unwrap_or_else(|_| source.to_path_buf());
    let parent_canon = dest_parent
        .canonicalize()
        .unwrap_or_else(|_| dest_parent.clone());
    if parent_canon == src_canon || parent_canon.starts_with(&src_canon) {
        return Err("백업 위치가 zip 폴더 안이에요. zip 폴더 밖(옆 폴더 등)을 골라주세요.".into());
    }
    let base_name = if wanted_name.trim().is_empty() {
        core::folder_backup_name(&folder_name, &backup_stamp(), format)
    } else {
        let n = wanted_name.trim().to_string();
        if n.contains('/') || n.contains('\\') || n.contains("..") || !n.contains("-백업-") {
            return Err("백업 폴더 이름이 잘못됐어요. 미리보기를 다시 해주세요.".into());
        }
        n
    };
    // Never overwrite: same name exists -> -2, -3, ... before extension.
    let (stem, ext) = if let Some(s) = base_name.strip_suffix(".tar.gz") {
        (s.to_string(), ".tar.gz".to_string())
    } else if let Some(s) = base_name.strip_suffix(".zip") {
        (s.to_string(), ".zip".to_string())
    } else {
        (base_name.clone(), String::new())
    };
    let mut name = base_name;
    for i in 2..10000 {
        if !dest_parent.join(&name).exists() {
            break;
        }
        name = format!("{stem}-{i}{ext}");
    }
    Ok((source.to_path_buf(), dest_parent, name))
}

#[tauri::command]
fn folder_backup_preview(
    dir: String,
    dest_parent: String,
    format: String,
) -> Result<FolderBackupPreview, String> {
    let (source, parent, name) = folder_backup_target(&dir, &dest_parent, &format, "")?;
    let (file_count, total_bytes) = folder_stats(&source);
    let free_bytes = free_bytes_at(&parent);
    Ok(FolderBackupPreview {
        source: source.to_string_lossy().into_owned(),
        dest: parent.join(&name).to_string_lossy().into_owned(),
        dest_name: name,
        format,
        file_count,
        total_bytes,
        free_bytes,
        enough: free_bytes >= total_bytes,
    })
}

#[tauri::command]
fn tool_check() -> serde_json::Value {
    let has = |c: &str| {
        Command::new("sh")
            .args(["-c", &format!("command -v {c}")])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    serde_json::json!({ "rclone": has("rclone"), "gh": has("gh"), "cargo": has("cargo"), "unzip": has("unzip"), "git": has("git"), "ssh": has("ssh") })
}

/// Run a fixed set of jobs. Nothing runs without an explicit button press
/// in the UI; this command is only called from those buttons.
#[tauri::command]
fn run_job(
    app: tauri::AppHandle,
    state: State<'_, Jobs>,
    job: String,
    args: Vec<String>,
    job_id: Option<String>,
) -> Result<(), String> {
    let (label, mut cmd) = build_command(&job, &args)?;
    // v51: 베타·메인·서버 빌드 완료 시 결과 .deb 경로 기록 대상.
    let artifact_record = artifact_record_for_job(&job, &args);
    let jobs = app.state::<Jobs>().0.clone();
    let _ = state;
    std::thread::spawn(move || {
        let emit_id = job_id.clone().unwrap_or_default();
        let emit = |line: String| {
            // v34: PC/서버 동시 빌드에서도 로그·완료 판정이 작업별로 갈리게 jobId를 붙인다.
            let _ = app.emit("job-log", serde_json::json!({"jobId": emit_id, "line": line}));
        };
        emit(format!("[시작] {label}"));
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        // Own process group so 취소 can stop deploy.sh and its children.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
        let mut job_ok = false;
        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(id) = &job_id {
                    jobs.lock()
                        .unwrap()
                        .insert(id.clone(), (child.id() as i32, false));
                }
                let out = child.stdout.take().map(|s| {
                    let app2 = app.clone();
                    let emit_id2 = emit_id.clone();
                    std::thread::spawn(move || {
                        let mut reader = BufReader::new(s);
                        let mut raw: Vec<u8> = Vec::new();
                        loop {
                            raw.clear();
                            match read_capped_line(&mut reader, &mut raw, 64 * 1024) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {
                                    let _ = app2.emit(
                                        "job-log",
                                        serde_json::json!({"jobId": emit_id2, "line": String::from_utf8_lossy(&raw).into_owned()}),
                                    );
                                }
                            }
                        }
                    })
                });
                if let Some(err) = child.stderr.take() {
                    let mut reader = BufReader::new(err);
                    let mut raw: Vec<u8> = Vec::new();
                    loop {
                        raw.clear();
                        match read_capped_line(&mut reader, &mut raw, 64 * 1024) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => emit(String::from_utf8_lossy(&raw).into_owned()),
                        }
                    }
                }
                if let Some(h) = out {
                    let _ = h.join();
                }
                match child.wait() {
                    Ok(st) if st.success() => {
                        job_ok = true;
                        // v51: 빌드 결과 .deb 경로를 앱+버전 키로 기록.
                        // 게시가 탐색보다 이 기록을 먼저 쓴다.
                        if let Some(rec) = &artifact_record {
                            match resolve_recorded_deb(rec) {
                                Some(deb) => match record_built_artifact_in(
                                    &artifact_record_file(), &rec.keys, &deb) {
                                    Ok(()) => emit(format!(
                                        "[기록] 게시용 .deb 경로 기록 ({}): {}",
                                        rec.keys.first().cloned().unwrap_or_default(),
                                        deb.display())),
                                    Err(e) => emit(format!(
                                        "[알림] .deb 경로 기록 실패: {e} (게시는 탐색으로 찾아요)")),
                                },
                                None => {}
                            }
                        }
                        emit(format!("[완료] {label}"));
                    }
                    Ok(st) => emit(format!("[실패] {label} (종료 코드 {:?})", st.code())),
                    Err(e) => emit(format!("[실패] {label}: {e}")),
                }
            }
            Err(e) => emit(format!("[실패] {label}: 실행할 수 없어요 ({e})")),
        }
        if let Some(id) = &job_id {
            jobs.lock().unwrap().remove(id);
        }
        let _ = app.emit("job-done", serde_json::json!({"jobId": job_id.clone().unwrap_or_default(), "ok": job_ok}));
    });
    Ok(())
}

#[tauri::command]
fn cancel_job(state: State<'_, Jobs>, job_id: String) -> Result<(), String> {
    // First cancel sends TERM to the whole process group; pressing cancel
    // again force-kills (KILL) a job that ignored TERM. The entry stays
    // until the job actually ends, so the second press can find it.
    let mut jobs = state.0.lock().unwrap();
    match jobs.get_mut(&job_id) {
        Some((pid, already)) => {
            let sig = if *already { "-KILL" } else { "-TERM" };
            *already = true;
            let pid = *pid;
            drop(jobs);
            let _ = Command::new("kill")
                .args([sig, &format!("-{pid}")])
                .status();
            Ok(())
        }
        None => Err("실행 중인 작업이 없어요".into()),
    }
}

fn safe_name(s: &str) -> Result<String, String> {
    if s.is_empty() || s.contains('/') || s.contains("..") {
        return Err("잘못된 이름이에요".into());
    }
    Ok(s.to_string())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// v18: Forgejo push 전 git 준비 스크립트. 소스 폴더가 없거나 비어 있으면
/// 최신 zip을 풀어 채우고, .git이 없으면 git init, remote forgejo 등록,
/// .gitignore(비밀·빌드 산출물 제외)까지 한 번에 준비한다. 기존 소스
/// 폴더 내용은 덮어쓰지 않는다(비어 있을 때만 zip을 푼다).
fn forgejo_prepare_script(src: &str, url: &str, zip: &str, owner: &str) -> String {
    let owner = if owner.trim().is_empty() { "Bufflo" } else { owner.trim() };
    format!(
        "set -e; SRC={src}; URL={url}; ZIP={zip}; OWNER={owner}; \
         echo \"== git 준비: $SRC\"; \
         if [ ! -d \"$SRC\" ] || [ -z \"$(ls -A \"$SRC\" 2>/dev/null)\" ]; then \
           if [ -n \"$ZIP\" ] && [ -f \"$ZIP\" ]; then \
             echo \"소스 폴더가 비어 있어 최신 zip에서 풀어요: $ZIP\"; \
             mkdir -p \"$SRC\"; TMP=$(mktemp -d); unzip -o -q \"$ZIP\" -d \"$TMP\"; \
             COUNT=$(find \"$TMP\" -mindepth 1 -maxdepth 1 | wc -l); \
             FIRST=$(find \"$TMP\" -mindepth 1 -maxdepth 1 | head -1); \
             if [ \"$COUNT\" = 1 ] && [ -d \"$FIRST\" ]; then cp -a \"$FIRST\"/. \"$SRC\"/; \
             else cp -a \"$TMP\"/. \"$SRC\"/; fi; rm -rf \"$TMP\"; \
           else echo \"소스 폴더가 없고 풀 최신 zip도 없어요. zip 감지 후 다시 눌러주세요.\"; exit 1; fi; \
         fi; \
         case \"$URL\" in /*) ;; *) echo \"NFS 저장소 경로는 절대경로여야 해요: $URL\"; exit 1;; esac; \
         APPGIT=$(basename \"$URL\"); \
         ONNFS=0; FOUND=\"\"; FIRSTFOUND=\"\"; \
         while read -r DEV MP FSTYPE REST; do \
           case \"$FSTYPE\" in nfs|nfs4) \
             MP=$(printf %s \"$MP\" | sed 's/\\040/ /g'); \
             case \"$URL\" in \"$MP\"|\"$MP\"/*) ONNFS=1;; esac; \
             if [ -d \"$MP\" ] && [ -w \"$MP\" ]; then \
               if [ -z \"$FIRSTFOUND\" ]; then FIRSTFOUND=\"$MP\"; fi; \
               case \"$DEV\" in *127.0.0.1*) FOUND=\"$MP\";; esac; \
             fi;; \
           esac; \
         done < /proc/mounts; \
         if [ \"$ONNFS\" != 1 ]; then \
           if [ -z \"$FOUND\" ]; then FOUND=\"$FIRSTFOUND\"; fi; \
           if [ -n \"$FOUND\" ]; then \
             echo \"설정 경로가 PC NFS 마운트 아래가 아니에요: $URL\"; \
             URL=\"$FOUND/forgejo-repos/$APPGIT\"; \
             echo \"NFS 마운트 자동 탐지: $FOUND → $URL\"; \
           else \
             echo \"PC에서 NFS 마운트를 못 찾았어요 (/proc/mounts에 nfs 없음). 설정 경로: $URL\"; \
             echo \"NFS를 먼저 마운트한 뒤 다시 눌러주세요. SSH 키는 안 써요.\"; exit 1; \
           fi; \
         fi; \
         if [ ! -d \"$(dirname \"$URL\")\" ]; then mkdir -p \"$(dirname \"$URL\")\" 2>/dev/null || echo \"NFS 공유 폴더에 쓸 수 없어요: $(dirname \"$URL\")\"; fi; \
         if [ ! -w \"$(dirname \"$URL\")\" ]; then echo \"NFS 공유 폴더에 쓸 수 없어요: $(dirname \"$URL\") — 쓰기 권한을 확인하세요. SSH 키는 안 써요.\"; exit 1; fi; \
         if [ ! -d \"$URL\" ]; then echo \"NFS에 bare 저장소 새로 만들어요: $URL\"; git init --bare -b main \"$URL\" >/dev/null 2>&1 || git init --bare \"$URL\" >/dev/null; fi; \
         cd \"$SRC\"; \
         if [ ! -d .git ]; then echo \"git 저장소가 아니라 새로 만들어요 (git init)\"; \
           git init -b main >/dev/null 2>&1 || git init >/dev/null; \
           git symbolic-ref HEAD refs/heads/main 2>/dev/null || true; fi; \
         if [ ! -f .gitignore ]; then \
           printf 'target/\\nnode_modules/\\n*.AppImage\\n.env\\n.env.*\\n!.env.example\\n*.pem\\n*.key\\nid_rsa*\\n' > .gitignore; \
           echo \".gitignore 만들었어요 (target·node_modules·비밀 파일 제외)\"; fi; \
         git config user.name >/dev/null 2>&1 || git config user.name \"$OWNER\"; \
         git config user.email >/dev/null 2>&1 || git config user.email \"$OWNER@localhost\"; \
         if git remote get-url forgejo >/dev/null 2>&1; then git remote set-url forgejo \"$URL\"; \
         else git remote add forgejo \"$URL\"; echo \"remote forgejo 등록: $URL\"; fi; \
         echo \"git 준비 완료: 브랜치 $(git branch --show-current) · $(git remote get-url forgejo)\"",
        src=shell_quote(src), url=shell_quote(url), zip=shell_quote(zip),
        owner=shell_quote(owner))
}

/// Validate a zip path + build dir and return (zip stem, extraction dir).
/// Refuses unsafe zip entries (absolute/../symlink) before extraction.
fn checked_extract_target(zip: &str, build_dir: &str) -> Result<(String, PathBuf), String> {
    if zip.trim().is_empty() || build_dir.trim().is_empty() {
        return Err("zip 경로와 빌드 폴더가 비어 있어요. 설정을 확인해주세요.".into());
    }
    if Path::new(build_dir) == Path::new("/") {
        return Err("빌드 폴더가 루트(/)예요. 설정을 확인해주세요.".into());
    }
    if !Path::new(zip).is_file() {
        return Err(format!("zip 파일을 찾을 수 없어요: {zip}"));
    }
    let raw_name = Path::new(zip)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let name = if raw_name.to_lowercase().ends_with(".zip") {
        raw_name[..raw_name.len() - 4].to_string()
    } else {
        raw_name
    };
    safe_name(&name)?;
    if inspect_zip(Path::new(zip)).unsafe_entry {
        return Err("이 zip 안에 절대경로/../심볼릭 링크 항목이 있어 풀기를 거부했어요.".into());
    }
    Ok((name.clone(), PathBuf::from(build_dir).join(&name)))
}

/// rclone remote folder: relative path segments only, no traversal/options.
fn safe_remote_path(s: &str) -> Result<String, String> {
    let s = s.trim().trim_matches('/');
    if s.is_empty()
        || s.starts_with('-')
        || s.contains(':')
        || s.split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("백업 폴더 이름이 잘못됐어요. 설정을 확인해주세요.".into());
    }
    Ok(s.to_string())
}

/// v74: 구글 백업 루트 폴더. 옛 기본값(bufflo-backup)이 설정에 남아
/// 있어도 oma-software로 올린다. 사용자가 직접 넣은 다른 폴더는 존중.
fn backup_root_folder(s: &str) -> Result<String, String> {
    let f = safe_remote_path(s)?;
    Ok(if f == "bufflo-backup" {
        "oma-software".into()
    } else {
        f
    })
}


// ---- v17 GitHub 게시 (BuffloBuild v41 게시 기능 이식) ----
// 빌드 따로, 게시 따로: 이 작업은 절대 빌드하지 않는다. 최신 zip보다
// 없는 AppImage면 게시를 시작하지 않고 먼저 빌드하라고 한다. 파일명 버전이
// 최신 버전과 일치하면 zip보다 오래돼도 허용한다(zip 재다운로드/복사가
// zip 시각만 새로고침하므로).
// 순서: GitHub 소스 push -> Releases AppImage 첨부 -> buffsw 대기함
// (~/.local/share/buffloswadmin/inbox/, 승인 전 공개 없음, 로그인/토큰 없음).
// 자동 게시 없음: 업로드 탭 버튼 클릭 + 확인창을 거쳐야만 실행된다.
fn publish_resource(name: &str) -> Option<PathBuf> {
    let mut cands = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources").join(name),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join(name));
            cands.push(dir.join("resources").join(name));
            cands.push(dir.join("../lib/BuffloStudio/resources").join(name));
            cands.push(dir.join("../share/BuffloStudio/resources").join(name));
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

fn mtime_secs(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
        .and_then(|x| x.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs()).unwrap_or(0)
}

/// True when the AppImage file name carries this release version
/// (v29 -> "0.29.0" / "_29_" / "-29-"). A version-matched artifact is
/// accepted even if its mtime is older than the zip: re-downloading or
/// re-copying the zip refreshes the zip mtime after the build, and a
/// cached rebuild may not rewrite the AppImage, so mtime alone wrongly
/// blocked publishing BuffloZip v29 right after its build completed.
fn artifact_version_matches(path: &Path, version: &str) -> bool {
    let digits: String = version.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() { return false; }
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    name.contains(&format!(".{}.", digits))
        || name.contains(&format!("_{}_", digits))
        || name.contains(&format!("-{}-", digits))
        || name.contains(&format!("_v{}_", digits))
        || name.contains(&format!("-v{}-", digits))
}

fn normalized_name(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase()).collect()
}

/// AppImages under a folder. With a name filter (shared cargo target /
/// install folders) only files whose normalized name starts with the
/// app name count, so another app's AppImage is never picked.
/// v51: 폴더 이름이 이것이면 빌드 파일 탐색에서 뺀다. 휴지통(.Trash-1000
/// 등)과 lost+found에 남은 옛 .deb가 진짜 빌드 결과로 뽑히면 안 된다.
fn is_excluded_search_component(name: &str) -> bool {
    name.starts_with(".Trash") || name == "lost+found"
        || matches!(name, ".git" | "node_modules")
}

fn path_has_excluded_component(p: &Path) -> bool {
    p.components().any(|c| {
        is_excluded_search_component(&c.as_os_str().to_string_lossy())
    })
}

/// v51: 찾은 곳 목록·탐색 대상 정리. 실제 디렉터리만 남기고(파일인 경로
/// 제외), 휴지통/lost+found를 빼고, 중복을 지우며 순서를 지킨다.
fn clean_search_dirs(candidates: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for c in candidates {
        if c.is_dir() && !path_has_excluded_component(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// 실패 메시지의 찾은 곳 목록: 실제 디렉터리만, 최대 8곳 + 나머지 개수.
fn format_searched_dirs(searched: &[PathBuf]) -> String {
    let clean = clean_search_dirs(searched.to_vec());
    if clean.is_empty() { return "없음".into(); }
    let shown: Vec<String> = clean.iter().take(8)
        .map(|p| p.display().to_string()).collect();
    if clean.len() > 8 {
        format!("{} 외 {}곳", shown.join(", "), clean.len() - 8)
    } else {
        shown.join(", ")
    }
}

/// v51: cargo target 탐색 순서. 환경변수·cargo config가 먼저, 그다음
/// 실제 target인 /mnt/data/user/.cache/cargo-target, 홈 캐시, 나머지
/// /mnt/data/* (휴지통·lost+found·파일인 항목 제외, 이름순).
fn ordered_cargo_targets(
    env_and_config: Vec<PathBuf>,
    home: &Path,
    mnt_data_entries: Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let push = |p: PathBuf, out: &mut Vec<PathBuf>| {
        if !path_has_excluded_component(&p) && !out.contains(&p) {
            out.push(p);
        }
    };
    for t in env_and_config { push(t, &mut out); }
    push(PathBuf::from("/mnt/data/user/.cache/cargo-target"), &mut out);
    push(home.join(".cache/cargo-target"), &mut out);
    let mut rest: Vec<PathBuf> = mnt_data_entries.into_iter()
        .filter(|e| e.is_dir()
            && !is_excluded_search_component(
                &e.file_name().unwrap_or_default().to_string_lossy()))
        .map(|e| e.join(".cache/cargo-target"))
        .collect();
    rest.sort();
    for t in rest { push(t, &mut out); }
    out
}

/// v51: 빌드 완료 때 기록한 .deb 경로(build-artifacts.json, 앱+버전 키).
/// 게시는 이 기록을 먼저 쓰고, 기록이 없거나 파일이 없으면 탐색한다.
fn artifact_record_file() -> PathBuf {
    data_dir().join("build-artifacts.json")
}

fn artifact_record_keys(app_id: &str, app_name: &str, version: &str) -> Vec<String> {
    let ver = version.trim().to_lowercase();
    let mut keys = Vec::new();
    for raw in [app_id, app_name] {
        let n = normalized_name(raw);
        if !n.is_empty() && !ver.is_empty() {
            let k = format!("{n}@{ver}");
            if !keys.contains(&k) { keys.push(k); }
        }
    }
    keys
}

fn artifact_record_lock() -> &'static Mutex<()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn record_built_artifact_in(
    file: &Path,
    keys: &[String],
    artifact: &Path,
) -> Result<(), String> {
    if keys.is_empty() || !artifact.is_file() {
        return Err("기록할 앱/버전이나 .deb 파일이 없어요".into());
    }
    let _guard = artifact_record_lock().lock().unwrap();
    let mut map = std::fs::read_to_string(file).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for k in keys {
        map.insert(k.clone(),
            serde_json::Value::String(artifact.to_string_lossy().into_owned()));
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::Value::Object(map).to_string())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

fn recorded_artifact_in(file: &Path, keys: &[String], ext: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    for k in keys {
        if let Some(p) = value.get(k).and_then(|v| v.as_str()) {
            let path = PathBuf::from(p);
            if path.is_file()
                && p.to_lowercase().ends_with(ext)
                && !path_has_excluded_component(&path) {
                return Some(path);
            }
        }
    }
    None
}

/// 기록 경로가 이 버전 게시 파일로 쓸 만한지: 파일명 버전이 맞거나
/// zip보다 새것이면 쓴다(기존 규칙 유지). 아니면 탐색으로 폴백한다.
fn recorded_artifact_usable(p: &Path, version: &str, zip_mtime: u64) -> bool {
    artifact_version_matches(p, version) || mtime_secs(p) >= zip_mtime
}

/// v52: batch fastest path. If this app+version already has a built
/// .deb recorded (v51 build-artifacts.json) and the file still exists
/// and is usable for publishing (same rule as publish), return its
/// path so the batch skips rebuilding an unchanged app. None means
/// build for real.
#[tauri::command]
fn recorded_deb_path(app_id: String, app_name: String, version: String,
                     zip_path: String) -> Option<String> {
    let keys = artifact_record_keys(&app_id, &app_name, &version);
    let p = recorded_artifact_in(&artifact_record_file(), &keys, ".deb")?;
    let zip_mtime = if zip_path.trim().is_empty() {
        0
    } else {
        mtime_secs(Path::new(&zip_path))
    };
    if recorded_artifact_usable(&p, &version, zip_mtime) {
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    }
}

/// 빌드 스크립트가 .deb 경로를 적어 둘 파일. 앱+버전마다 따로 둬서
/// PC/서버 동시 빌드에서도 섞이지 않는다.
fn deb_path_file_for(keys: &[String]) -> Option<PathBuf> {
    let key = keys.first()?;
    let safe: String = key.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    Some(data_dir().join(format!("deb-path-{safe}.txt")))
}

struct ArtifactRecord {
    keys: Vec<String>,
    version: String,
    deb_path_file: Option<PathBuf>,
    scan_dir: Option<PathBuf>,
}

/// 베타(run_method)·메인(build_zip)·서버 빌드(server_build) 완료 시
/// .deb 경로를 기록할 대상. 앱 id/이름/버전은 UI가 넘기고, 없으면
/// zip 파일명에서 뽑는다(omacommftp-261224-v13.zip -> omacommftp@v13).
fn artifact_record_for_job(job: &str, args: &[String]) -> Option<ArtifactRecord> {
    let a = |i: usize| args.get(i).cloned().unwrap_or_default();
    let (zip, build_dir, app_id, version, app_name, server) = match job {
        "build_zip" => (a(0), a(1), a(2), a(3), a(4), false),
        "run_method" => (a(0), a(1), a(3), a(4), a(5), false),
        "server_build" => (a(0), a(1), a(3), a(4), String::new(), true),
        _ => return None,
    };
    let stem = Path::new(&zip).file_stem()
        .unwrap_or_default().to_string_lossy().into_owned();
    let (zip_app, zip_ver) = match stem.rsplit_once("-v") {
        Some((head, tail)) if !tail.is_empty()
            && tail.chars().all(|c| c.is_ascii_digit()) => {
            // 날짜 꼬리(-261224)도 떼어 앱 이름만 남긴다.
            let app = match head.rsplit_once('-') {
                Some((h, d)) if d.len() == 6
                    && d.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
                _ => head.to_string(),
            };
            (app, format!("v{tail}"))
        }
        _ => (stem.clone(), String::new()),
    };
    let app_id = if app_id.trim().is_empty() { zip_app } else { app_id };
    let version = if version.trim().is_empty() { zip_ver } else { version };
    let keys = artifact_record_keys(&app_id, &app_name, &version);
    if keys.is_empty() { return None; }
    let scan_dir = if server {
        checked_extract_target(&zip, &build_dir).ok().map(|(_, d)| d)
    } else { None };
    Some(ArtifactRecord {
        deb_path_file: if server { None } else { deb_path_file_for(&keys) },
        keys,
        version,
        scan_dir,
    })
}

/// 빌드 성공 뒤 기록할 .deb를 찾는다: 스크립트가 적어 둔 경로 먼저,
/// 서버 빌드는 가져온 폴더 맨 위의 버전 맞는 .deb.
fn resolve_recorded_deb(rec: &ArtifactRecord) -> Option<PathBuf> {
    if let Some(f) = &rec.deb_path_file {
        if let Ok(text) = std::fs::read_to_string(f) {
            let p = PathBuf::from(text.trim());
            if p.is_file()
                && p.to_string_lossy().to_lowercase().ends_with(".deb")
                && !path_has_excluded_component(&p) {
                return Some(p);
            }
        }
    }
    if let Some(dir) = &rec.scan_dir {
        let mut cands: Vec<PathBuf> = std::fs::read_dir(dir).ok()?
            .flatten().map(|e| e.path())
            .filter(|p| p.is_file()
                && p.to_string_lossy().to_lowercase().ends_with(".deb"))
            .collect();
        cands.sort();
        return cands.into_iter()
            .filter(|p| artifact_version_matches(p, &rec.version))
            .max_by_key(|p| mtime_secs(p));
    }
    None
}

/// AppImages/.deb under a folder. With name filters (shared cargo target /
/// install folders) only files whose normalized name starts with one of
/// the filters count, so another app's file is never picked. v51: 앱
/// 이름(OMA-CommanderFTP)과 id(omacommftp, productName OMACOMMFTP)가
/// 다를 수 있어 둘 다 본다. 이름만 보면 진짜 .deb를 못 찾았다.
fn collect_artifacts(root: &Path, name_filters: &[String], shallow: bool, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if path_has_excluded_component(root) { return out; }
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            seen += 1; if seen > 100_000 { return out; }
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !is_excluded_search_component(&name)
                    && (!shallow || depth < 2) {
                    stack.push((path, depth + 1));
                }
            } else if name.to_lowercase().ends_with(ext) {
                let ok = name_filters.is_empty() || {
                    let n = normalized_name(&name);
                    name_filters.iter().any(|f| !f.is_empty() && n.starts_with(f.as_str()))
                };
                if ok { out.push(path); }
            }
        }
    }
    out
}

fn expand_home(s: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    if s == "~" || s == "$HOME" { return PathBuf::from(home); }
    if let Some(rest) = s.strip_prefix("~/") {
        return PathBuf::from(home).join(rest);
    }
    if let Some(rest) = s.strip_prefix("$HOME/") {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(s)
}

/// [build] target-dir from a cargo config file, if present.
fn cargo_config_target_dir(cfg: &Path, base: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(cfg).ok()?;
    let mut in_build = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_build = t.trim_matches(|c| c == '[' || c == ']' || c == ' ') == "build";
            continue;
        }
        if in_build && t.starts_with("target-dir") {
            if let Some(eq) = t.find('=') {
                let v = t[eq + 1..].trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    let p = expand_home(v);
                    return Some(if p.is_absolute() { p } else { base.join(p) });
                }
            }
        }
    }
    None
}

/// Where a built AppImage can actually be. The build folder is only one
/// place: with an external CARGO_TARGET_DIR (Bufflo PC:
/// /mnt/data/user/.cache/cargo-target) Tauri puts the bundle in
/// <target>/release/bundle/appimage/, outside the extracted source, and
/// --install copies it under ~/.local/opt. v25 searched only the build
/// folder, so a real publish said "no AppImage" right after a build
/// (dry-run passed because it does not require the file).
fn publish_artifact(dest: &Path, source: &Path, app_id: &str, app_name: &str, version: &str, artifact_kind: &str, zip_path: &Path)
    -> (Option<PathBuf>, Vec<PathBuf>)
{
    publish_artifact_with_record(dest, source, app_id, app_name, version,
        artifact_kind, zip_path, &artifact_record_file())
}

fn publish_artifact_with_record(dest: &Path, source: &Path, app_id: &str, app_name: &str, version: &str, artifact_kind: &str, zip_path: &Path, record_file: &Path)
    -> (Option<PathBuf>, Vec<PathBuf>)
{
    let ext = if artifact_kind == "ubuntu" { ".deb" } else { ".appimage" };
    let bundle_dir = if artifact_kind == "ubuntu" { "deb" } else { "appimage" };
    // v51: 베타·메인 빌드 완료 때 기록한 .deb 경로를 먼저 쓴다.
    // 기록이 없거나 파일이 없거나 버전이 안 맞으면 아래 탐색으로 폴백.
    if artifact_kind == "ubuntu" {
        let keys = artifact_record_keys(app_id, app_name, version);
        if let Some(p) = recorded_artifact_in(record_file, &keys, ext) {
            if recorded_artifact_usable(&p, version, mtime_secs(zip_path)) {
                let searched = p.parent().map(|d| vec![d.to_path_buf()])
                    .unwrap_or_default();
                return (Some(p), clean_search_dirs(searched));
            }
        }
    }
    // 이름 필터는 앱 이름과 id 둘 다: productName(OMACOMMFTP)이 표시
    // 이름(OMA-CommanderFTP)과 다르면 이름만으로는 못 찾는다.
    let mut filters: Vec<String> = Vec::new();
    for raw in [app_name, app_id] {
        let n = normalized_name(raw);
        if !n.is_empty() && !filters.contains(&n) { filters.push(n); }
    }
    let mut found: Vec<PathBuf> = Vec::new();
    let mut searched: Vec<PathBuf> = Vec::new();
    // 1) Extracted build folder / source tree (this app only).
    for root in [dest, source] {
        searched.push(root.to_path_buf());
        found.extend(collect_artifacts(root, &[], false, ext));
    }
    // 2) Cargo target folders: env, cargo config, 실제 target(z), 캐시.
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut env_and_config: Vec<PathBuf> = Vec::new();
    if let Ok(v) = std::env::var("CARGO_TARGET_DIR") {
        if !v.trim().is_empty() { env_and_config.push(expand_home(v.trim())); }
    }
    for cfg in [home.join(".cargo/config.toml"), home.join(".cargo/config")] {
        if let Some(t) = cargo_config_target_dir(&cfg, &home) { env_and_config.push(t); }
    }
    for cfg in [source.join(".cargo/config.toml"), source.join(".cargo/config"),
                source.join("src-tauri/.cargo/config.toml"),
                source.join("src-tauri/.cargo/config")] {
        if let Some(t) = cargo_config_target_dir(&cfg, source) { env_and_config.push(t); }
    }
    let mnt_entries: Vec<PathBuf> = std::fs::read_dir("/mnt/data")
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    for t in ordered_cargo_targets(env_and_config, &home, mnt_entries) {
        let bundle = t.join(format!("release/bundle/{bundle_dir}"));
        searched.push(bundle.clone());
        found.extend(collect_artifacts(&bundle, &filters, true, ext));
    }
    // 3) Installed copies (--install).
    for root in [home.join(".local/opt"), home.join(".local/bin")] {
        searched.push(root.clone());
        found.extend(collect_artifacts(&root, &filters, false, ext));
    }
    // 4) Path printed in build-appimage.log, if it still exists.
    for log in [source.join("build-appimage.log"), dest.join("build-appimage.log")] {
        if let Ok(text) = std::fs::read_to_string(&log) {
            for tok in text.split_whitespace() {
                let tok = tok.trim_matches(|c| c == '"' || c == '\'' || c == ':');
                if tok.to_lowercase().ends_with(ext) {
                    let p = PathBuf::from(tok);
                    let n = normalized_name(
                        &p.file_name().unwrap_or_default().to_string_lossy());
                    if p.is_file()
                        && !path_has_excluded_component(&p)
                        && filters.iter().any(|f| n.starts_with(f.as_str())) {
                        found.push(p);
                    }
                }
            }
        }
    }
    // 중복 제거는 순서를 지킨다: 먼저 찾은 곳(우선순위)이 동점이면 이긴다.
    let mut uniq: Vec<PathBuf> = Vec::new();
    for p in found { if !uniq.contains(&p) { uniq.push(p); } }
    // Prefer a file naming this version (v29 -> 0.29.0), then newest.
    let mut best: Option<PathBuf> = None;
    for p in uniq {
        let better = match &best {
            None => true,
            Some(b) => (artifact_version_matches(&p, version), mtime_secs(&p))
                > (artifact_version_matches(b, version), mtime_secs(b)),
        };
        if better { best = Some(p); }
    }
    (best, clean_search_dirs(searched))
}

/// Inner source folder of an extracted zip (folder holding build-appimage.sh
/// or Cargo.toml or tauri.conf), else the extraction root itself.
fn extracted_source(dest: &Path) -> PathBuf {
    let mut stack = vec![(dest.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if dir.join("build-appimage.sh").is_file()
            || dir.join("src-tauri/tauri.conf.json").is_file()
            || dir.join("docker-compose.yml").is_file() {
            return dir;
        }
        if depth < 2 {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() { if e.path().is_dir() { stack.push((e.path(), depth + 1)); } }
            }
        }
    }
    dest.to_path_buf()
}

fn build_command(job: &str, args: &[String]) -> Result<(String, Command), String> {
    let a = |i: usize| args.get(i).cloned().unwrap_or_default();
    match job {
        // args: zip_path, build_dir
        "build_zip" => {
            let zip = a(0);
            let (name, dest) = checked_extract_target(&zip, &a(1))?;
            // v36: 메인 단계는 Ubuntu 빠른 빌드(.deb만) + .deb 안 실행
            // 파일 설치(~/.local, sudo 없음). AppImage 포장은 최종
            // 배포 때 build_appimage 버튼으로만 한다.
            let script = format!(
                "set -e; mkdir -p {d}; unzip -o -q {z} -d {d}; cd {d}\necho 'Ubuntu 빠른 빌드: .deb만 만들어요. AppImage 포장은 최종 배포 때만 해요.'\ninner=$(find . -maxdepth 2 -name build-appimage.sh | head -1)\nif [ -n \"$inner\" ]; then cd \"$(dirname \"$inner\")\"; fi\ndeb=''\nif [ -f src-tauri/tauri.conf.json ]; then\nprod=$(sed -n 's/.*\"productName\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p' src-tauri/tauri.conf.json | head -1)\nprodn=$(printf %s \"$prod\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')\ncargo tauri build --bundles deb\ncandfile=$(mktemp)\nfor d in \"${{CARGO_TARGET_DIR:-}}\" src-tauri/target target /mnt/data/user/.cache/cargo-target \"$HOME/.cache/cargo-target\" /mnt/data/*/.cache/cargo-target; do\ncase \"$d\" in */.Trash*/*|*/lost+found/*) continue;; esac\nif [ -n \"$d\" ] && [ -d \"$d/release/bundle/deb\" ]; then find \"$d/release/bundle/deb\" -maxdepth 1 -name '*.deb' -type f -printf '%T@ %p\\n' >> \"$candfile\"; fi\ndone\nsort -nr \"$candfile\" > \"$candfile.sorted\"\nwhile read -r ts f; do bn=$(basename \"$f\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9.'); case \"$bn\" in \"$prodn\"*) deb=\"$f\"; break;; esac; done < \"$candfile.sorted\"\nrm -f \"$candfile\" \"$candfile.sorted\"\nif [ -z \"$deb\" ]; then echo '빌드는 끝났는데 .deb 파일을 못 찾았어요 (bundle/deb 확인).'; exit 1; fi\ncase \"$deb\" in /*) ;; *) deb=\"$(pwd)/$deb\";; esac\necho \"Ubuntu .deb 완성: $deb\"\nif [ -n \"${{DEB_PATH_FILE:-}}\" ]; then printf %s \"$deb\" > \"$DEB_PATH_FILE\"; fi\nelif [ -f package.json ] && grep -q electron-builder package.json; then\necho 'Electron 앱이에요. electron-builder로 .deb만 만들어요.'\nif [ -f build-deb.sh ]; then chmod +x build-deb.sh; ./build-deb.sh --install; deb=$(ls -t dist/*.deb 2>/dev/null | head -1); case \"$deb\" in /*) ;; *) deb=\"$(pwd)/$deb\";; esac; skip_install=1; else if [ -f package-lock.json ]; then npm ci; else npm install; fi; npx electron-builder --linux deb; deb=$(ls -t dist/*.deb 2>/dev/null | head -1); case \"$deb\" in /*) ;; *) deb=\"$(pwd)/$deb\";; esac; echo \"Ubuntu .deb 완성: $deb\"; if [ -n \"${{DEB_PATH_FILE:-}}\" ]; then printf %s \"$deb\" > \"$DEB_PATH_FILE\"; fi; fi\nelif [ -f Cargo.toml ]; then cargo build --release\nelif [ -f src-tauri/Cargo.toml ]; then cd src-tauri; cargo build --release; cd ..\nelse echo '빌드 방법을 못 찾았어요 (src-tauri/tauri.conf.json/package.json/Cargo.toml 없음)'; exit 1; fi\nif [ -n \"$deb\" ] && [ \"${{skip_install:-0}}\" != 1 ]; then\ntmp=$(mktemp -d); bin=''\nif command -v dpkg-deb >/dev/null 2>&1 && dpkg-deb -x \"$deb\" \"$tmp\"; then bin=$(find \"$tmp/usr/bin\" -maxdepth 1 -type f 2>/dev/null | head -1); fi\nif [ -z \"$bin\" ]; then echo '.deb 안 실행 파일을 못 찾아 설치를 멈췄어요.'; rm -rf \"$tmp\"; exit 1; fi\nbinname=$(basename \"$bin\"); opt=\"$HOME/.local/opt/$binname\"\nmkdir -p \"$opt\" \"$HOME/.local/bin\" \"$HOME/.local/share/applications\"\ninstall -m 755 \"$bin\" \"$opt/$binname\"\nln -sfn \"$opt/$binname\" \"$HOME/.local/bin/$binname\"\ncp -f \"$deb\" \"$opt/\"\ndesk=$(find \"$tmp/usr/share/applications\" -maxdepth 1 -name '*.desktop' 2>/dev/null | head -1)\nif [ -n \"$desk\" ]; then sed \"s|^Exec=.*|Exec=$opt/$binname %F|\" \"$desk\" > \"$HOME/.local/share/applications/$(basename \"$desk\")\"; echo \"메뉴 등록: $HOME/.local/share/applications/$(basename \"$desk\")\"; fi\nif [ -d \"$tmp/usr/share/icons\" ]; then mkdir -p \"$HOME/.local/share/icons\"; cp -r \"$tmp/usr/share/icons/.\" \"$HOME/.local/share/icons/\" 2>/dev/null || true; fi\nrm -rf \"$tmp\"\necho \"메인 설치 완료: $opt/$binname\"\necho 'Ubuntu 게시는 업로드 탭 1번(.deb), AppImage는 최종 배포 때만 따로 빌드해요.'\nfi",
                d = shell_quote(&dest.to_string_lossy()),
                z = shell_quote(&zip));
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            // v51: 메인 빌드가 만든 .deb 경로를 적어 두게 해서, 완료
            // 뒤 앱+버전 키로 기록하고 게시가 그 경로를 먼저 쓴다.
            if let Some(rec) = artifact_record_for_job("build_zip", args) {
                if let Some(f) = &rec.deb_path_file {
                    if let Some(parent) = f.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::remove_file(f);
                    c.env("DEB_PATH_FILE", f);
                }
            }
            Ok((format!("빌드 {name}"), c))
        }
        // args: zip_path, build_dir
        // v36: AppImage는 최종 배포 때만 이 버튼으로 빌드한다.
        // 베타·메인 단계는 .deb 빠른 빌드라 AppImage를 만들지 않는다.
        "build_appimage" => {
            let zip = a(0);
            let (name, dest) = checked_extract_target(&zip, &a(1))?;
            let script = format!(
                "set -e; mkdir -p {d}; unzip -o -q {z} -d {d}; cd {d}; \
                 echo '최종 배포용 AppImage 빌드예요. 베타·메인은 .deb 빠른 빌드를 써요.'; \
                 inner=$(find . -maxdepth 2 -name build-appimage.sh | head -1); \
                 if [ -n \"$inner\" ]; then cd \"$(dirname \"$inner\")\"; chmod +x build-appimage.sh; ./build-appimage.sh; \
                 elif [ -f src-tauri/tauri.conf.json ]; then APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 cargo tauri build --bundles appimage; \
                 else echo 'AppImage 빌드 방법을 못 찾았어요 (build-appimage.sh/src-tauri 없음)'; exit 1; fi; \
                 echo 'AppImage 빌드 완료. 업로드 탭 2번으로 같은 Releases에 붙이세요.'",
                d = shell_quote(&dest.to_string_lossy()),
                z = shell_quote(&zip));
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            Ok((format!("AppImage 최종 빌드 {name}"), c))
        }
        // args: zip_path, remote, folder
        "rclone_backup" => {
            let mut c = Command::new("rclone");
            c.args([
                "copy",
                &a(0),
                &format!("{}:{}/zip", safe_name(&a(1))?, backup_root_folder(&a(2))?),
                "--progress",
                "--stats-one-line",
            ]);
            Ok((
                format!(
                    "구글 백업 {}",
                    Path::new(&a(0))
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                ),
                c,
            ))
        }
        // args: remote, folder
        "rclone_list" => {
            let mut c = Command::new("rclone");
            c.args([
                "lsf",
                &format!("{}:{}", safe_name(&a(0))?, backup_root_folder(&a(1))?),
                "--format",
                "pst",
            ]);
            Ok(("백업 목록".into(), c))
        }
        // args: remote, folder, file, dest_dir
        "rclone_restore" => {
            let mut c = Command::new("rclone");
            c.args([
                "copy",
                &format!(
                    "{}:{}/zip/{}",
                    safe_name(&a(0))?,
                    backup_root_folder(&a(1))?,
                    safe_name(&a(2))?
                ),
                &a(3),
                "--progress",
                "--stats-one-line",
            ]);
            Ok((format!("복원 {}", a(2)), c))
        }
        // v74: 구글 /oma-software 폴더를 만들고 안에 zip·zip-internal·src·studio를 각각 만들어 백업.
        // v72 args: remote, folder, zip_dir, internal_zip_dir, source_root, dry(1/0)
        // 한 번에 전부 rclone 구글 백업. 자동 실행 없음(UI 버튼+확인 후만).
        // 삭제(sync) 없이 copy만, 없는 대상은 건너뛰고 실패로 세지 않음,
        // 하나 실패해도 나머지는 계속하고 마지막에 요약+실패 개수 반환.
        "rclone_backup_all" => {
            let remote = safe_name(&a(0))?;
            let folder = backup_root_folder(&a(1))?;
            let dry = if a(5) == "1" { "--dry-run" } else { "" };
            let script = format!(
                "remote={remote}; folder={folder}; dry={dry}\n\
                 if ! command -v rclone >/dev/null 2>&1; then echo '[실패] rclone이 없어요. 설치 후 다시 눌러주세요.'; exit 1; fi\n\
                 if ! rclone listremotes 2>/dev/null | grep -qx \"$remote:\"; then echo \"[실패] rclone remote '$remote:'가 없어요. rclone config에서 구글 드라이브 remote를 먼저 만들어주세요. (토큰은 Studio에 저장하지 않아요)\"; exit 1; fi\n\
                 [ -n \"$dry\" ] && echo '[미리보기] dry-run이라 실제로 올리지 않아요.'\n\
                 echo \"[폴더] $remote:/$folder/ 아래 zip · zip-internal · src · studio 폴더를 각각 만들어요\"\n\
                 if [ -z \"$dry\" ]; then for d in \"\" zip zip-internal src studio; do rclone mkdir \"$remote:$folder${{d:+/$d}}\" >/dev/null 2>&1 || true; done; fi\n\
                 ok=0; fail=0; skip=0\n\
                 bk() {{\n\
                   label=\"$1\"; src=\"$2\"; dst=\"$3\"; shift 3\n\
                   if [ ! -e \"$src\" ]; then echo \"[건너뜀] $label: $src 없음\"; skip=$((skip+1)); return; fi\n\
                   echo \"[백업 시작] $label: $src -> $remote:$folder/$dst\"\n\
                   if rclone copy \"$src\" \"$remote:$folder/$dst\" --progress --stats-one-line --stats 2s --transfers 4 $dry \"$@\"; then\n\
                     echo \"[완료] $label\"; ok=$((ok+1))\n\
                   else echo \"[실패] $label (위 rclone 오류 확인)\"; fail=$((fail+1)); fi\n\
                 }}\n\
                 bk '배포용 zip 폴더' {zip} zip\n\
                 bk '내부용 zip 폴더' {izip} zip-internal\n\
                 bk '소스 폴더' {src} src --exclude 'target/**' --exclude 'node_modules/**' --exclude '.git/**'\n\
                 bk 'Studio DB' \"$HOME/.local/share/bufflostudio/studio.db\" studio\n\
                 echo \"[전부 백업 요약] 완료 $ok · 실패 $fail · 건너뜀 $skip\"\n\
                 [ \"$fail\" -eq 0 ]",
                remote = shell_quote(&remote),
                folder = shell_quote(&folder),
                dry = shell_quote(dry),
                zip = shell_quote(&a(2)),
                izip = shell_quote(&a(3)),
                src = shell_quote(&a(4)),
            );
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            Ok(("한번에 전부 구글 백업".into(), c))
        }
        // args: repo, tag, file  (manual only, UI confirms first)
        "gh_release" => {
            if a(0).split('/').count() != 2
                || a(0).starts_with('-')
                || a(1).is_empty()
                || a(1).starts_with('-')
                || !Path::new(&a(2)).is_file()
            {
                return Err("GitHub 저장소/태그/파일을 확인해주세요.".into());
            }
            let mut c = Command::new("gh");
            c.args([
                "release",
                "create",
                &a(1),
                &a(2),
                "--repo",
                &a(0),
                "--title",
                &a(1),
                "--notes",
                "BuffloStudio에서 수동 게시",
            ]);
            Ok((format!("GitHub 릴리스 {} {}", a(0), a(1)), c))
        }

        // args: app_id, name, kind(desktop|site), latest, zip_path, build_dir,
        //       source_root, org, notes, do_github(1/0), do_release, do_sw, dry_run, artifact_kind(ubuntu|appimage)
        "github_publish" => {
            let dry = a(12) == "1";
            let artifact_kind = if a(13) == "ubuntu" { "ubuntu" } else { "appimage" };
            let artifact_label = if artifact_kind == "ubuntu" { "Ubuntu .deb" } else { "AppImage" };
            let (zip_name, dest) = checked_extract_target(&a(4), &a(5))?;
            // Source: extracted build folder first (that is what was built),
            // else the dev source folder. Never extracts/builds here.
            let extracted = extracted_source(&dest);
            let dev_source = PathBuf::from(&a(6)).join(&a(0));
            let source = if extracted.join("build-appimage.sh").is_file()
                || extracted.join("src-tauri/tauri.conf.json").is_file()
                || extracted.join("docker-compose.yml").is_file() {
                extracted
            } else if dev_source.is_dir() { dev_source } else {
                return Err(format!("게시할 소스를 못 찾았어요. 먼저 빌드·테스트 탭에서 {}를 빌드하세요. (찾은 곳: {}, {})",
                    zip_name, dest.display(), dev_source.display()));
            };
            let kind = if a(2) == "site" { "docker" } else { "linux" };
            // Build/publish separate: require a current artifact, never build.
            let artifact = if kind == "docker" { None } else {
                let (found, searched) = publish_artifact(&dest, &source, &a(0), &a(1), &a(3), artifact_kind, Path::new(&a(4)));
                match found {
                    Some(p) if dry
                        || artifact_version_matches(&p, &a(3))
                        || mtime_secs(&p) >= mtime_secs(Path::new(&a(4))) => Some(p),
                    Some(p) => return Err(format!(
                        "빌드 파일이 zip보다 오래됐어요: {} — 먼저 빌드하세요. 게시는 빌드하지 않습니다.", p.display())),
                    None if dry => None,
                    None => return Err(format!(
                        "빌드 파일({})이 없어요. 먼저 빌드하세요. 게시는 빌드하지 않습니다. 찾은 곳: {}", artifact_label,
                        format_searched_dirs(&searched))),
                }
            };
            let script = publish_resource("bufflo_release.py")
                .ok_or("게시 스크립트(bufflo_release.py)를 앱 안에서 못 찾았어요.")?;
            let org = if a(7).trim().is_empty() { "bufflo-apps".to_string() } else { a(7) };
            if org.starts_with('-') || org.contains('/') || org.contains(char::is_whitespace) {
                return Err("GitHub 조직 이름을 확인해주세요 (설정).".into());
            }
            let opts = serde_json::json!({
                "org": org,
                "do_github": a(9) != "0",
                "do_release": a(10) != "0",
                "do_sw": a(11) != "0",
                "screenshot": "", "capture": false, "dry_run": dry, "artifact_kind": artifact_kind,
                "artifacts": artifact.as_ref().map(|p| {
                    let mut m = serde_json::Map::new();
                    m.insert(a(0), serde_json::Value::String(p.to_string_lossy().into_owned()));
                    m
                }).unwrap_or_default(),
                "programs": [{
                    "id": a(0), "name": a(1), "kind": kind,
                    "source": source.to_string_lossy(),
                    "version": a(3), "slug": a(0),
                    "zip_path": a(4), "notes": a(8),
                    "build_cmd": "", "run_cmd": "", "enabled": true
                }]
            });
            let dir = data_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let opts_path = dir.join(format!("github-publish-opts-{}.json", std::process::id()));
            std::fs::write(&opts_path, opts.to_string()).map_err(|e| e.to_string())?;
            // AppImage sets PYTHONHOME/PYTHONPATH/LD_LIBRARY_PATH for its
            // bundled runtime; inheriting them makes the system python3
            // fail with "No module named 'encodings'". Run the publish
            // script with a clean environment and isolated mode (-I).
            let script_cmd = format!(
                "trap 'rm -f {opts}' EXIT; echo '게시 순서: GitHub 소스 → Releases → buffsw 대기함 (자동 게시 없음, 빌드 안 함)'; echo 소스: {srcq}; {art} PY=/usr/bin/python3; [ -x \"$PY\" ] || PY=python3; env -u PYTHONHOME -u PYTHONPATH -u PYTHONSTARTUP -u PYTHONEXECUTABLE -u PYTHONUSERBASE -u VIRTUAL_ENV -u LD_LIBRARY_PATH -u APPDIR -u APPIMAGE \"$PY\" -I -u {script} {opts}",
                opts = shell_quote(&opts_path.to_string_lossy()),
                srcq = shell_quote(&source.to_string_lossy()),
                art = artifact.as_ref().map(|p| format!("echo 빌드파일: {};", shell_quote(&p.to_string_lossy()))).unwrap_or_default(),
                script = shell_quote(&script.to_string_lossy()));
            let mut c = Command::new("bash");
            c.args(["-c", &script_cmd]);
            Ok((format!("GitHub 게시 {} {} {} (소스→Releases→buffsw 대기함{})",
                a(1), a(3), artifact_label, if dry { ", 미리보기" } else { "" }), c))
        }
        // args: zip_path, build_dir, mode ("beta" | "main")
        // Web-service deploy, BuildTest-run style: unzip into the build
        // folder and run its deploy.sh. Manual button press only.
        "deploy_zip" => {
            let zip = a(0);
            let mode = a(2);
            let (name, dest) = checked_extract_target(&zip, &a(1))?;
            let arg = if mode == "beta" { " beta" } else { "" };
            let script = format!(
                "set -e; mkdir -p {d}; unzip -o -q {z} -d {d}; \
                 cd {d}; inner=$(find . -maxdepth 2 -name deploy.sh | head -1); \
                 if [ -z \"$inner\" ]; then echo 'deploy.sh가 없어요. 배포할 수 없어요.'; exit 1; fi; \
                 cd \"$(dirname \"$inner\")\"; chmod +x deploy.sh; ./deploy.sh{arg}",
                d = shell_quote(&dest.to_string_lossy()),
                z = shell_quote(&zip),
                arg = arg);
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            Ok((
                format!(
                    "배포({}) {name}",
                    if mode == "beta" { "베타" } else { "메인" }
                ),
                c,
            ))
        }
        // args: zip_path, build_dir, method_id, app_id, version, app_name (v51 기록용)
        // The method is re-detected from the zip here, so the UI can only
        // run a method that actually exists inside that zip.
        "run_method" => {
            let zip = a(0);
            let method_id = a(2);
            let (name, dest) = checked_extract_target(&zip, &a(1))?;
            let web = core::is_web_zip(&format!("{name}.zip"));
            let method = zip_methods(Path::new(&zip), web)
                .into_iter()
                .find(|m| m.id == method_id)
                .ok_or("이 zip에서 그 실행 방법을 못 찾았어요. zip 감지를 다시 해주세요.")?;
            let q = shell_quote;
            let cd = if method.workdir.is_empty() {
                String::new()
            } else {
                format!("cd {}; ", q(&method.workdir))
            };
            let script = format!(
                "set -e; mkdir -p {d}; unzip -o -q {z} -d {d}; cd {d}; {cd}echo '실행: {label}'; {cmd}",
                d = q(&dest.to_string_lossy()),
                z = q(&zip),
                cd = cd,
                label = method.label.replace('\'', ""),
                cmd = method.command
            );
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            // v51: 베타 빌드(BuildTest .deb)도 같은 기록을 남긴다.
            // .deb를 안 만드는 실행 방법이면 파일이 안 생겨 기록 없음.
            if let Some(rec) = artifact_record_for_job("run_method", args) {
                if let Some(f) = &rec.deb_path_file {
                    if let Some(parent) = f.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::remove_file(f);
                    c.env("DEB_PATH_FILE", f);
                }
            }
            Ok((format!("{} — {name}", method.label), c))
        }
        // args: base_url, path, app_id ("" = all apps)
        // OneMoreApp 올리기: POST the Studio JSON export shape to
        // OneMoreApp so its apps/version history follow Studio.
        // Manual button press only; no token/password (own LAN server).
        // Publish state on OneMoreApp is untouched by this import.
        "onemoreapp_upload" => {
            let endpoint = core::onemoreapp_endpoint(&a(0), &a(1))?;
            let data = core::db::load_db(&db_path())
                .map_err(|e| format!("studio.db를 읽을 수 없어요: {e}"))?;
            let (json, apps, versions) = core::onemoreapp_payload(&data, &a(2))?;
            let dir = data_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let tmp = dir.join(format!("onemoreapp-upload-{}.json", std::process::id()));
            std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
            // v60: curl은 HTTP 403/500이어도 종료 코드 0이라, 응답 코드를
            // 직접 검사해 실패면 작업 실패로 기록한다(성공 오기록 방지).
            let script = format!(
                "trap 'rm -f {tmp}' EXIT; echo 'OneMoreApp으로 올리는 중: 앱 {apps}개 · 버전 히스토리 {versions}건 → {url}'; out=$(curl -sS --max-time 30 -X POST -H 'Content-Type: application/json' --data-binary @{tmp} -w '\\n%{{http_code}}' {url}) || exit 1; code=$(printf '%s' \"$out\" | tail -n 1); printf '%s\\n' \"$out\" | sed '$d'; echo \"[HTTP $code]\"; case \"$code\" in 2*) ;; *) echo 'OneMoreApp 올리기 실패: HTTP '$code; exit 1;; esac",
                tmp = shell_quote(&tmp.to_string_lossy()),
                url = shell_quote(&endpoint),
                apps = apps,
                versions = versions);
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            let label = if a(2).is_empty() {
                format!("OneMoreApp 올리기 (전체 앱 {apps}개 · 버전 {versions}건)")
            } else {
                format!("OneMoreApp 올리기 ({} · 버전 {versions}건)", a(2))
            };
            Ok((label, c))
        }
        // args: server_url  (BuffloVersions / SW Web versions list, read-only)
        "versions_fetch" => {
            let raw_base = a(0);
            let base = raw_base.trim().trim_end_matches('/');
            if !(base.starts_with("https://") || base.starts_with("http://")) {
                return Err("버전 서버 주소는 http:// 또는 https://로 시작해야 해요.".into());
            }
            let url = format!("{base}/api/programs");
            let mut c = Command::new("curl");
            c.args(["-sS", "--max-time", "15", &url]);
            Ok((format!("버전 서버 가져오기 {url}"), c))
        }
        // args: zip_dir, dest_parent_setting, format, dest_name
        // v10 whole-folder backup. Manual button only; originals are
        // never deleted and an existing backup is never overwritten
        // (a -2/-3 name is chosen). Progress lines go to the 알림창.
        "folder_backup" => {
            let (source, parent, name) = folder_backup_target(&a(0), &a(1), &a(2), &a(3))?;
            let (count, bytes) = folder_stats(&source);
            let free = free_bytes_at(&parent);
            if free < bytes {
                return Err(format!(
                    "디스크 여유 공간이 부족해요. 필요 {}MB, 여유 {}MB",
                    bytes / 1_000_000,
                    free / 1_000_000
                ));
            }
            std::fs::create_dir_all(&parent)
                .map_err(|e| format!("백업 위치를 만들 수 없어요: {e}"))?;
            let dest = parent.join(&name);
            let folder_name = source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let q = shell_quote;
            let script = match a(2).as_str() {
                "zip" => format!(
                    "set -e; echo '파일 {count}개 · {mb}MB → {dest}'; \
                     cd {parent}; zip -ry {dest} {folder} || {{ rm -f {dest}; echo '실패해서 반쯤 만든 백업 파일을 지웠어요. 원본은 그대로예요.'; exit 1; }}; \
                     echo '백업 완료: {dest}'",
                    mb = bytes / 1_000_000,
                    dest = q(&dest.to_string_lossy()),
                    parent = q(&source
                        .parent()
                        .unwrap_or(Path::new("/"))
                        .to_string_lossy()),
                    folder = q(&folder_name),
                ),
                "tar" => format!(
                    "set -e; echo '파일 {count}개 · {mb}MB → {dest}'; \
                     tar -czvf {dest} -C {parent} {folder} || {{ rm -f {dest}; echo '실패해서 반쯤 만든 백업 파일을 지웠어요. 원본은 그대로예요.'; exit 1; }}; \
                     echo '백업 완료: {dest}'",
                    mb = bytes / 1_000_000,
                    dest = q(&dest.to_string_lossy()),
                    parent = q(&source
                        .parent()
                        .unwrap_or(Path::new("/"))
                        .to_string_lossy()),
                    folder = q(&folder_name),
                ),
                _ => format!(
                    "set -e; echo '파일 {count}개 · {mb}MB → {dest}'; \
                     mkdir -p {dest}; cp -av --no-preserve=ownership {src}/. {dest}/; \
                     echo '백업 완료: {dest} (원본은 그대로예요)'",
                    mb = bytes / 1_000_000,
                    dest = q(&dest.to_string_lossy()),
                    src = q(&source.to_string_lossy()),
                ),
            };
            let mut c = Command::new("bash");
            c.args(["-c", &script]);
            Ok((format!("zip 폴더 통째 백업 → {name}"), c))
        }

        // ---- v13 stepwise pipeline: every job below runs only from an
        // explicit Studio button click. No timers, no auto chain. ----
        // args: label, beta_url, main_url, forgejo_url, source_path
        "pipeline_check" => {
            let script = format!(
                "echo '== 확인: {label}'; \
                 if [ -d {src}/.git ]; then echo \"소스 git: {src}\"; git -C {src} status --short --branch; git -C {src} remote -v; \
                 elif [ -d {src} ]; then echo \"소스 폴더는 있으나 git 저장소가 아니에요: {src} (Forgejo push를 누르면 git 준비부터 자동으로 해요)\"; \
                 else echo \"소스 폴더 없음: {src} (설정 소스 루트/앱 폴더 확인)\"; fi; \
                 for u in {beta} {main} {forge}; do if [ -n \"$u\" ]; then printf '%s -> ' \"$u\"; curl -s -o /dev/null -w '%{{http_code}}\\n' --max-time 5 \"$u\" || echo 연결실패; fi; done",
                label=a(0).replace('\'',""), src=shell_quote(&a(4)), beta=shell_quote(&a(1)), main=shell_quote(&a(2)), forge=shell_quote(&a(3)));
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok((format!("단계 확인 {}",a(0)),c))
        }
        // args: source_path, remote_url, zip_path, owner
        // v18 git 준비만: 폴더 채우기(zip)·git init·remote 등록.
        // 커밋/push는 하지 않는다. 버튼 클릭으로만 실행.
        "forgejo_prepare" => {
            if a(1).trim().is_empty() { return Err("Forgejo 계정(설정)을 먼저 넣어주세요. 저장소 주소가 비어 있어요.".into()); }
            let script = forgejo_prepare_script(&a(0), &a(1), &a(2), &a(3));
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok(("git 준비 (Forgejo)".into(),c))
        }
        // args: source_path, remote_url, version, zip_path, owner
        // v18: git 저장소가 아니어도 실패하지 않고 준비(init/remote,
        // 비어 있으면 최신 zip 풀기)부터 한 뒤 커밋·push한다.
        "forgejo_push" => {
            if a(1).trim().is_empty() { return Err("Forgejo 계정(설정)을 먼저 넣어주세요. 저장소 주소가 비어 있어요.".into()); }
            let prep = forgejo_prepare_script(&a(0), &a(1), &a(3), &a(4));
            let script=format!(
                "{prep}; cd {src};                  BAD=$(git ls-files --others --cached --exclude-standard | grep -E '(^|/)(\\.env($|\\.)|.*\\.(pem|key)$|id_rsa)' | grep -v '\\.env\\.example' || true);                  if [ -n \"$BAD\" ]; then echo '비밀 파일이 있어 push를 중단해요:'; echo \"$BAD\"; exit 1; fi;                  if [ -n \"$(git status --porcelain)\" ]; then echo '변경 파일:'; git status --short | head -50; git add -A; git commit -m {msg}; else echo '변경 없음, 커밋 없이 push만 해요'; fi;                  branch=$(git branch --show-current); [ -n \"$branch\" ] || branch=main;                  echo \"push: forgejo $branch (NFS 공유 폴더, SSH 키·비밀번호·토큰 없음)\";                  export GIT_TERMINAL_PROMPT=0;                                    LOG=$(mktemp);                  git push -u forgejo \"$branch\" 2>&1 | tee \"$LOG\"; RC=${{PIPESTATUS[0]}};                  if [ \"$RC\" != 0 ]; then                    echo 'push 실패예요. 소스·커밋은 그대로 있어요.';                    echo '원인: NFS 공유 폴더에 쓰지 못했거나 경로가 PC에서 안 보여요.'; echo '설정의 Forgejo NFS 저장소 폴더가 PC에서 마운트된 공유 경로인지 확인하세요. SSH 키·비밀번호·토큰은 필요 없어요.'; rm -f \"$LOG\"; exit 1; fi; rm -f \"$LOG\"",
                prep=prep, src=shell_quote(&a(0)),
                msg=shell_quote(&format!("{} Studio 단계 배포",a(2))));
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok((format!("Forgejo push {}",a(2)),c))
        }

        // args: zip_path, build_dir, forgejo_nfs_path, app_id, version, mode(beta|main)
        // v24 server build via NFS queue, no SSH key/password/token.
        // Studio copies zip to <nfs>/studio-build-queue/requests/<id>/,
        // server watcher builds (.deb only, v36), Studio polls and fetches the .deb.
        "server_build" => {
            let zip=a(0); let (_name,dest)=checked_extract_target(&zip,&a(1))?;
            if !Path::new(&zip).is_file() { return Err("최신 zip을 먼저 감지해주세요.".into()); }
            let watcher = SERVER_BUILD_WATCHER;
            let script = SERVER_BUILD_SCRIPT
                .replace("__ZIP__",&shell_quote(&zip))
                .replace("__DEST__",&shell_quote(&dest.to_string_lossy()))
                .replace("__NFS__",&shell_quote(&a(2)))
                .replace("__APP__",&shell_quote(&a(3)))
                .replace("__VER__",&shell_quote(&a(4)))
                .replace("__MODE__",&shell_quote(&a(5)))
                .replace("__WATCHER__",watcher);
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok((format!("서버에서 빌드 {} {} ({})",a(3),a(4),if a(5)=="main"{"메인"}else{"베타"}),c))
        }
        // args: zip_path, forgejo_nfs_path, app_id, version, mode(beta|main), label
        // v30: PC에서 웹서비스 서버 배포 실행. SSH 키/비밀번호/토큰 없이
        // NFS 큐로 zip을 보내고, 서버 감시 스크립트가 서버 안에서
        // deploy.sh beta/main을 실행한다. PC에서는 deploy.sh를 실행하지 않는다.
        "server_deploy_nfs" => {
            let mode=a(4); if mode!="beta" && mode!="main" { return Err("베타/메인만 가능해요".into()); }
            if !Path::new(&a(0)).is_file() { return Err("최신 zip을 먼저 감지해주세요.".into()); }
            let script = SERVER_DEPLOY_SCRIPT
                .replace("__ZIP__",&shell_quote(&a(0)))
                .replace("__NFS__",&shell_quote(&a(1)))
                .replace("__APP__",&shell_quote(&a(2)))
                .replace("__VER__",&shell_quote(&a(3)))
                .replace("__MODE__",&shell_quote(&mode))
                .replace("__WATCHER__",SERVER_BUILD_WATCHER);
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok((format!("서버 {} 배포 {} {} (PC에서 요청)",if mode=="beta"{"베타"}else{"메인"},a(5),a(3)),c))
        }
        // args: url, label
        "health_check" => {
            if !(a(0).starts_with("http://")||a(0).starts_with("https://")) { return Err("확인 주소가 없어요".into()); }
            let script=format!("printf '%s -> ' {url}; code=$(curl -s -o /tmp/bufflostudio-health.txt -w '%{{http_code}}' --max-time 8 {url}); echo \"$code\"; head -c 500 /tmp/bufflostudio-health.txt; echo; case \"$code\" in 2*|3*) exit 0;; *) exit 1;; esac",url=shell_quote(&a(0)));
            let mut c=Command::new("bash"); c.args(["-c",&script]);
            Ok((format!("상태 확인 {}",a(1)),c))
        }
        // args: url
        "open_url" => {
            if !(a(0).starts_with("http://")||a(0).starts_with("https://")) { return Err("열 주소가 없어요".into()); }
            let mut c=Command::new("xdg-open"); c.arg(a(0));
            Ok(("브라우저 열기".into(),c))
        }
        _ => Err(format!("모르는 작업이에요: {job}")),
    }
}

const SERVER_BUILD_WATCHER: &str = r####"#!/usr/bin/env bash
# BuffloStudio server build/deploy/service watcher (v92). Run once on the Debian server:
#   bash /srv/nfs/share/studio-build-queue/server-build-watcher.sh
# It polls the NFS queue, builds one request at a time, writes result back.
# No SSH key/password/token. Stop with Ctrl+C.
set -u
Q="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$Q/requests" "$Q/work"
echo "서버 빌드·배포 감시 시작: $Q (종료 Ctrl+C)"
# v91 heartbeat: Studio가 감시 스크립트 생존·빌드 중 여부를 이 파일로 안다.
WATCHER_HASH=""
write_heartbeat() { # $1=상태(idle|building:<id>|syncing)
  printf 'ts=%s\npid=%s\nversion=v92\nhash=%s\nstate=%s\n' "$(date +%s)" "$$" "$WATCHER_HASH" "$1" > "$Q/.watcher-heartbeat.tmp.$$" 2>/dev/null \
    && mv -f "$Q/.watcher-heartbeat.tmp.$$" "$Q/watcher-heartbeat.txt" 2>/dev/null || true
}
# v92 Forgejo 웹 동기화 (v88 도입, v91 실패 이유, v92 자동 입양·비공개 해제): Studio가 NFS 공유 폴더에 push한 bare 저장소
# (<공유>/forgejo-repos/<앱>.git)를 Forgejo 웹이 보는 루트
# (~/forgejo/data/repositories/<소유자>/<앱>.git)로 동기화한다.
# 이미 push한 저장소를 그대로 재사용하므로 다시 push할 필요가 없다.
# SSH 키·비밀번호·토큰 없음. 원본 NFS 저장소는 지우지 않는다.
forgejo_sync() {
  # v91 동시 실행 방지: 감시 스크립트와 install 즉시 실행이 겹쳐도 한 번씩만 돈다.
  local rc
  if command -v flock >/dev/null 2>&1; then
    exec 9>"$Q/.forgejo-sync.lock"
    if ! flock -w 180 9; then
      echo "[Forgejo 동기화] 다른 동기화가 3분 넘게 돌고 있어 이번은 건너뜀"
      exec 9>&-
      return 1
    fi
    forgejo_sync_inner; rc=$?
    flock -u 9; exec 9>&-
    return $rc
  fi
  forgejo_sync_inner
}
forgejo_sync_inner() {
  # v91: 결과는 임시 파일에 다 쓴 뒤 한 번에 교체하고, 끝에 요청 번호·상태·개수를
  # 남긴다. 실패해도 이유를 결과 파일에 쓰고 요청 파일을 지워서, Studio가
  # 시간 초과가 아니라 실제 이유를 바로 보여준다. 전체 0개는 성공이 아니다.
  local log="$Q/forgejo-sync-result.txt" tmp="$Q/.forgejo-sync-result.tmp.$$"
  local src_root dest_root="" owner="" db="" cfg="" work="" root_cfg="" db_cfg=""
  local req_id="" req_owner="" total=0 ok=0 fail=0 unadopted="" unknown=0 private_repos="" adopted_ok=0
  local src name dest tmpdest head_ref d checked="" owner_dirs="" owner_count=0
  src_root="$(dirname "$Q")/forgejo-repos"
  : > "$tmp"
  slog() { echo "$*" | tee -a "$tmp"; }
  sfinish() { # $1=status(ok|failed) $2=종료 코드
    {
      echo "request_id=${req_id:-auto}"
      echo "status=$1"
      echo "total=$total"
      echo "ok=$ok"
      echo "fail=$fail"
      echo "owner=${owner:-}"
      echo "src_root=$src_root"
      echo "dest_root=${dest_root:-}"
      echo "finished_at=$(date '+%F %T')"
    } >> "$tmp"
    mv -f "$tmp" "$log"
    # 내가 처리한 요청만 지운다. 동기화 중에 새 요청이 왔으면 남겨서 다음에 처리한다.
    if [ -f "$Q/forgejo-sync-request.txt" ]; then
      local cur_id
      cur_id="$(sed -n 's/^id=//p' "$Q/forgejo-sync-request.txt" | head -1)"
      if [ -z "$cur_id" ] || [ "$cur_id" = "$req_id" ]; then
        rm -f "$Q/forgejo-sync-request.txt"
      fi
    fi
    return "$2"
  }
  if [ -f "$Q/forgejo-sync-request.txt" ]; then
    req_id="$(sed -n 's/^id=//p' "$Q/forgejo-sync-request.txt" | head -1)"
    req_owner="$(sed -n 's/^owner=//p' "$Q/forgejo-sync-request.txt" | head -1)"
  fi
  slog "[Forgejo 동기화] 시작 $(date '+%F %T') 요청=${req_id:-auto} 원본=$src_root (다시 push 안 함)"
  if [ ! -d "$src_root" ]; then
    slog "[Forgejo 동기화] 실패: NFS 저장소 폴더가 없어요: $src_root"
    slog "[Forgejo 동기화] 큐 폴더: $Q"
    slog "[Forgejo 동기화] 공유 폴더($(dirname "$Q"))에 있는 것:"
    ls -1 "$(dirname "$Q")" 2>/dev/null | sed 's/^/  /' | tee -a "$tmp"
    slog "[Forgejo 동기화] 이미 push한 저장소가 다른 폴더에 있으면 Studio 설정의 Forgejo NFS 저장소 폴더를 그 경로로 바꾸세요. 다시 push할 필요는 없어요."
    sfinish failed 1; return 1
  fi
  # Forgejo 루트·DB 찾기: app.ini의 [repository] ROOT / [database] PATH, 없으면 기본 후보
  for cfg in "$HOME/forgejo/custom/conf/app.ini" "$HOME/forgejo/conf/app.ini" "$HOME/.config/forgejo/app.ini"; do
    checked="$checked $cfg"
    if [ -f "$cfg" ]; then
      root_cfg="$(awk '/^\[repository\]/{f=1;next} /^\[/{f=0} f&&/^ROOT[[:space:]]*=/{sub(/^ROOT[[:space:]]*=[[:space:]]*/,"");print;exit}' "$cfg")"
      db_cfg="$(awk '/^\[database\]/{f=1;next} /^\[/{f=0} f&&/^PATH[[:space:]]*=/{sub(/^PATH[[:space:]]*=[[:space:]]*/,"");print;exit}' "$cfg")"
      work="$(awk '/^WORK_PATH[[:space:]]*=/{sub(/^WORK_PATH[[:space:]]*=[[:space:]]*/,"");print;exit}' "$cfg")"
      case "$root_cfg" in /*) dest_root="$root_cfg";; ?*) [ -n "$work" ] && dest_root="$work/$root_cfg";; esac
      slog "[Forgejo 동기화] 설정 파일: $cfg (ROOT=${root_cfg:-없음} WORK_PATH=${work:-없음} DB PATH=${db_cfg:-없음})"
      break
    fi
  done
  if [ -z "$dest_root" ]; then
    for d in "$HOME/forgejo/data/repositories" "$HOME/forgejo/repositories" "$HOME/.local/share/forgejo/data/repositories"; do
      checked="$checked $d"
      if [ -d "$(dirname "$d")" ]; then dest_root="$d"; break; fi
    done
  fi
  if [ -z "$dest_root" ]; then
    slog "[Forgejo 동기화] 실패: Forgejo 저장소 루트를 못 찾았어요. HOME=$HOME"
    slog "[Forgejo 동기화] 확인한 곳:$checked"
    slog "[Forgejo 동기화] 서버에 Forgejo가 ~/forgejo에 설치돼 있는지, forgejo.service가 떠 있는지 확인하세요."
    sfinish failed 1; return 1
  fi
  # DB 후보: app.ini PATH(절대/상대) > 기본 후보
  if [ -n "$db_cfg" ]; then
    case "$db_cfg" in
      /*) [ -f "$db_cfg" ] && db="$db_cfg";;
      *) for d in "$work/$db_cfg" "$(dirname "$cfg")/$db_cfg" "$HOME/forgejo/data/$db_cfg" "$HOME/forgejo/$db_cfg"; do
           [ -n "$d" ] && [ -f "$d" ] && { db="$d"; break; }
         done;;
    esac
  fi
  if [ -z "$db" ]; then
    for d in "$HOME/forgejo/data/forgejo.db" "$HOME/forgejo/forgejo.db" "$(dirname "$dest_root")/forgejo.db"; do
      [ -f "$d" ] && { db="$d"; break; }
    done
  fi
  if [ -n "$db" ]; then
    slog "[Forgejo 동기화] Forgejo DB: $db"
  else
    slog "[Forgejo 동기화] 주의: Forgejo DB를 못 찾았어요. 소유자 자동 감지와 입양 여부 확인을 못 해요(동기화 자체는 계속해요)."
  fi
  # 소유자: 요청 파일 > DB 첫 관리자 > 루트에 이미 있는 폴더가 하나뿐일 때 그 폴더
  owner="$(printf %s "$req_owner" | tr '[:upper:]' '[:lower:]')"
  if [ -n "$owner" ]; then
    case "$owner" in *[!a-z0-9._-]*|.*|-*)
      slog "[Forgejo 동기화] 실패: Studio 설정의 Forgejo 계정 이름이 잘못됐어요: $req_owner (영문 소문자·숫자·._- 만 돼요)"
      sfinish failed 1; return 1;;
    esac
    slog "[Forgejo 동기화] 소유자: $owner (Studio 설정값)"
  fi
  if [ -z "$owner" ] && [ -n "$db" ]; then
    if command -v python3 >/dev/null 2>&1; then
      owner="$(DB="$db" python3 -c 'import os,sqlite3,sys
try:
 c=sqlite3.connect("file:"+os.environ["DB"]+"?mode=ro",uri=True)
 r=c.execute("select lower_name from user where is_admin=1 order by id limit 1").fetchone() or c.execute("select lower_name from user order by id limit 1").fetchone()
 print(r[0] if r else "")
except Exception as e:
 print("DB에서 소유자를 못 읽었어요: %s" % e, file=sys.stderr)' 2>>"$tmp")"
      [ -n "$owner" ] && slog "[Forgejo 동기화] 소유자: $owner (Forgejo DB 첫 관리자)"
    else
      slog "[Forgejo 동기화] 주의: 서버에 python3가 없어 DB에서 소유자를 못 읽어요."
    fi
  fi
  if [ -z "$owner" ] && [ -d "$dest_root" ]; then
    owner_dirs="$(find "$dest_root" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' 2>/dev/null)"
    owner_count="$(printf %s "$owner_dirs" | grep -c . || true)"
    if [ "$owner_count" = 1 ]; then
      owner="$owner_dirs"
      slog "[Forgejo 동기화] 소유자: $owner (Forgejo 루트에 있던 유일한 폴더)"
    elif [ "$owner_count" -gt 1 ]; then
      slog "[Forgejo 동기화] 실패: Forgejo 루트($dest_root)에 소유자 폴더가 여러 개라 어느 계정인지 정할 수 없어요:"
      printf '%s\n' "$owner_dirs" | sed 's/^/  /' | tee -a "$tmp"
      slog "[Forgejo 동기화] Studio 설정에 Forgejo 계정을 넣어주세요."
      sfinish failed 1; return 1
    fi
  fi
  owner="$(printf %s "$owner" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9._-')"
  if [ -z "$owner" ]; then
    slog "[Forgejo 동기화] 실패: Forgejo 소유자 계정을 못 찾았어요."
    slog "[Forgejo 동기화] 확인한 것: 요청 owner=${req_owner:-없음} · DB=${db:-없음} · 루트=$dest_root (폴더 ${owner_count}개)"
    slog "[Forgejo 동기화] Studio 설정에 Forgejo 계정을 넣어주세요. SSH 키·비밀번호·토큰은 필요 없어요."
    sfinish failed 1; return 1
  fi
  if ! mkdir -p "$dest_root/$owner" 2>>"$tmp"; then
    slog "[Forgejo 동기화] 실패: 대상 폴더를 만들 수 없어요: $dest_root/$owner (권한 확인)"
    sfinish failed 1; return 1
  fi
  slog "[Forgejo 동기화] 대상: $dest_root/$owner"
  for src in "$src_root"/*.git; do
    [ -d "$src" ] || continue
    name="$(basename "$src" .git | tr '[:upper:]' '[:lower:]')"
    total=$((total+1))
    case "$name" in ''|*[!a-z0-9._-]*) slog "[Forgejo 동기화] 건너뜀(잘못된 이름): $src"; fail=$((fail+1)); continue;; esac
    dest="$dest_root/$owner/$name.git"
    if ! git --git-dir="$src" rev-parse --git-dir >/dev/null 2>&1; then
      slog "[Forgejo 동기화] 실패(저장소 아님): $name ($src)"; fail=$((fail+1)); continue
    fi
    if [ ! -d "$dest" ]; then
      tmpdest="$dest.tmp.$$"; rm -rf "$tmpdest"
      if git clone --mirror -q "$src" "$tmpdest" >>"$tmp" 2>&1 && mv "$tmpdest" "$dest"; then
        slog "[Forgejo 동기화] 새로 복사: $owner/$name"; ok=$((ok+1))
      else rm -rf "$tmpdest"; slog "[Forgejo 동기화] 실패(복사): $name"; fail=$((fail+1)); continue; fi
    else
      if git --git-dir="$dest" fetch -q --prune --tags "$src" '+refs/*:refs/*' >>"$tmp" 2>&1; then ok=$((ok+1));
      else slog "[Forgejo 동기화] 실패(갱신): $name"; fail=$((fail+1)); continue; fi
    fi
    head_ref="$(git --git-dir="$src" symbolic-ref -q HEAD 2>/dev/null || true)"
    [ -n "$head_ref" ] && git --git-dir="$dest" symbolic-ref HEAD "$head_ref" 2>/dev/null || true
    # DB 등록 여부: 등록 안 된 것만 미등록(입양 필요)으로 모은다. 확인 실패는 따로 센다.
    if [ -n "$db" ] && command -v python3 >/dev/null 2>&1; then
      DB="$db" OWNER="$owner" NAME="$name" python3 -c 'import os,sqlite3,sys
try:
 c=sqlite3.connect("file:"+os.environ["DB"]+"?mode=ro",uri=True)
 r=c.execute("select r.is_private from repository r join user u on u.id=r.owner_id where u.lower_name=? and r.lower_name=?",(os.environ["OWNER"],os.environ["NAME"])).fetchone()
 if not r: sys.exit(1)
 sys.exit(3 if r[0] else 0)
except Exception: sys.exit(2)' 2>/dev/null
      case $? in
        0) ;;
        1) unadopted="$unadopted $name";;
        3) private_repos="$private_repos $name";;
        *) unknown=$((unknown+1));;
      esac
    fi
  done
  # v92 자동 입양: 복사만 하면 DB 등록이 없어 웹 목록에 안 보인다(수동 입양이
  # 막힌 지점이었다). 서버 안에서 Forgejo 공식 입양 API를 직접 호출해 등록까지
  # 끝낸다. 인증은 서버 로컬 CLI로 그때만 만드는 임시 토큰을 localhost에만 쓰고
  # 끝나면 지운다. 토큰 값은 로그·파일에 남기지 않는다. Bufflo가 입력할 것은 없다.
  # 입양된 저장소는 비공개로 생겨 다른 계정으로 로그인하면 안 보이므로,
  # 로그인해야 보이는 이 서버 안에서는 비공개를 풀어 목록에 보이게 한다.
  if [ -n "$unadopted" ] || [ -n "$private_repos" ]; then
    fj_bin=""; fj_cfg="${cfg:-$HOME/forgejo/custom/conf/app.ini}"; admin_user=""; fj_token=""; token_name="bufflostudio-adopt-$$-$(date +%s)"
    for d in "$HOME/forgejo/forgejo" "$(command -v forgejo 2>/dev/null)" /usr/local/bin/forgejo; do
      [ -n "$d" ] && [ -x "$d" ] && { fj_bin="$d"; break; }
    done
    if [ -n "$db" ] && command -v python3 >/dev/null 2>&1; then
      admin_user="$(DB="$db" python3 -c 'import os,sqlite3
try:
 c=sqlite3.connect("file:"+os.environ["DB"]+"?mode=ro",uri=True)
 r=c.execute("select lower_name from user where is_admin=1 order by id limit 1").fetchone()
 print(r[0] if r else "")
except Exception: print("")' 2>/dev/null)"
    fi
    if [ -z "$fj_bin" ] || [ -z "$admin_user" ] || ! command -v curl >/dev/null 2>&1; then
      slog "[Forgejo 동기화] 자동 입양을 못 해요: forgejo 실행 파일=${fj_bin:-없음} 관리자=${admin_user:-없음} curl=$(command -v curl || echo 없음)"
    else
      fj_token="$("$fj_bin" --config "$fj_cfg" admin user generate-access-token --username "$admin_user" --token-name "$token_name" --scopes write:admin,write:repository --raw 2>>"$tmp" | tr -d '[:space:]')"
      case "$fj_token" in ''|*[!A-Za-z0-9._-]*) fj_token="";; esac
      if [ -z "$fj_token" ]; then
        slog "[Forgejo 동기화] 자동 입양용 임시 인증을 만들지 못했어요. 위 CLI 오류를 확인하세요."
      else
        still=""
        for name in $unadopted; do
          code="$(curl -s -o "$tmp.adopt" -w '%{http_code}' --max-time 30 -X POST -H "Authorization: token $fj_token" "http://127.0.0.1:18340/api/v1/admin/unadopted/$owner/$name" 2>/dev/null)"
          case "$code" in
            200|201|204) slog "[Forgejo 동기화] 웹 등록 완료: $owner/$name"; adopted_ok=$((adopted_ok+1)); private_repos="$private_repos $name";;
            *) slog "[Forgejo 동기화] 웹 등록 실패: $owner/$name (HTTP ${code:-응답없음}) $(head -c 200 "$tmp.adopt" 2>/dev/null)"; still="$still $name"; fail=$((fail+1));;
          esac
        done
        unadopted="$still"
        for name in $private_repos; do
          code="$(curl -s -o "$tmp.adopt" -w '%{http_code}' --max-time 30 -X PATCH -H "Authorization: token $fj_token" -H 'Content-Type: application/json' -d '{"private":false}' "http://127.0.0.1:18340/api/v1/repos/$owner/$name" 2>/dev/null)"
          case "$code" in
            200) slog "[Forgejo 동기화] 목록에 보이게 비공개 해제: $owner/$name";;
            *) slog "[Forgejo 동기화] 주의: 비공개 해제 실패 $owner/$name (HTTP ${code:-응답없음}) 소유자 계정으로 로그인하면 보여요.";;
          esac
        done
        rm -f "$tmp.adopt"
        # 임시 토큰 삭제 (값은 어디에도 남기지 않음)
        if [ -n "$db" ] && command -v python3 >/dev/null 2>&1; then
          DB="$db" TNAME="$token_name" AUSER="$admin_user" python3 -c 'import os,sqlite3
try:
 c=sqlite3.connect(os.environ["DB"],timeout=10)
 c.execute("delete from access_token where name=? and uid=(select id from user where lower_name=?)",(os.environ["TNAME"],os.environ["AUSER"]))
 c.commit()
except Exception: pass' 2>/dev/null || true
        fi
        fj_token=""
      fi
    fi
  fi
  slog "[Forgejo 동기화] 완료: 전체 $total · 동기화 $ok · 웹 등록 $adopted_ok · 실패 $fail"
  if [ "$total" = 0 ]; then
    slog "[Forgejo 동기화] 실패: 원본 폴더에 bare 저장소(*.git)가 하나도 없어요: $src_root"
    slog "[Forgejo 동기화] 그 폴더에 있는 것:"
    ls -1 "$src_root" 2>/dev/null | head -30 | sed 's/^/  /' | tee -a "$tmp"
    slog "[Forgejo 동기화] 이미 push한 저장소가 다른 공유 폴더에 있으면 Studio 설정의 Forgejo NFS 저장소 폴더를 그 경로로 바꾸세요. 다시 push할 필요는 없어요."
    sfinish failed 1; return 1
  fi
  if [ -n "$unadopted" ]; then
    slog "[Forgejo 동기화] 실패: 웹 목록에 아직 등록 안 된 저장소:$unadopted"
    slog "[Forgejo 동기화] 수동 입양은 필요 없어요. 위 자동 입양 실패 이유를 확인하세요."
    sfinish failed 1; return 1
  elif [ "$unknown" -gt 0 ]; then
    slog "[Forgejo 동기화] 주의: DB 등록 여부를 확인 못 한 저장소가 ${unknown}개예요."
  elif [ -n "$db" ]; then
    slog "[Forgejo 동기화] 전부 웹에 등록돼 있어요: http://127.0.0.1:18340/$owner"
  fi
  if [ "$fail" -gt 0 ]; then
    slog "[Forgejo 동기화] 일부 실패했어요. 위 실패 줄을 확인하세요. 원본 NFS 저장소는 지우지 않았어요."
    sfinish failed 1; return 1
  fi
  sfinish ok 0; return 0
}
WATCHER_HASH="$(md5sum "$0" 2>/dev/null | cut -d' ' -f1)"
if [ "${FORGEJO_SYNC_ONCE:-}" = 1 ]; then write_heartbeat syncing; forgejo_sync; rc=$?; write_heartbeat idle; exit $rc; fi
write_heartbeat syncing
forgejo_sync || true
write_heartbeat idle
LOOP_N=0
while true; do
  LOOP_N=$((LOOP_N+1))
  # 새 감시 스크립트가 공유 폴더에 놓이면 스스로 재시작해 반영한다.
  # 빌드 중에는 빌드가 끝난 뒤 이 지점에서 재시작된다(빌드를 끊지 않음).
  NEW_HASH="$(md5sum "$0" 2>/dev/null | cut -d' ' -f1)"
  if [ -n "$NEW_HASH" ] && [ "$NEW_HASH" != "$WATCHER_HASH" ]; then
    echo "새 감시 스크립트 감지, 재시작해요"; exec bash "$0"
  fi
  write_heartbeat idle
  # 1분마다 Forgejo 동기화 (push 뒤 웹 반영), 요청 파일이 있으면 바로
  if [ -f "$Q/forgejo-sync-request.txt" ] || [ $((LOOP_N % 12)) = 0 ]; then
    write_heartbeat syncing; forgejo_sync || true; write_heartbeat idle
  fi
  for req in "$Q"/requests/*/request.txt; do
    [ -f "$req" ] || continue
    dir="$(dirname "$req")"; id="$(basename "$dir")"
    [ -f "$dir/status.txt" ] && continue
    write_heartbeat "building:$id"
    echo building > "$dir/status.txt.tmp" && mv "$dir/status.txt.tmp" "$dir/status.txt"
    zip="$(ls "$dir"/*.zip 2>/dev/null | head -1)"
    log="$dir/build.log"; : > "$log"
    rtype="$(sed -n 's/^type=//p' "$req" | head -1)"
    rapp="$(sed -n 's/^app=//p' "$req" | head -1)"
    rmode="$(sed -n 's/^mode=//p' "$req" | head -1)"
    if [ "$rtype" = service ]; then
      # v37 서비스 시작/재시작: 허용 목록 unit만, 임의 명령 금지.
      runit="$(sed -n 's/^unit=//p' "$req" | head -1)"
      raction="$(sed -n 's/^action=//p' "$req" | head -1)"
      log="$dir/build.log"; : > "$log"; sok=0
      case "$runit" in
        treemap.service|musenews.service|buffsw-beta.service|buffsw-main.service|apt.service|onemoreapp.service|ifonly.service|forgejo.service) ;;
        *) echo "[서비스] 거부: 허용 목록에 없는 unit이에요: $runit" | tee -a "$log"; runit="" ;;
      esac
      case "$raction" in start|restart) ;; *) echo "[서비스] 거부: 시작/재시작만 가능해요: $raction" | tee -a "$log"; raction="" ;; esac
      if [ -n "$runit" ] && [ -n "$raction" ]; then
        echo "[서비스] $runit $raction 시작 $(date '+%F %T')" | tee -a "$log"
        if ! systemctl --user cat "$runit" >/dev/null 2>&1; then
          echo "[서비스] $runit unit 파일이 서버에 없어요. 그 서비스를 먼저 배포하세요." | tee -a "$log"
        elif systemctl --user "$raction" "$runit" >>"$log" 2>&1; then
          sleep 2
          echo "[서비스] 상태: $(systemctl --user is-active "$runit" 2>/dev/null || echo unknown)" | tee -a "$log"
          if systemctl --user is-active --quiet "$runit"; then sok=1;
          else echo "[서비스] 시작 명령은 됐는데 아직 active가 아니에요. 이유: journalctl --user -u $runit -n 50" | tee -a "$log"; fi
        else
          echo "[서비스] 실패했어요. 이유: journalctl --user -u $runit -n 50" | tee -a "$log"
        fi
      fi
      if [ "$sok" = 1 ]; then echo done > "$dir/status.txt.tmp"; else echo failed > "$dir/status.txt.tmp"; fi
      mv "$dir/status.txt.tmp" "$dir/status.txt"
      echo "[서비스] $id $(cat "$dir/status.txt") $(date '+%F %T')" | tee -a "$log"
      continue
    fi
    work="$Q/work/$id"; rm -rf "$work"; mkdir -p "$work"
    ok=0
    if [ "$rtype" = deploy ]; then
      echo "[서버배포] $id 시작 $(date '+%F %T') app=$rapp mode=$rmode" | tee -a "$log"
      if [ -n "$zip" ] && unzip -o -q "$zip" -d "$work" >>"$log" 2>&1; then
        inner="$(find "$work" -maxdepth 2 -name deploy.sh | head -1)"
        if [ -z "$inner" ]; then echo "deploy.sh가 없어요. 배포할 수 없어요." >>"$log";
        else
          srcdir="$(dirname "$inner")"
          svc="$(printf %s "$rapp" | sed 's/-server$//')"
          case "$svc" in ''|*[!a-z0-9_-]*) svc="";; esac
          dest=""
          if [ -n "$svc" ]; then dest="$HOME/srv/$svc"; fi
          if [ -n "$dest" ]; then
            echo "[서버배포] 소스를 $dest 로 복사해요 (DB·config·비밀 파일은 안 건드려요)" | tee -a "$log"
            mkdir -p "$dest"
            (cd "$srcdir" && tar --warning=no-timestamp -cf - --exclude=./target --exclude=./backup --exclude=./data --exclude='*.db' --exclude='*.db-wal' --exclude='*.db-shm' --exclude='*.sqlite' --exclude='*.sqlite-wal' --exclude='*.sqlite-shm' --exclude='config.json' --exclude='config.secrets.json' --exclude='secrets.env' --exclude='.env' --exclude='telegram.json' --exclude='news-api.json' --exclude='push-alert.json' --exclude='sentiment.db' --exclude='sentiment-beta.db' .) | (cd "$dest" && tar --warning=no-timestamp -xf -) >>"$log" 2>&1
            rundir="$dest"
          else rundir="$srcdir"; fi
          cd "$rundir"
          chmod +x deploy.sh 2>/dev/null || true
          export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
          yesarg=""; if grep -q -- '--yes' deploy.sh; then yesarg="--yes"; fi
          echo "[서버배포] 실행: (cd $rundir && ./deploy.sh $rmode $yesarg)" | tee -a "$log"
          if printf 'y\ny\n' | bash ./deploy.sh "$rmode" $yesarg >>"$log" 2>&1; then ok=1; fi
        fi
      else echo "zip 풀기 실패" >>"$log"; fi
      if [ "$ok" = 1 ]; then echo done > "$dir/status.txt.tmp"; else echo failed > "$dir/status.txt.tmp"; fi
      mv "$dir/status.txt.tmp" "$dir/status.txt"
      echo "[서버배포] $id $(cat "$dir/status.txt") $(date '+%F %T')" | tee -a "$log"
      continue
    fi
    echo "[서버빌드] $id 시작 $(date '+%F %T') Ubuntu 빠른 빌드(.deb만, AppImage 포장 없음)" | tee -a "$log"
    if [ -n "$zip" ] && unzip -o -q "$zip" -d "$work" >>"$log" 2>&1; then
      export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
      export DEB_PATH_FILE="$dir/deb-path.txt"; rm -f "$DEB_PATH_FILE"
      if (cd "$work" && echo 'Ubuntu 빠른 빌드: .deb만 만들어요. AppImage 포장은 최종 배포 때만 해요.'
      inner=$(find . -maxdepth 2 -name build-appimage.sh | head -1)
      if [ -n "$inner" ]; then cd "$(dirname "$inner")"; fi
      deb=''
      if [ -f src-tauri/tauri.conf.json ]; then
      prod=$(sed -n 's/.*"productName"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' src-tauri/tauri.conf.json | head -1)
      prodn=$(printf %s "$prod" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')
      cargo tauri build --bundles deb
      candfile=$(mktemp)
      for d in "${CARGO_TARGET_DIR:-}" src-tauri/target target /mnt/data/user/.cache/cargo-target "$HOME/.cache/cargo-target" /mnt/data/*/.cache/cargo-target; do
      case "$d" in */.Trash*/*|*/lost+found/*) continue;; esac
      if [ -n "$d" ] && [ -d "$d/release/bundle/deb" ]; then find "$d/release/bundle/deb" -maxdepth 1 -name '*.deb' -type f -printf '%T@ %p\n' >> "$candfile"; fi
      done
      sort -nr "$candfile" > "$candfile.sorted"
      while read -r ts f; do bn=$(basename "$f" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9.'); case "$bn" in "$prodn"*) deb="$f"; break;; esac; done < "$candfile.sorted"
      rm -f "$candfile" "$candfile.sorted"
      if [ -z "$deb" ]; then echo '빌드는 끝났는데 .deb 파일을 못 찾았어요 (bundle/deb 확인).'; exit 1; fi
      case "$deb" in /*) ;; *) deb="$(pwd)/$deb";; esac; echo "Ubuntu .deb 완성: $deb"
      if [ -n "${DEB_PATH_FILE:-}" ]; then printf %s "$deb" > "$DEB_PATH_FILE"; fi
      elif [ -f package.json ] && grep -q electron-builder package.json; then
      echo 'Electron 앱이에요. electron-builder로 .deb만 만들어요.'
      if [ -f build-deb.sh ]; then chmod +x build-deb.sh; ./build-deb.sh; else if [ -f package-lock.json ]; then npm ci; else npm install; fi; npx electron-builder --linux deb; deb=$(ls -t dist/*.deb 2>/dev/null | head -1); case "$deb" in /*) ;; *) deb="$(pwd)/$deb";; esac; echo "Ubuntu .deb 완성: $deb"; if [ -n "${DEB_PATH_FILE:-}" ]; then printf %s "$deb" > "$DEB_PATH_FILE"; fi; fi
      elif [ -f Cargo.toml ]; then cargo build --release
      elif [ -f src-tauri/Cargo.toml ]; then cd src-tauri; cargo build --release; cd ..
      else echo '빌드 방법을 못 찾았어요 (src-tauri/tauri.conf.json/package.json/Cargo.toml 없음)'; exit 1; fi) >>"$log" 2>&1; then
        if [ -s "$DEB_PATH_FILE" ]; then
          debpath="$(cat "$DEB_PATH_FILE")"
          cp -f "$debpath" "$dir/result.deb"
          basename "$debpath" > "$dir/result-name.txt"
          echo "[서버빌드] 완료: $(basename "$debpath")" | tee -a "$log"; ok=1
        else echo "[서버빌드] 빌드는 됐으나 .deb를 못 찾았어요 (Tauri 앱이 아니면 서버 빌드 결과를 가져올 수 없어요)" | tee -a "$log"; fi
      fi
    else echo "zip 풀기 실패" >>"$log"; fi
    if [ "$ok" = 1 ]; then echo done > "$dir/status.txt.tmp"; else echo failed > "$dir/status.txt.tmp"; fi
    mv "$dir/status.txt.tmp" "$dir/status.txt"
    echo "[서버빌드] $id $(cat "$dir/status.txt") $(date '+%F %T')" | tee -a "$log"
  done
  sleep 5
done
"####;
const SERVER_BUILD_SCRIPT: &str = r####"set -u
ZIP=__ZIP__; DEST=__DEST__; NFSROOT=__NFS__; APP=__APP__; VER=__VER__; MODE=__MODE__
# NFS mount auto-detect (same as forgejo push): setting may be server path.
# v91 NFS 큐 확정: 설정 경로가 PC의 실제 NFS 마운트 아래일 때만 그 경로를 쓴다.
# 서버 경로(/srv/nfs/share)를 PC 로컬에 mkdir해 가짜 큐를 만들지 않는다.
# (가짜 큐에 요청을 넣으면 서버 감시 스크립트가 영원히 못 봐서 시간 초과로 실패했다.)
Q=""; NFS_SRC=""; NFS_MNT=""; NFS_FST=""
case "$NFSROOT" in */forgejo-repos) BASE="$(dirname "$NFSROOT")";; *) BASE="$NFSROOT";; esac
MOUNTS_FILE="${STUDIO_MOUNTS_FILE:-/proc/mounts}"
BEST_LEN=-1; FALLBACK_Q=""; FALLBACK_INFO=""; SEEN_NFS=""
while read -r src mnt fst rest; do
  case "$fst" in nfs|nfs4) ;; *) continue;; esac
  mnt="$(printf %s "$mnt" | sed 's/\\040/ /g; s/\\011/\t/g; s/\\134/\\/g')"
  SEEN_NFS="$SEEN_NFS
  $src -> $mnt ($fst)"
  case "$BASE" in "$mnt"|"$mnt"/*)
    if [ "${#mnt}" -gt "$BEST_LEN" ]; then BEST_LEN="${#mnt}"; Q="$BASE/studio-build-queue"; NFS_SRC="$src"; NFS_MNT="$mnt"; NFS_FST="$fst"; fi
    continue;;
  esac
  if [ -d "$mnt/forgejo-repos" ] || [ -d "$mnt/studio-build-queue" ]; then
    case "$src" in 127.0.0.1:*) FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)";;
      *) [ -z "$FALLBACK_Q" ] && { FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)"; };; esac
  elif [ -z "$FALLBACK_Q" ]; then
    case "$src" in 127.0.0.1:*) FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)";; esac
  fi
done < "$MOUNTS_FILE"
if [ -z "$Q" ] && [ -n "$FALLBACK_Q" ]; then
  Q="$FALLBACK_Q"
  echo "주의: 설정 경로($BASE)가 PC NFS 마운트 아래가 아니에요. 서버 경로를 PC 로컬에 만들지 않고 실제 NFS 마운트를 써요: $FALLBACK_INFO"
  echo "설정의 Forgejo NFS 저장소 폴더를 $(dirname "$Q")/forgejo-repos 로 바꾸면 이 주의가 사라져요."
fi
if [ -z "$Q" ]; then
  echo "PC에서 쓸 수 있는 NFS 공유를 못 찾았어요. 설정 경로: $NFSROOT"
  if [ -n "$SEEN_NFS" ]; then
    echo "보이는 NFS 마운트:$SEEN_NFS"
    echo "위 마운트 중 서버(127.0.0.1) 공유가 없거나 forgejo-repos/studio-build-queue 폴더가 없어요."
    echo "설정의 Forgejo NFS 저장소 폴더를 PC에서 보이는 공유 경로(예: /mnt/share2/forgejo-repos)로 바꾸세요."
  else
    echo "/proc/mounts에 nfs/nfs4 마운트가 없어요. NFS를 먼저 마운트한 뒤 다시 눌러주세요."
  fi
  echo "SSH 키·비밀번호·토큰은 필요 없어요."
  exit 1
fi
if ! mkdir -p "$Q/requests" 2>/dev/null || [ ! -w "$Q/requests" ]; then
  echo "NFS 큐 폴더에 쓸 수 없어요: $Q/requests (마운트: ${NFS_SRC:-$FALLBACK_INFO})"
  echo "NFS 마운트 쓰기 권한을 확인하세요. SSH 키는 안 써요."
  exit 1
fi
echo "NFS 큐 확인: $Q (마운트 ${NFS_SRC:-$FALLBACK_INFO})"
echo "서버 빌드 큐(NFS): $Q"
mkdir -p "$Q/requests"
cat > "$Q/.server-build-watcher.sh.tmp" <<'WATCHER_EOF'
__WATCHER__
WATCHER_EOF
chmod +x "$Q/.server-build-watcher.sh.tmp" 2>/dev/null || true
mv -f "$Q/.server-build-watcher.sh.tmp" "$Q/server-build-watcher.sh"
ID="$(date +%Y%m%d-%H%M%S)-$APP-$VER-$MODE"
REQ="$Q/requests/$ID"; mkdir -p "$REQ"
cp -f "$ZIP" "$REQ/"
printf 'app=%s\nversion=%s\nmode=%s\nzip=%s\n' "$APP" "$VER" "$MODE" "$(basename "$ZIP")" > "$REQ/request.txt"
echo "서버 빌드 요청 보냈어요: $ID"
echo "서버에서 감시 스크립트가 돌고 있어야 빌드돼요. 안 돌고 있으면 서버 터미널에서 한 번만 실행하세요:"
echo "  bash /srv/nfs/share/studio-build-queue/server-build-watcher.sh"
echo "기다리는 중… (취소하면 기다리기만 멈추고 서버 빌드는 계속돼요)"
LAST=0; WAITED=0
while true; do
  if [ -f "$REQ/build.log" ]; then
    LINES="$(wc -l < "$REQ/build.log")"
    if [ "$LINES" -gt "$LAST" ]; then tail -n +"$((LAST+1))" "$REQ/build.log"; LAST="$LINES"; fi
  fi
  ST=""; [ -f "$REQ/status.txt" ] && ST="$(cat "$REQ/status.txt")"
  if [ "$ST" = done ]; then
    mkdir -p "$DEST/server-result"
    if [ -f "$REQ/result.deb" ]; then
      cp -f "$REQ/result.deb" "$DEST/server-result/"
      rname=""; [ -f "$REQ/result-name.txt" ] && rname="$(cat "$REQ/result-name.txt")"
      case "$rname" in *.deb) cp -f "$REQ/result.deb" "$DEST/$rname";; *) cp -f "$REQ/result.deb" "$DEST/$APP-$VER.deb";; esac
      echo "서버 빌드 완료. Ubuntu .deb 가져왔어요: $DEST/${rname:-$APP-$VER.deb}"
    elif [ -f "$REQ/result.AppImage" ]; then
      cp -f "$REQ/result.AppImage" "$DEST/server-result/" && chmod +x "$DEST/server-result/result.AppImage" || true
      cp -f "$REQ/result.AppImage" "$DEST/$APP-$VER.AppImage" 2>/dev/null || true
      echo "서버 빌드 완료. 결과 가져왔어요: $DEST/$APP-$VER.AppImage"
      echo "옛 감시 스크립트가 AppImage로 빌드했어요. 서버에서 Ctrl+C 후 다시 켜면 .deb 빠른 빌드가 돼요: bash /srv/nfs/share/studio-build-queue/server-build-watcher.sh"
    else echo "서버 빌드 완료로 왔는데 결과 파일이 없어요: $REQ"; exit 1; fi
    exit 0
  fi
  if [ "$ST" = failed ]; then echo "서버 빌드 실패예요. 위 로그를 확인하세요. 요청 폴더: $REQ"; exit 1; fi
  sleep 5; WAITED=$((WAITED+5))
  if [ $((WAITED % 60)) -eq 0 ]; then echo "…서버 빌드 대기 ${WAITED}초 (상태: ${ST:-요청됨})"; fi
  if [ "$WAITED" -ge 3600 ]; then echo "1시간 기다렸어요. 서버 감시 스크립트가 도는지 확인하세요. 요청은 그대로 있어요: $REQ"; exit 1; fi
done
"####;
const SERVER_DEPLOY_SCRIPT: &str = r####"set -u
ZIP=__ZIP__; NFSROOT=__NFS__; APP=__APP__; VER=__VER__; MODE=__MODE__
# v91 NFS 큐 확정: 설정 경로가 PC의 실제 NFS 마운트 아래일 때만 그 경로를 쓴다.
# 서버 경로(/srv/nfs/share)를 PC 로컬에 mkdir해 가짜 큐를 만들지 않는다.
# (가짜 큐에 요청을 넣으면 서버 감시 스크립트가 영원히 못 봐서 시간 초과로 실패했다.)
Q=""; NFS_SRC=""; NFS_MNT=""; NFS_FST=""
case "$NFSROOT" in */forgejo-repos) BASE="$(dirname "$NFSROOT")";; *) BASE="$NFSROOT";; esac
MOUNTS_FILE="${STUDIO_MOUNTS_FILE:-/proc/mounts}"
BEST_LEN=-1; FALLBACK_Q=""; FALLBACK_INFO=""; SEEN_NFS=""
while read -r src mnt fst rest; do
  case "$fst" in nfs|nfs4) ;; *) continue;; esac
  mnt="$(printf %s "$mnt" | sed 's/\\040/ /g; s/\\011/\t/g; s/\\134/\\/g')"
  SEEN_NFS="$SEEN_NFS
  $src -> $mnt ($fst)"
  case "$BASE" in "$mnt"|"$mnt"/*)
    if [ "${#mnt}" -gt "$BEST_LEN" ]; then BEST_LEN="${#mnt}"; Q="$BASE/studio-build-queue"; NFS_SRC="$src"; NFS_MNT="$mnt"; NFS_FST="$fst"; fi
    continue;;
  esac
  if [ -d "$mnt/forgejo-repos" ] || [ -d "$mnt/studio-build-queue" ]; then
    case "$src" in 127.0.0.1:*) FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)";;
      *) [ -z "$FALLBACK_Q" ] && { FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)"; };; esac
  elif [ -z "$FALLBACK_Q" ]; then
    case "$src" in 127.0.0.1:*) FALLBACK_Q="$mnt/studio-build-queue"; FALLBACK_INFO="$src -> $mnt ($fst)";; esac
  fi
done < "$MOUNTS_FILE"
if [ -z "$Q" ] && [ -n "$FALLBACK_Q" ]; then
  Q="$FALLBACK_Q"
  echo "주의: 설정 경로($BASE)가 PC NFS 마운트 아래가 아니에요. 서버 경로를 PC 로컬에 만들지 않고 실제 NFS 마운트를 써요: $FALLBACK_INFO"
  echo "설정의 Forgejo NFS 저장소 폴더를 $(dirname "$Q")/forgejo-repos 로 바꾸면 이 주의가 사라져요."
fi
if [ -z "$Q" ]; then
  echo "PC에서 쓸 수 있는 NFS 공유를 못 찾았어요. 설정 경로: $NFSROOT"
  if [ -n "$SEEN_NFS" ]; then
    echo "보이는 NFS 마운트:$SEEN_NFS"
    echo "위 마운트 중 서버(127.0.0.1) 공유가 없거나 forgejo-repos/studio-build-queue 폴더가 없어요."
    echo "설정의 Forgejo NFS 저장소 폴더를 PC에서 보이는 공유 경로(예: /mnt/share2/forgejo-repos)로 바꾸세요."
  else
    echo "/proc/mounts에 nfs/nfs4 마운트가 없어요. NFS를 먼저 마운트한 뒤 다시 눌러주세요."
  fi
  echo "SSH 키·비밀번호·토큰은 필요 없어요."
  exit 1
fi
if ! mkdir -p "$Q/requests" 2>/dev/null || [ ! -w "$Q/requests" ]; then
  echo "NFS 큐 폴더에 쓸 수 없어요: $Q/requests (마운트: ${NFS_SRC:-$FALLBACK_INFO})"
  echo "NFS 마운트 쓰기 권한을 확인하세요. SSH 키는 안 써요."
  exit 1
fi
echo "NFS 큐 확인: $Q (마운트 ${NFS_SRC:-$FALLBACK_INFO})"
echo "서버 배포 큐(NFS): $Q"
mkdir -p "$Q/requests"
cat > "$Q/.server-build-watcher.sh.tmp" <<'WATCHER_EOF'
__WATCHER__
WATCHER_EOF
chmod +x "$Q/.server-build-watcher.sh.tmp" 2>/dev/null || true
mv -f "$Q/.server-build-watcher.sh.tmp" "$Q/server-build-watcher.sh"
ID="$(date +%Y%m%d-%H%M%S)-$APP-$VER-deploy-$MODE"
REQ="$Q/requests/$ID"; mkdir -p "$REQ"
cp -f "$ZIP" "$REQ/"
printf 'type=deploy\napp=%s\nversion=%s\nmode=%s\nzip=%s\n' "$APP" "$VER" "$MODE" "$(basename "$ZIP")" > "$REQ/request.txt"
echo "서버 배포 요청 보냈어요: $ID (PC에서는 deploy.sh를 실행하지 않아요)"
echo "서버 감시 스크립트가 돌고 있어야 배포돼요. 안 돌고 있으면 서버 터미널에서 한 번만 실행하세요:"
echo "  bash /srv/nfs/share/studio-build-queue/server-build-watcher.sh"
echo "이미 옛 감시 스크립트가 돌고 있으면 Ctrl+C로 멈추고 같은 명령으로 다시 켜 주세요(v30 배포 처리 포함)."
echo "기다리는 중… (취소하면 기다리기만 멈추고 서버 배포는 계속돼요)"
LAST=0; WAITED=0
while true; do
  if [ -f "$REQ/build.log" ]; then
    LINES="$(wc -l < "$REQ/build.log")"
    if [ "$LINES" -gt "$LAST" ]; then tail -n +"$((LAST+1))" "$REQ/build.log"; LAST="$LINES"; fi
  fi
  ST=""; [ -f "$REQ/status.txt" ] && ST="$(cat "$REQ/status.txt")"
  if [ "$ST" = done ]; then echo "서버 배포 완료: $APP $VER $MODE"; exit 0; fi
  if [ "$ST" = failed ]; then echo "서버 배포 실패예요. 위 로그를 확인하세요. 요청 폴더: $REQ"; exit 1; fi
  sleep 5; WAITED=$((WAITED+5))
  if [ $((WAITED % 60)) -eq 0 ]; then echo "…서버 배포 대기 ${WAITED}초 (상태: ${ST:-요청됨})"; fi
  if [ "$WAITED" -ge 3600 ]; then echo "1시간 기다렸어요. 서버 감시 스크립트가 도는지 확인하세요. 요청은 그대로 있어요: $REQ"; exit 1; fi
done
"####;

// 외부용 OMA Build Studio: 서버 서비스 메뉴가 없으므로 서버 설치/서비스/
// Forgejo 웹 동기화 스크립트와 그 외부 파일 의존을 두지 않는다.
// (v5는 server/install-server-services.sh가 zip에 없어 컴파일이 실패했다.)
// v91 웹어드민 분리 확정: 옛 통합 어드민 백엔드(SSH 접속·db_query·http_get)를
// 제거했다. 게시/미게시 관리는 각 사이트 웹 어드민(buffsw 18399/admin,
// OneMoreApp 18330/admin)에서 하고, Studio는 상단 버튼으로 외부 브라우저만 연다.
// Studio 안에 어드민 화면·자산을 다시 넣지 않는다.
fn has(cmd: &str) -> bool {
    Command::new("which").arg(cmd).output().map(|o| o.status.success()).unwrap_or(false)
}

// v59: buffsw 대기함은 PC 로컬 폴더(~/.local/share/buffloswadmin/inbox/)에
// JSON 파일로 쌓인다. 옛 BuffloSWAdmin이 읽어 서버로 올리던 일을 Studio가
// 직접 한다. 파일만 읽고 지우지 않는다(승인·게시 후에도 원본 보존).
#[tauri::command]
fn read_sw_inbox() -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let dir = std::env::var("BUFFLOSWADMIN_INBOX")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&home).join(".local/share/buffloswadmin/inbox"));
    let mut items: Vec<serde_json::Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
            .collect();
        files.sort();
        for f in files {
            if let Ok(text) = std::fs::read_to_string(&f) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    match v {
                        serde_json::Value::Array(a) => items.extend(a),
                        other => items.push(other),
                    }
                }
            }
        }
    }
    serde_json::to_string(&items).map_err(|e| e.to_string())
}

// 캡처 업로드·상태 확인용 HTTP 호출. POST에는 기존 x-apt-admin 머리글을 붙인다.
#[tauri::command]
fn http_req(method: String, url: String, body: Option<String>) -> Result<String, String> {
    if !has("curl") {
        return Err("이 PC에 curl이 없습니다.".into());
    }
    // 게시·삭제처럼 오래 걸리는 POST는 넉넉히 기다린다.
    let timeout = if method == "POST" { "180" } else { "30" };
    let mut args: Vec<String> = vec!["-sS".into(), "-m".into(), timeout.into(), "-w".into(), "\n__HTTP_STATUS__%{http_code}".into(), "-X".into(), method.clone()];
    if method == "POST" {
        args.push("-H".into());
        args.push("x-apt-admin: 1".into());
        if body.as_deref().map(|b| b.trim_start().starts_with('{')).unwrap_or(false) {
            args.push("-H".into());
            args.push("Content-Type: application/json".into());
        }
    }
    // v77: 본문(캡처 이미지 base64 등)을 curl 인수로 넘기면 인수 길이
    // 제한(os error 7, 인수 명단이 너무 김)에 걸린다. 본문은 표준입력
    // (--data-binary @-)으로 보낸다. 큰 게시 자료도 같은 길을 쓴다.
    let has_body = body.is_some();
    if has_body {
        args.push("--data-binary".into());
        args.push("@-".into());
    }
    args.push(url.clone());
    let mut child = Command::new("curl")
        .args(&args)
        .stdin(if has_body { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl 실행 실패: {e}"))?;
    if let Some(b) = body {
        if let Some(mut stdin) = child.stdin.take() {
            // 응답이 커도 막히지 않게 쓰는 쪽은 별도 스레드로 보낸다.
            std::thread::spawn(move || {
                let _ = stdin.write_all(b.as_bytes());
            });
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("curl 실행 실패: {e}"))?;
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let (text, status) = match raw.rsplit_once("\n__HTTP_STATUS__") {
        Some((body, code)) => (body.to_string(), code.trim().parse::<u32>().unwrap_or(0)),
        None => (raw.clone(), 0),
    };
    if out.status.success() && (200..300).contains(&status) && !text.contains("\"error\"") {
        Ok(text)
    } else if status != 0 {
        let detail = text.trim();
        Err(if detail.is_empty() {
            format!("{url} 응답 {status}")
        } else {
            format!("{url} 응답 {status} · {detail}")
        })
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("{url} 연결 실패") } else { format!("{url} {err}") })
    }
}


// v77: 캡처 한 번 올리면 GitHub README에도 반영한다.
// gh 로그인만 쓰고 토큰을 저장하지 않는다. 이미지 base64와 README 본문은
// 명령 인수가 아니라 표준입력(--input -)으로 보낸다(인수 길이 제한 방지).
fn b64_decode(s: &str) -> Vec<u8> {
    let mut table = [255u8; 256];
    for (i, c) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        .iter()
        .enumerate()
    {
        table[*c as usize] = i as u8;
    }
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut nbits = 0;
    for &c in s.as_bytes() {
        if c == b'=' || c == b'\n' || c == b'\r' {
            continue;
        }
        let v = table[c as usize];
        if v == 255 {
            continue;
        }
        acc = (acc << 6) | v as u32;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    out
}
fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}
fn gh_api(args: &[&str], stdin_body: Option<&str>) -> Result<String, String> {
    let mut child = Command::new("gh")
        .args(args)
        .stdin(if stdin_body.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gh 실행 실패: {e}"))?;
    if let Some(body) = stdin_body {
        if let Some(mut stdin) = child.stdin.take() {
            let body = body.to_string();
            std::thread::spawn(move || {
                let _ = stdin.write_all(body.as_bytes());
            });
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("gh 실행 실패: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "gh 명령 실패".into() } else { err })
    }
}
#[tauri::command]
fn github_screenshot(name: String, slug: String, mime: String, base64: String, index: Option<usize>) -> Result<String, String> {
    if !has("gh") {
        return Err("이 PC에 gh가 없어요. gh auth login 후 다시 시도하세요.".into());
    }
    // 저장소 이름은 표시 이름 기준, 알려진 예외 두 곳만 맞춘다.
    let repo = match slug.as_str() {
        "omacommftp" => "OMACOMMFTP".to_string(),
        "omarealsearch" => "OMARealSearch".to_string(),
        _ => name.clone(),
    };
    let ext = match mime.as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let index = index.unwrap_or(1).clamp(1, 20);
    let shot_path = if index == 1 { format!("docs/screenshot.{ext}") } else { format!("docs/screenshot-{index}.{ext}") };
    let contents = format!("repos/bufflo-apps/{repo}/contents/{shot_path}");
    // 기존 파일이 있으면 sha를 같이 보내야 덮어써진다.
    let sha = gh_api(&["api", &contents, "--jq", ".sha"], None)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let mut payload = serde_json::json!({
        "message": format!("{name} 캡처 {index} 업데이트"),
        "content": base64,
    });
    if !sha.is_empty() {
        payload["sha"] = serde_json::Value::String(sha);
    }
    gh_api(
        &["api", &contents, "-X", "PUT", "--input", "-"],
        Some(&payload.to_string()),
    )
    .map_err(|e| format!("{repo} 캡처 파일 올리기 실패: {e}"))?;
    // README에 캡처 그림 줄이 없으면 첫 제목 아래에 넣는다.
    let readme_api = format!("repos/bufflo-apps/{repo}/contents/README.md");
    let mut note = format!("{repo}/{shot_path}");
    if let Ok(raw) = gh_api(&["api", &readme_api], None) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            let cur = String::from_utf8_lossy(&b64_decode(
                v.get("content").and_then(|c| c.as_str()).unwrap_or(""),
            ))
            .to_string();
            if !cur.contains(&shot_path) {
                let img = format!("\n![{name} screenshot]({shot_path})\n");
                let next = match cur.find('\n') {
                    Some(i) => format!("{}{}{}", &cur[..=i], img, &cur[i + 1..]),
                    None => format!("{cur}{img}"),
                };
                let payload = serde_json::json!({
                    "message": format!("{name} README에 캡처 추가"),
                    "content": b64_encode(next.as_bytes()),
                    "sha": v.get("sha").and_then(|c| c.as_str()).unwrap_or(""),
                });
                match gh_api(
                    &["api", &readme_api, "-X", "PUT", "--input", "-"],
                    Some(&payload.to_string()),
                ) {
                    Ok(_) => note.push_str(" + README 반영"),
                    Err(e) => note.push_str(&format!(" (README 반영 실패: {e})")),
                }
            } else {
                note.push_str(" + README 이미 있음");
            }
        }
    }
    Ok(note)
}

// v37 서버 서비스 상태 확인: 버튼을 눌렀을 때만 호출한다(자동 폴링 없음).
// HTTP 응답이 오면 상태 코드를, 연결이 안 되면 오류를 돌려준다.
#[tauri::command]
fn service_check(url: String) -> Result<String, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("확인 주소가 없어요".into());
    }
    if !has("curl") {
        return Err("이 PC에 curl이 없습니다.".into());
    }
    let out = Command::new("curl")
        .args(["-s", "-o", "/dev/null", "-w", "%{http_code}",
               "--connect-timeout", "3", "--max-time", "5", &url])
        .output()
        .map_err(|e| format!("curl 실행 실패: {e}"))?;
    let code = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if code.is_empty() || code == "000" {
        Err("응답 없음".into())
    } else {
        Ok(code)
    }
}

// v82: 45개 전부 점검의 GitHub 조회. gh 로그인만 쓰고 토큰을 저장하지
// 않는다. 저장소 45개를 GraphQL 별칭으로 묶어 읽기 전용 1회만 조회한다.
// 없는 저장소는 null로 오고 GraphQL errors가 같이 올 수 있어, gh가
// 실패 코드로 끝나도 stdout에 data가 있으면 그대로 돌려준다.
#[tauri::command]
fn github_check45(names: Vec<String>) -> Result<String, String> {
    if !has("gh") {
        return Err("이 PC에 gh가 없어요. gh auth login 후 다시 조회하세요.".into());
    }
    if names.is_empty() || names.len() > 60 {
        return Err("조회할 저장소 이름이 없어요.".into());
    }
    for name in &names {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(format!("저장소 이름이 올바르지 않아요: {name}"));
        }
    }
    let mut query = String::from("query{");
    for (i, name) in names.iter().enumerate() {
        query.push_str(&format!(
            "r{i}:repository(owner:\"bufflo-apps\",name:\"{name}\"){{name releases(first:10,orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{tagName releaseAssets(first:50){{nodes{{name}}}}}}}}}}"
        ));
    }
    query.push('}');
    let out = Command::new("gh")
        .args(["api", "graphql", "-f", &format!("query={query}")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("gh 실행 실패: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if stdout.contains("\"data\"") {
        return Ok(stdout);
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() {
        "GitHub 조회 실패 — gh auth login 상태를 확인하세요.".into()
    } else {
        format!("GitHub 조회 실패: {err}")
    })
}

pub fn run() {
    // v56 파일 자동 이동 초기 설정: DB에 저장된 설정을 읽는다.
    // 없으면 기본값(꺼짐)이라 켜기 전에는 아무것도 이동하지 않는다.
    let initial_settings = core::db::load_db(&db_path())
        .map(|d| d.settings)
        .unwrap_or_default();
    tauri::Builder::default()
        .manage(Jobs::default())
        .manage(FileRouterShared(Mutex::new(initial_settings)))
        .setup(|app| {
            spawn_file_router(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_data,
            save_data,
            export_json,
            import_json,
            scan_zips,
            extract_bundle_zip,
            recorded_deb_path,
            import_studio_json,
            recognize_scan,
            cleanup_preview,
            cleanup_move,
            fresh_start_preview,
            fresh_start_run,
            cleanup_restore_preview,
            cleanup_restore,
            folder_backup_preview,
            tool_check,
            run_job,
            cancel_job,
            http_req,
            read_sw_inbox,
            github_screenshot,
            github_check45,
            service_check
        ])
        .run(tauri::generate_context!())
        .expect("BuffloStudio 실행 실패");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        for (rel, body) in files {
            let p = src.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let zip = dir.join(name);
        let st = Command::new("zip")
            .args(["-q", "-r", &zip.to_string_lossy(), "."])
            .current_dir(&src)
            .status()
            .unwrap();
        assert!(st.success());
        zip
    }

    #[test]
    fn artifact_version_match_accepts_built_version() {
        assert!(artifact_version_matches(
            Path::new("/mnt/data/user/.cache/cargo-target/release/bundle/appimage/BuffloZip_0.29.0_amd64.AppImage"), "v29"));
        assert!(!artifact_version_matches(
            Path::new("/x/BuffloZip_0.28.0_amd64.AppImage"), "v29"));
        assert!(artifact_version_matches(Path::new("/x/app_v29_linux.AppImage"), "v29"));
        assert!(!artifact_version_matches(Path::new("/x/app.AppImage"), "v29"));
    }

    #[test]
    fn v51_search_excludes_trash_lostfound_and_files() {
        let dir = std::env::temp_dir().join(format!("studio-v51-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 가짜 /mnt/data 구성: 실제 target(z), 휴지통, lost+found, 파일.
        for rel in [
            "data/z/.cache/cargo-target/release/bundle/deb",
            "data/.Trash-1000/.cache/cargo-target/release/bundle/deb",
            "data/lost+found/.cache/cargo-target/release/bundle/deb",
            "data/other/.cache/cargo-target/release/bundle/deb",
            "home/.cache/cargo-target/release/bundle/deb",
            "dest", "source",
        ] {
            std::fs::create_dir_all(dir.join(rel)).unwrap();
        }
        std::fs::write(dir.join("data/test.txt"), b"x").unwrap();
        // 휴지통·lost+found 안에 더 새 .deb가 있어도 뽑히면 안 된다.
        for rel in [
            "data/z/.cache/cargo-target/release/bundle/deb/OMACOMMFTP_0.13.0_amd64.deb",
            "data/.Trash-1000/.cache/cargo-target/release/bundle/deb/OMACOMMFTP_0.13.0_amd64.deb",
            "data/lost+found/.cache/cargo-target/release/bundle/deb/OMACOMMFTP_0.13.0_amd64.deb",
        ] {
            std::fs::write(dir.join(rel), b"deb").unwrap();
        }
        let entries: Vec<PathBuf> = std::fs::read_dir(dir.join("data")).unwrap()
            .flatten().map(|e| e.path()).collect();
        let ordered = ordered_cargo_targets(
            vec![], &dir.join("home"), entries);
        // 실제 target(z)이 홈 캐시·기타보다 먼저, 제외 대상은 없다.
        assert_eq!(ordered[0],
            PathBuf::from("/mnt/data/user/.cache/cargo-target"));
        assert!(ordered.iter().all(|t| !path_has_excluded_component(t)));
        assert!(ordered.iter().all(|t| !t.to_string_lossy().contains("test.txt")));
        let zpos = ordered.iter().position(|t| t.ends_with("z/.cache/cargo-target")
            || t == &PathBuf::from("/mnt/data/user/.cache/cargo-target")).unwrap();
        let otherpos = ordered.iter()
            .position(|t| t.to_string_lossy().contains("other")).unwrap();
        assert!(zpos < otherpos, "{ordered:?}");
        // 찾은 곳 목록: 실제 디렉터리만, 최대 8곳.
        let mut cands: Vec<PathBuf> = (0..12).map(|i| {
            let d = dir.join(format!("searched{i}"));
            std::fs::create_dir_all(&d).unwrap();
            d
        }).collect();
        cands.push(dir.join("data/test.txt"));
        cands.push(dir.join("data/.Trash-1000/.cache/cargo-target"));
        cands.push(dir.join("없는곳"));
        let shown = format_searched_dirs(&cands);
        assert!(shown.contains("외 4곳"), "{shown}");
        assert!(!shown.contains("test.txt"), "{shown}");
        assert!(!shown.contains(".Trash"), "{shown}");
        // 이름(OMA-CommanderFTP)과 id(omacommftp) 둘 다 필터로 쓴다.
        let bundle = dir.join("data/z/.cache/cargo-target/release/bundle/deb");
        let by_name_only = collect_artifacts(&bundle,
            &["omacommanderftp".to_string()], true, ".deb");
        assert!(by_name_only.is_empty(), "이름만으로는 못 찾는 게 원래 버그");
        let by_both = collect_artifacts(&bundle,
            &["omacommanderftp".to_string(), "omacommftp".to_string()],
            true, ".deb");
        assert_eq!(by_both.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v51_recorded_deb_wins_and_falls_back() {
        let dir = std::env::temp_dir()
            .join(format!("studio-v51-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dest = dir.join("dest");
        let source = dir.join("source");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        let zip = dir.join("omacommftp-261224-v13.zip");
        std::fs::write(&zip, b"zip").unwrap();
        // 탐색으로는 dest 안 파일이 뽑힐 자리. 기록이 있으면 기록이 이긴다.
        let searched_deb = dest.join("OMACOMMFTP_0.13.0_amd64.deb");
        std::fs::write(&searched_deb, b"searched").unwrap();
        let recorded_deb = dir.join("real/OMACOMMFTP_0.13.0_amd64.deb");
        std::fs::create_dir_all(recorded_deb.parent().unwrap()).unwrap();
        std::fs::write(&recorded_deb, b"recorded").unwrap();
        let record_file = dir.join("build-artifacts.json");
        let keys = artifact_record_keys("omacommftp", "OMA-CommanderFTP", "v13");
        assert_eq!(keys, vec!["omacommftp@v13", "omacommanderftp@v13"]);
        record_built_artifact_in(&record_file, &keys, &recorded_deb).unwrap();
        let (best, _) = publish_artifact_with_record(&dest, &source,
            "omacommftp", "OMA-CommanderFTP", "v13", "ubuntu", &zip,
            &record_file);
        assert_eq!(best, Some(recorded_deb.clone()));
        // 기록 파일이 지워지면 탐색으로 폴백한다.
        std::fs::remove_file(&recorded_deb).unwrap();
        let (best, _) = publish_artifact_with_record(&dest, &source,
            "omacommftp", "OMA-CommanderFTP", "v13", "ubuntu", &zip,
            &record_file);
        assert_eq!(best, Some(searched_deb));
        // 기록이 아예 없어도 탐색한다.
        let (best, searched) = publish_artifact_with_record(&dest, &source,
            "omacommftp", "OMA-CommanderFTP", "v13", "ubuntu", &zip,
            &dir.join("없음.json"));
        assert!(best.is_some());
        assert!(searched.iter().all(|d| d.is_dir()
            && !path_has_excluded_component(d)), "{searched:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checked_target_accepts_normal_and_rejects_symlink_zip() {
        let dir = std::env::temp_dir().join(format!("studio-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = make_zip(&dir, "app-261222-v1.zip", &[("app/deploy.sh", "echo ok\n")]);
        let (name, dest) =
            checked_extract_target(&zip.to_string_lossy(), &dir.join("build").to_string_lossy())
                .unwrap();
        assert_eq!(name, "app-261222-v1");
        assert!(dest.ends_with("app-261222-v1"));

        // Symlink entry zip must be refused before extraction.
        let src = dir.join("src");
        std::os::unix::fs::symlink("/etc", src.join("app/link")).unwrap();
        let zip2 = dir.join("app-261222-v2.zip");
        let st = Command::new("zip")
            .args(["-q", "-r", "-y", &zip2.to_string_lossy(), "."])
            .current_dir(&src)
            .status()
            .unwrap();
        assert!(st.success());
        assert!(checked_extract_target(
            &zip2.to_string_lossy(),
            &dir.join("build").to_string_lossy()
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inspect_zip_finds_studio_json() {
        let dir = std::env::temp_dir().join(format!("studio-json-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let json = "{\"apps\":[{\"id\":\"omaview\",\"name\":\"OMA View\",\"kind\":\"desktop\",\"latest\":\"v1\",\"zip_prefix\":\"omaview\",\"versions\":[{\"version\":\"v1\",\"status\":\"최신\"}]}]}";
        let zip = make_zip(
            &dir,
            "omaview-261222-v1.zip",
            &[
                ("omaview/omaview-studio.json", json),
                ("omaview/package.json", "{}"),
            ],
        );
        let c = inspect_zip(&zip);
        assert_eq!(c.studio_json_name, "omaview/omaview-studio.json");
        assert_eq!(c.studio_json, json);
        // And the merge command path adds the app.
        let mut data = core::seed_data();
        let (reports, errors) = core::merge_studio_json_texts(&mut data.apps, &[c.studio_json]);
        assert!(errors.is_empty());
        assert!(reports[0].added_app);
        assert!(data.apps.iter().any(|a| a.id == "omaview"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capped_line_drains_long_and_invalid_utf8() {
        let data: Vec<u8> = [vec![0xffu8; 100_000], b"\nnext\n".to_vec()].concat();
        let mut reader = BufReader::new(&data[..]);
        let mut buf = Vec::new();
        let n = read_capped_line(&mut reader, &mut buf, 1024).unwrap();
        assert_eq!(n, 100_001);
        assert_eq!(buf.len(), 1024);
        buf.clear();
        read_capped_line(&mut reader, &mut buf, 1024).unwrap();
        assert_eq!(buf, b"next");
    }

    #[test]
    fn remote_path_validation() {
        assert_eq!(safe_remote_path("oma-software").unwrap(), "oma-software");
        assert_eq!(backup_root_folder("bufflo-backup").unwrap(), "oma-software");
        assert_eq!(backup_root_folder("oma-software").unwrap(), "oma-software");
        assert_eq!(safe_remote_path("a/b").unwrap(), "a/b");
        assert!(safe_remote_path("../x").is_err());
        assert!(safe_remote_path("-x").is_err());
        assert!(safe_remote_path("").is_err());
    }

    #[test]
    fn v10_scan_excludes_backup_and_cleanup_moves_old_only() {
        let dir = std::env::temp_dir().join(format!("studio-v10-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let zip_dir = dir.join("zip");
        std::fs::create_dir_all(zip_dir.join("backup/BuffloExplorer")).unwrap();
        std::fs::create_dir_all(zip_dir.join("sub")).unwrap();
        for name in [
            "buffloexplorer-261222-v27.zip",
            "buffloexplorer-261221-v26.zip",
            "backup/BuffloExplorer/buffloexplorer-261220-v25.zip",
            "sub/bufflozip-261222-v28.ZIP",
        ] {
            make_zip(&dir, "tmp.zip", &[("app/README.md", "x")]);
            std::fs::rename(dir.join("tmp.zip"), zip_dir.join(name)).unwrap();
            let _ = std::fs::remove_dir_all(dir.join("src"));
        }
        let data = core::seed_data();
        let zips = scan_zips_blocking(
            zip_dir.to_string_lossy().into_owned(),
            &data.apps,
            true,
            "release",
            None,
        )
        .unwrap();
        let names: Vec<&str> = zips.iter().map(|z| z.name.as_str()).collect();
        assert!(
            names.contains(&"buffloexplorer-261222-v27.zip"),
            "{names:?}"
        );
        assert!(
            names.contains(&"bufflozip-261222-v28.ZIP"),
            "subfolder+uppercase: {names:?}"
        );
        assert!(
            !names.contains(&"buffloexplorer-261220-v25.zip"),
            "backup folder excluded: {names:?}"
        );

        // Cleanup: v26 moves to backup/, v27 (latest) stays.
        let inputs = top_level_zip_inputs(&zip_dir).unwrap();
        let plan = core::plan_old_zip_cleanup(&data.apps, &inputs);
        assert_eq!(plan.keep.len(), 1);
        assert_eq!(plan.move_items.len(), 1);
        assert_eq!(plan.move_items[0].name, "buffloexplorer-261221-v26.zip");
        let dest_dir = zip_dir.join("backup/BuffloExplorer");
        let moved = move_file_unique(
            &zip_dir.join("buffloexplorer-261221-v26.zip"),
            &dest_dir,
            "buffloexplorer-261221-v26.zip",
        )
        .unwrap();
        assert!(moved.exists());
        assert!(zip_dir.join("buffloexplorer-261222-v27.zip").exists());
        // No overwrite: moving another file with a taken name renames.
        std::fs::write(zip_dir.join("buffloexplorer-261221-v26.zip"), b"new").unwrap();
        let moved2 = move_file_unique(
            &zip_dir.join("buffloexplorer-261221-v26.zip"),
            &dest_dir,
            "buffloexplorer-261221-v26.zip",
        )
        .unwrap();
        assert!(moved2.to_string_lossy().contains("-2.zip"), "{moved2:?}");
        // Restore preview sees backup zips and flags name conflicts.
        std::fs::write(zip_dir.join("buffloexplorer-261220-v25.zip"), b"here").unwrap();
        let items = restore_items(&zip_dir);
        assert!(items
            .iter()
            .any(|i| i.name.ends_with("v25.zip") && i.conflict));
        assert!(items
            .iter()
            .any(|i| i.name.ends_with("v26.zip") && !i.conflict));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v10_folder_backup_target_rules() {
        let dir = std::env::temp_dir().join(format!("studio-v10-fb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let zip_dir = dir.join("zip");
        std::fs::create_dir_all(&zip_dir).unwrap();
        std::fs::write(zip_dir.join("a.zip"), b"12345").unwrap();
        let (source, parent, name) =
            folder_backup_target(&zip_dir.to_string_lossy(), "", "folder", "").unwrap();
        assert_eq!(source, zip_dir);
        assert_eq!(parent, dir);
        assert!(name.starts_with("zip-백업-"), "{name}");
        // Existing backup name -> unique -2 name, never overwrite.
        std::fs::create_dir_all(dir.join(&name)).unwrap();
        let (_, _, name2) =
            folder_backup_target(&zip_dir.to_string_lossy(), "", "folder", &name).unwrap();
        assert!(name2.ends_with("-2"), "{name2}");
        // Destination inside the source is refused.
        assert!(folder_backup_target(
            &zip_dir.to_string_lossy(),
            &zip_dir.to_string_lossy(),
            "folder",
            ""
        )
        .is_err());
        let (count, bytes) = folder_stats(&zip_dir);
        assert_eq!((count, bytes), (1, 5));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
