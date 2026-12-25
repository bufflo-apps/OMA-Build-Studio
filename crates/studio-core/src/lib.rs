use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub mod db;
pub mod history;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct VersionEntry {
    pub version: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub blocked: bool,
    /// 최신 | 빌드 금지 | 배포 금지 | 폐기 | 거부됨 | 기록 없음 | 이전 버전
    #[serde(default)]
    pub status: String,
    /// Bufflo's own memo on this version; preserved across merges.
    #[serde(default)]
    pub memo: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    /// desktop | web | site
    pub kind: String,
    #[serde(default)]
    pub latest: String,
    #[serde(default)]
    pub zip_prefix: String,
    #[serde(default)]
    pub design: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub github: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub versions: Vec<VersionEntry>,
    /// Last run method chosen in the build dropdown (per app, saved).
    #[serde(default)]
    pub last_run_method: String,
    /// New-version alarm dismissed for this zip version (e.g. "v28").
    /// A newer zip than this raises the alarm again.
    #[serde(default)]
    pub alarm_seen_version: String,
    /// v10: newest non-blocked zip version seen in the zip folder
    /// (filename or studio json), e.g. "v29". Local scan state.
    #[serde(default)]
    pub detected_version: String,
    /// v10: last version that arrived as a version-up (zip newer than the
    /// recorded latest at detection time). Kept after `latest` moves up
    /// to it, so the alarm/버전업 list does not vanish the moment the
    /// studio json merge updates `latest` (that was why only some apps
    /// showed a version-up). Cleared when Bufflo records a newer version
    /// by hand.
    #[serde(default)]
    pub versionup_version: String,
    /// v12: a newly recognized app stays in the one-line alarm until
    /// Bufflo confirms it (individually or with 모두 확인). Saved in
    /// SQLite so a restart does not resurrect dozens of badges.
    #[serde(default)]
    pub new_app_seen: bool,
    /// v45: which zip folder this app was last seen in:
    /// "release" (배포용 OMA-) | "internal" (내부용 Bufflo) | "" unknown.
    #[serde(default)]
    pub source: String,
    /// v70: fixed app number (번호). 0 = not assigned yet. This is the
    /// identity key: names/prefixes changed repeatedly (Bufflo->OMA-)
    /// and name matching kept splitting/merging the wrong apps, so
    /// recognition now decides by number first (studio json app_no,
    /// filename noNNN token, then the built-in number table for old
    /// zips) and only falls back to name matching for unknown apps.
    #[serde(default, alias = "no", alias = "number")]
    pub app_no: u32,
}

fn home_dir() -> String { std::env::var("HOME").unwrap_or_else(|_| "/home/user".into()) }
fn default_zip_dir() -> String { format!("{}/oma-build-studio/zip", home_dir()) }
fn default_build_dir() -> String { format!("{}/bin/build", home_dir()) }
fn default_versions_server() -> String {
    "".into()
}
fn default_rclone_remote() -> String {
    String::new()
}
fn default_backup_folder() -> String {
    // External edition: user sets this in Settings when enabling
    // Google upload. Inside it, zip/zip-internal/src/studio folders
    // are created separately.
    String::new()
}
fn default_onemoreapp_url() -> String {
    String::new()
}
fn default_onemoreapp_path() -> String {
    String::new()
}
fn default_server_host() -> String { String::new() }
fn default_server_user() -> String { String::new() }
fn default_forgejo_url() -> String { String::new() }
fn default_source_root() -> String { "~/src".into() }
fn default_server_source_root() -> String { String::new() }
fn default_pipeline_state() -> String { "{}".into() }
fn default_github_org() -> String { "".into() }
fn default_folder_backup_dir() -> String {
    // Empty = next to the zip folder ("<zip폴더>-백업-YYMMDD-HHMM").
    String::new()
}
fn default_theme() -> String {
    "cafe".into()
}
fn default_lang() -> String {
    "ko".into()
}
fn default_true() -> bool {
    true
}
fn default_file_router_watch_dir() -> String {
    "~/다운로드".into()
}
fn default_file_router_oma_dir() -> String {
    "~/다운로드/oma".into()
}
fn default_file_router_bufflo_dir() -> String {
    "~/Downloads/oma-build-studio".into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    #[serde(default = "default_zip_dir")]
    pub zip_dir: String,
    #[serde(default = "default_build_dir")]
    pub build_dir: String,
    #[serde(default = "default_versions_server")]
    pub versions_server: String,
    #[serde(default = "default_rclone_remote")]
    pub rclone_remote: String,
    #[serde(default = "default_backup_folder")]
    pub backup_folder: String,
    #[serde(default)]
    pub auto_backup: bool,
    /// OneMoreApp server base URL for the manual "올리기" button.
    #[serde(default = "default_onemoreapp_url")]
    pub onemoreapp_url: String,
    /// OneMoreApp import path (POST). Editable until the API is fixed.
    #[serde(default = "default_onemoreapp_path")]
    pub onemoreapp_path: String,
    /// zip 안 *-studio.json / studio.json 인식 후 자동 저장.
    /// 끄면 인식만 하고 저장 버튼을 눌러야 반영돼요.
    #[serde(default = "default_true")]
    pub studio_json_auto_save: bool,
    /// External edition feature switches (Settings). Auto-recognition
    /// only detects zip/studio-json; it never builds or runs anything.
    #[serde(default = "default_true")]
    pub auto_recognition_enabled: bool,
    #[serde(default)]
    pub forgejo_enabled: bool,
    #[serde(default)]
    pub google_upload_enabled: bool,
    /// GitHub upload (source push, Releases, screenshot README).
    /// Default off in the external edition; enable in Settings.
    #[serde(default)]
    pub github_upload_enabled: bool,
    #[serde(default)]
    pub forgejo_nfs_path: String,
    /// v10: where the whole-zip-folder backup goes. Empty = sibling of
    /// the zip folder. Manual button only, never automatic.
    #[serde(default = "default_folder_backup_dir")]
    pub folder_backup_dir: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_lang")]
    pub lang: String,
    /// v12: top alarm detail list expanded/collapsed. Default collapsed:
    /// one summary line only. Confirming all saves it collapsed.
    #[serde(default)]
    pub alarm_expanded: bool,
    /// v13 stepwise pipeline (click only, never automatic).
    #[serde(default = "default_server_host")]
    pub server_host: String,
    #[serde(default = "default_server_user")]
    pub server_user: String,
    #[serde(default = "default_forgejo_url")]
    pub forgejo_url: String,
    #[serde(default)]
    pub forgejo_owner: String,
    #[serde(default = "default_source_root")]
    pub source_root: String,
    #[serde(default = "default_server_source_root")]
    pub server_source_root: String,
    /// JSON: appId -> {version, checked, pushed, beta, beta_ok, main, at}
    #[serde(default = "default_pipeline_state")]
    pub pipeline_state: String,
    /// v17: GitHub publish (BuffloBuild v41 transplant). Org only;
    /// gh CLI login is used, Studio stores no token/password.
    #[serde(default = "default_github_org")]
    pub github_org: String,
    /// JSON: appId -> {version, state, detail, github_url, release_url, inbox_path, at}
    #[serde(default = "default_pipeline_state")]
    pub github_publish_state: String,
    /// v44: true after "새로 시작" cleared the app list. Seed merge and
    /// history merge must not resurrect the old list afterwards.
    #[serde(default)]
    pub fresh_started: bool,
    /// v45: internal (Bufflo) zip folder, scanned separately from the
    /// release (OMA-) zip folder. Empty = "<zip_dir>/internal".
    #[serde(default)]
    pub internal_zip_dir: String,
    /// v45: when Bufflo turns this on in settings, a scan moves older
    /// versions of each app to backup/<앱이름>/ (move only, latest
    /// stays, never overwrite). Default off: detection only.
    #[serde(default)]
    pub auto_move_old_versions: bool,
    /// v52: beta build/deploy step. Default off (Bufflo 2026-12-24:
    /// "베타 하지말고 실제빌트 진행해서 제일 빨리 빌드 되는걸로"):
    /// batch and stepwise go straight to the real main build
    /// (.deb only) with no beta-confirm lock on main. Only when
    /// Bufflo turns this on in settings does the old
    /// beta -> beta-ok -> main order apply.
    #[serde(default)]
    pub beta_build_enabled: bool,
    /// v56: 파일 자동 이동. 기본 꺼짐 — Bufflo가 설정에서 켠 경우에만
    /// Studio 실행 중 감시 폴더를 보고 oma-/bufflo- 파일을 각 폴더로
    /// 이동한다. 끄면 즉시 중지한다.
    #[serde(default)]
    pub file_router_enabled: bool,
    #[serde(default = "default_file_router_watch_dir")]
    pub file_router_watch_dir: String,
    #[serde(default = "default_file_router_oma_dir")]
    pub file_router_oma_dir: String,
    #[serde(default = "default_file_router_bufflo_dir")]
    pub file_router_bufflo_dir: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            zip_dir: default_zip_dir(),
            build_dir: default_build_dir(),
            versions_server: "".into(),
            rclone_remote: String::new(),
            backup_folder: String::new(),
            auto_backup: false,
            onemoreapp_url: default_onemoreapp_url(),
            onemoreapp_path: default_onemoreapp_path(),
            studio_json_auto_save: true,
            auto_recognition_enabled: true,
            forgejo_enabled: false,
            google_upload_enabled: false,
            github_upload_enabled: false,
            forgejo_nfs_path: String::new(),
            folder_backup_dir: String::new(),
            theme: "cafe".into(),
            lang: "ko".into(),
            alarm_expanded: false,
            server_host: default_server_host(),
            server_user: default_server_user(),
            forgejo_url: default_forgejo_url(),
            forgejo_owner: String::new(),
            source_root: default_source_root(),
            server_source_root: default_server_source_root(),
            pipeline_state: default_pipeline_state(),
            github_org: default_github_org(),
            github_publish_state: default_pipeline_state(),
            fresh_started: false,
            internal_zip_dir: String::new(),
            auto_move_old_versions: false,
            beta_build_enabled: false,
            file_router_enabled: false,
            file_router_watch_dir: default_file_router_watch_dir(),
            file_router_oma_dir: default_file_router_oma_dir(),
            file_router_bufflo_dir: default_file_router_bufflo_dir(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StudioData {
    pub apps: Vec<AppEntry>,
    #[serde(default)]
    pub settings: Settings,
    /// True once the recorded history seed has been merged into data.json.
    #[serde(default)]
    pub history_merged: bool,
}


/// v45: tree group for an app. Folder source wins; otherwise the name
/// decides (OMA- = 배포용, everything else = 내부용).
pub fn app_group(name: &str, source: &str) -> &'static str {
    match source {
        "release" => "release",
        "internal" => "internal",
        _ if name.trim_start().to_lowercase().starts_with("oma") => "release",
        _ => "internal",
    }
}

/// Compare version strings like v27, 0.28.0, v0.11.0 numerically.
pub fn version_key(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

/// v10: the delivery number of a version label, compared numerically
/// (v10 > v9). "v27" -> 27, "0.28.0"/"v0.10.0" -> 28/10 (the middle
/// number is the delivery number in Bufflo's 0.N.0 scheme), "1.2.3" -> 1.
/// None when the label carries no number at all.
pub fn delivery_version(v: &str) -> Option<u64> {
    let nums = version_key(v);
    match nums.len() {
        0 => None,
        1 => Some(nums[0]),
        _ if nums[0] == 0 => Some(nums[1]),
        _ => Some(nums[0]),
    }
}
/// Numeric compare of two version labels by delivery number, then by
/// the full numeric key (0.10.1 > 0.10.0). Empty/unparseable = smallest.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    delivery_version(a)
        .unwrap_or(0)
        .cmp(&delivery_version(b).unwrap_or(0))
        .then_with(|| version_key(a).cmp(&version_key(b)))
}
/// Newest first. The entry marked 최신 always stays on top, even when
/// discarded versions carry higher numbers (buffsw v58~v64, admin v53/v54).
pub fn sort_versions_desc(vs: &mut [VersionEntry]) {
    vs.sort_by(|a, b| {
        let top = |v: &VersionEntry| if v.status == "최신" { 0 } else { 1 };
        top(a)
            .cmp(&top(b))
            .then_with(|| compare_versions(&b.version, &a.version))
    });
}

/// v10: name normalization for matching. Lowercase, ASCII letters and
/// digits only: "Bufflo-Explorer", "bufflo_explorer", "BuffloExplorer"
/// and "bufflo explorer" all become "buffloexplorer". (v9 compared the
/// zip prefix character-for-character, so any case/hyphen difference
/// silently failed to match and the version-up never showed.)
pub fn normalize_name(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}


// ---------- v70: 앱 고정 번호표 (v71: 승인 목록도 이 번호로 중복 제거) ----------
// 이름은 바뀌어도 번호는 안 바뀐다. 인식 순서:
// 1) zip 안 studio json의 app_no  2) 파일명 noNNN 토큰
//    (예: omazip-no045-261224-v31.zip, 045-omazip-...)
// 3) 아래 번호표의 별칭으로 기존 zip 파일명 매칭
// 4) 그래도 모르는 앱만 기존 이름 매칭/새 앱 생성
// 번호대: OMA 배포용 001~045, 내부용 101~, Docker 151~, 웹 201~.
pub struct AppNumberEntry {
    pub no: u32,
    pub name: &'static str,
    pub id: &'static str,
    pub aliases: &'static [&'static str],
}
pub const APP_NUMBERS: &[AppNumberEntry] = &[
    AppNumberEntry{no:1,name:"OMA-Bookmark",id:"omabookmark",aliases:&["omabookmark","bufflobookmark","bookmark"]},
    AppNumberEntry{no:2,name:"OMA-Browser",id:"omabrowser",aliases:&["omabrowser","bufflobrowser","browser"]},
    AppNumberEntry{no:3,name:"OMA-Capture",id:"omacapture",aliases:&["omacapture","bufflocapture","capture"]},
    AppNumberEntry{no:4,name:"OMA-Clip",id:"omaclip",aliases:&["omaclip","buffloclip","clip"]},
    AppNumberEntry{no:5,name:"OMA-CommanderFTP",id:"omacommftp",aliases:&["omacommftp","bufflocommftp","commftp","commanderftp","omacommanderftp","bufflocommanderftp","omaftp"]},
    AppNumberEntry{no:6,name:"OMA-CommanderRclone",id:"omacommrclone",aliases:&["omacommrclone","bufflocommrclone","commrclone","commanderrclone","omacommanderrclone","bufflocommanderrclone"]},
    AppNumberEntry{no:7,name:"OMA-Compare",id:"omacompare",aliases:&["omacompare","bufflocompare","compare"]},
    AppNumberEntry{no:8,name:"OMA-Convert",id:"omaconvert",aliases:&["omaconvert","buffloconvert","convert"]},
    AppNumberEntry{no:9,name:"OMA-DBClean",id:"omadbclean",aliases:&["omadbclean","bufflodbclean","dbclean"]},
    AppNumberEntry{no:10,name:"OMA-DLNA",id:"omadlna",aliases:&["omadlna","bufflodlna","dlna"]},
    AppNumberEntry{no:11,name:"OMA-Dock",id:"omadock",aliases:&["omadock","bufflodock","dock","cdock"]},
    AppNumberEntry{no:12,name:"OMA-DownloadManager",id:"omadownloadmanager",aliases:&["omadownloadmanager","bufflodownloadmanager","downloadmanager","dlmgr","omadlmgr","omadownloadmgr","bufflodlmgr","downloadmgr"]},
    AppNumberEntry{no:13,name:"OMA-Dupe",id:"omadupe",aliases:&["omadupe","bufflodupe","dupe"]},
    AppNumberEntry{no:14,name:"OMA-Explorer",id:"omaexplorer",aliases:&["omaexplorer","buffloexplorer","explorer"]},
    AppNumberEntry{no:15,name:"OMA-FastCopy",id:"omafastcopy",aliases:&["omafastcopy","bufflofastcopy","fastcopy"]},
    AppNumberEntry{no:16,name:"OMA-GGUF",id:"omagguf",aliases:&["omagguf","bufflogguf","gguf"]},
    AppNumberEntry{no:17,name:"OMA-LMS",id:"omalms",aliases:&["omalms","bufflolms","lms"]},
    AppNumberEntry{no:18,name:"OMA-MiniInfo",id:"omaminiinfo",aliases:&["omaminiinfo","bufflominiinfo","miniinfo"]},
    AppNumberEntry{no:19,name:"OMA-MiniPlayer",id:"omaminiplayer",aliases:&["omaminiplayer"]},
    AppNumberEntry{no:20,name:"OMA-MP3",id:"omamp3",aliases:&["omamp3","bufflomp3","mp3"]},
    AppNumberEntry{no:21,name:"OMA-Net",id:"omanet",aliases:&["omanet","bufflonet","net"]},
    AppNumberEntry{no:22,name:"OMA-NetDrive",id:"omanetdrive",aliases:&["omanetdrive","bufflonetdrive","netdrive"]},
    AppNumberEntry{no:23,name:"OMA-Pad",id:"omapad",aliases:&["omapad","bufflopad","pad"]},
    AppNumberEntry{no:24,name:"OMA-PDF",id:"omapdf",aliases:&["omapdf","bufflopdf","pdf"]},
    AppNumberEntry{no:25,name:"OMA-RealSearch",id:"omarealsearch",aliases:&["omarealsearch","bufflorealsearch","realsearch"]},
    AppNumberEntry{no:26,name:"OMA-Renamer",id:"omarenamer",aliases:&["omarenamer","bufflorenamer","renamer"]},
    AppNumberEntry{no:27,name:"OMA-Resizer",id:"omaresizer",aliases:&["omaresizer","buffloresizer","resizer"]},
    AppNumberEntry{no:28,name:"OMA-SCP",id:"omascp",aliases:&["omascp","buffloscp","scp"]},
    AppNumberEntry{no:29,name:"OMA-SiteTester",id:"omasitetester",aliases:&["omasitetester","bufflositetester","sitetester"]},
    AppNumberEntry{no:30,name:"OMA-Sonic",id:"omasonic",aliases:&["omasonic","bufflosonic","sonic"]},
    AppNumberEntry{no:31,name:"OMA-Startup",id:"omastartup",aliases:&["omastartup","bufflostartup","startup"]},
    AppNumberEntry{no:32,name:"OMA-StickyMemo",id:"omastickymemo",aliases:&["omastickymemo","bufflostickymemo","stickymemo"]},
    AppNumberEntry{no:33,name:"OMA-Sync",id:"omasync",aliases:&["omasync","bufflosync","sync"]},
    AppNumberEntry{no:34,name:"OMA-System",id:"omasystem",aliases:&["omasystem","bufflosystem"]},
    AppNumberEntry{no:35,name:"OMA-SystemInfo",id:"omasysteminfo",aliases:&["omasysteminfo","bufflosysteminfo","systeminfo"]},
    AppNumberEntry{no:36,name:"OMA-Tag",id:"omatag",aliases:&["omatag","bufflotag","tag"]},
    AppNumberEntry{no:37,name:"OMA-Torrent",id:"omatorrent",aliases:&["omatorrent","bufflotorrent","torrent"]},
    AppNumberEntry{no:38,name:"OMA-Tree",id:"omatree",aliases:&["omatree","bufflotree","tree"]},
    AppNumberEntry{no:39,name:"OMA-TreeSize",id:"omatreesize",aliases:&["omatreesize","bufflotreesize","treesize"]},
    AppNumberEntry{no:40,name:"OMA-Uninstaller",id:"omauninstaller",aliases:&["omauninstaller","bufflouninstaller","uninstaller"]},
    AppNumberEntry{no:41,name:"OMA-Video",id:"omavideo",aliases:&["omavideo","bufflovideo","video"]},
    AppNumberEntry{no:42,name:"OMA-View",id:"omaview",aliases:&["omaview","buffloview","view"]},
    AppNumberEntry{no:43,name:"OMA-Wallpaper",id:"omawallpaper",aliases:&["omawallpaper","bufflowallpaper","wallpaper"]},
    AppNumberEntry{no:44,name:"OMA-Widget",id:"omawidget",aliases:&["omawidget","bufflowidget","widget"]},
    AppNumberEntry{no:45,name:"OMA-Zip",id:"omazip",aliases:&["omazip","bufflozip","zip"]},
    AppNumberEntry{no:1,name:"Sample App",id:"sampleapp",aliases:&["sampleapp"]},AppNumberEntry{no:112,name:"OMA Build Studio",id:"omabuildstudio",aliases:&["omabuildstudio","buildstudio"]},
    AppNumberEntry{no:102,name:"BuffloBox",id:"bufflobox",aliases:&["bufflobox","box"]},
    AppNumberEntry{no:103,name:"BuffloSRVR",id:"bufflosrvr",aliases:&["bufflosrvr","srvr"]},
    AppNumberEntry{no:104,name:"BuffloALL",id:"buffloall",aliases:&["buffloall"]},
    AppNumberEntry{no:105,name:"BuffloBuild",id:"bufflobuild",aliases:&["bufflobuild"]},
    AppNumberEntry{no:106,name:"BuffloBuildTest",id:"bufflobuildtest",aliases:&["bufflobuildtest","buildtest"]},
    AppNumberEntry{no:107,name:"BuffloDownload",id:"bufflodownload",aliases:&["bufflodownload"]},
    AppNumberEntry{no:108,name:"BuffloFiles",id:"bufflofiles",aliases:&["bufflofiles"]},
    AppNumberEntry{no:109,name:"BuffloAdmin",id:"buffloadmin",aliases:&["buffloadmin","bufflotreemapadmin"]},
    AppNumberEntry{no:110,name:"BuffloMiniPlayer",id:"miniplayer",aliases:&["bufflominiplayer","miniplayer"]},
    AppNumberEntry{no:111,name:"BuffloMusic",id:"bufflomusic",aliases:&["bufflomusic","music"]},
    AppNumberEntry{no:151,name:"BuffloBookmark Docker",id:"bufflobookmarkdocker",aliases:&["bufflobookmarkdocker","bookmarkdocker","omabookmarkdocker"]},
    AppNumberEntry{no:152,name:"BuffloSiteTester Docker",id:"bufflositetesterdocker",aliases:&["bufflositetesterdocker","sitetesterdocker","omasitetesterdocker"]},
    AppNumberEntry{no:153,name:"BuffloMusic Docker",id:"bufflomusicdocker",aliases:&["bufflomusicdocker","musicdocker","omamusicdocker"]},
    AppNumberEntry{no:201,name:"treemap",id:"treemap",aliases:&["treemap"]},
    AppNumberEntry{no:202,name:"musenews",id:"musenews",aliases:&["musenews"]},
    AppNumberEntry{no:203,name:"apt",id:"apt",aliases:&["apt"]},
    AppNumberEntry{no:204,name:"buffsw",id:"buffsw",aliases:&["buffsw","buffswweb"]},
    AppNumberEntry{no:205,name:"OneMoreApp",id:"onemoreapp",aliases:&["onemoreapp"]},
    AppNumberEntry{no:206,name:"ifonly",id:"ifonly",aliases:&["ifonly"]},
    AppNumberEntry{no:207,name:"Forgejo",id:"forgejo",aliases:&["forgejo"]},
    AppNumberEntry{no:208,name:"BuffloVersions",id:"buffloversions",aliases:&["buffloversions"]},
];
pub fn app_number_entry(no: u32) -> Option<&'static AppNumberEntry> {
    APP_NUMBERS.iter().find(|e| e.no == no)
}
/// Number for an old zip base / id / name via the table aliases.
pub fn app_number_for_alias(raw: &str) -> Option<u32> {
    let n = normalize_name(raw);
    if n.is_empty() { return None; }
    APP_NUMBERS.iter()
        .find(|e| e.aliases.iter().any(|a| *a == n) || normalize_name(e.name) == n)
        .map(|e| e.no)
}
/// Number an existing app record belongs to: its saved app_no first,
/// then the table by id/name/zip_prefix.
pub fn app_record_number(a: &AppEntry) -> u32 {
    if a.app_no > 0 { return a.app_no; }
    for raw in [&a.zip_prefix, &a.id, &a.name] {
        if let Some(no) = app_number_for_alias(raw) { return no; }
    }
    0
}
/// Stamp every known app with its fixed number (idempotent).
pub fn assign_app_numbers(apps: &mut [AppEntry]) -> bool {
    let mut changed = false;
    for a in apps.iter_mut() {
        let no = app_record_number(a);
        if no > 0 && a.app_no != no { a.app_no = no; changed = true; }
    }
    changed
}
/// Filename number token: no045 / app045 segment, or a leading
/// 3-digit segment (045-omazip-...). Returns (number, stem without it).
pub fn filename_app_number(stem: &str) -> (u32, String) {
    let segs: Vec<&str> = stem.split(['-', '_', '.', ' ']).collect();
    for (i, seg) in segs.iter().enumerate() {
        let low = seg.to_lowercase();
        let digits = low.strip_prefix("no").or_else(|| low.strip_prefix("app"));
        let no = match digits {
            Some(d) if !d.is_empty() && d.len() <= 4 && d.chars().all(|c| c.is_ascii_digit()) => {
                d.parse::<u32>().unwrap_or(0)
            }
            _ if i == 0 && seg.len() == 3 && seg.chars().all(|c| c.is_ascii_digit()) => {
                seg.parse::<u32>().unwrap_or(0)
            }
            _ => 0,
        };
        if no > 0 && app_number_entry(no).is_some() {
            let rest: Vec<&str> = segs.iter().enumerate()
                .filter(|(j, _)| *j != i).map(|(_, s)| *s).collect();
            return (no, rest.join("-"));
        }
    }
    (0, stem.to_string())
}

fn is_date_segment(seg: &str) -> bool {
    (seg.len() == 6 || seg.len() == 8) && seg.chars().all(|c| c.is_ascii_digit())
}

/// One zip filename understood as (app base name, delivery version).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ParsedZipName {
    pub base: String,
    pub version: u64,
    pub version_label: String,
    /// v70: fixed app number from a noNNN filename token, 0 if absent.
    #[serde(default)]
    pub app_no: u32,
}

/// v12: browsers save a repeated download as "name-v7(2).zip" or
/// "name-v7 (2).zip". That is the same app/version, not a recognition
/// failure. Strip only a trailing parenthesized number from the stem;
/// other parenthesized text is left alone.
pub fn strip_duplicate_download_suffix(stem: &str) -> &str {
    let trimmed = stem.trim_end();
    let Some(open) = trimmed.rfind('(') else {
        return stem;
    };
    if !trimmed.ends_with(')') {
        return stem;
    }
    let inside = &trimmed[open + 1..trimmed.len() - 1];
    if inside.is_empty() || !inside.chars().all(|c| c.is_ascii_digit()) {
        return stem;
    }
    trimmed[..open].trim_end()
}

/// v10: parse the many filename shapes Bufflo actually uses:
///   buffloexplorer-261222-v27.zip   buffloexplorer-20261222-v27.zip
///   BuffloExplorer-261222-V27.ZIP   bufflo-explorer_v27.zip
///   buffloexplorer.v27.zip          BuffloExplorerV27.zip
///   buffloexplorer-261222-v0.27.0.zip
///   buffloexplorer-v27-final.zip    buffloexplorer-261222-27.zip
///   buffloexplorer_27.zip           buffloall-261222-v7(2).zip (v12)
/// Date segments (YYMMDD / YYYYMMDD) anywhere in the base are dropped.
/// v9 only accepted exactly "<prefix>-YYMMDD-vN.zip" in lowercase, so
/// every other shape was silently ignored.
pub fn parse_zip_filename(name: &str) -> Option<ParsedZipName> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let lower = file.to_lowercase();
    let raw_stem = &file[..file.len().checked_sub(4)?];
    let stem_owned;
    let stem = {
        let raw = strip_duplicate_download_suffix(raw_stem);
        // v70: pull the noNNN token out first so it never pollutes the
        // base name; the number decides identity, the name is a hint.
        let (no, rest) = filename_app_number(raw);
        stem_owned = (no, rest);
        stem_owned.1.as_str()
    };
    let filename_no = stem_owned.0;
    if !lower.ends_with(".zip") || stem.is_empty() {
        return None;
    }
    let clean_base = |raw: &str| -> String {
        raw.split(['-', '_', '.', ' '])
            .filter(|seg| !seg.is_empty() && !is_date_segment(seg))
            .collect::<Vec<_>>()
            .join("-")
    };
    let chars: Vec<(usize, char)> = stem.char_indices().collect();
    // Find the last v/V<digits> token (optionally .N.N semver) that is
    // preceded by a separator or a letter and followed by a separator
    // or the end. "v" inside a word with no digits after it is skipped.
    let mut found: Option<(usize, u64)> = None;
    for (idx, (pos, c)) in chars.iter().enumerate() {
        if *c != 'v' && *c != 'V' {
            continue;
        }
        let prev_ok = idx == 0 || {
            let p = chars[idx - 1].1;
            matches!(p, '-' | '_' | '.' | ' ') || p.is_ascii_alphabetic()
        };
        if !prev_ok {
            continue;
        }
        let rest = &stem[pos + c.len_utf8()..];
        let mut parts: Vec<u64> = Vec::new();
        let mut rest2 = rest;
        loop {
            let digits: String = rest2.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() || digits.len() > 6 {
                break;
            }
            parts.push(digits.parse().ok()?);
            rest2 = &rest2[digits.len()..];
            if rest2.starts_with('.')
                && rest2[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                && parts.len() < 3
            {
                rest2 = &rest2[1..];
            } else {
                break;
            }
        }
        if parts.is_empty() {
            continue;
        }
        let after_ok = rest2.is_empty()
            || rest2
                .chars()
                .next()
                .is_some_and(|c| matches!(c, '-' | '_' | '.' | ' '));
        if !after_ok {
            continue;
        }
        let version = if parts.len() >= 2 && parts[0] == 0 {
            parts[1]
        } else {
            parts[0]
        };
        if version == 0 || clean_base(&stem[..*pos]).is_empty() {
            continue;
        }
        found = Some((*pos, version));
    }
    if let Some((pos, version)) = found {
        return Some(ParsedZipName {
            base: clean_base(&stem[..pos]),
            version,
            version_label: format!("v{version}"),
            app_no: filename_no,
        });
    }
    // No v token: trailing separator + number, e.g. "app-261222-27" or
    // "app_27". A 6/8-digit tail is a date, not a version.
    let segs: Vec<&str> = stem.split(['-', '_', '.', ' ']).collect();
    if segs.len() >= 2 {
        let last = segs[segs.len() - 1];
        if !last.is_empty()
            && last.len() <= 4
            && last.chars().all(|c| c.is_ascii_digit())
            && !is_date_segment(last)
        {
            let version: u64 = last.parse().ok()?;
            let base = clean_base(&segs[..segs.len() - 1].join("-"));
            if version > 0 && base.chars().any(|c| c.is_ascii_alphabetic()) {
                return Some(ParsedZipName {
                    base,
                    version,
                    version_label: format!("v{version}"),
                    app_no: filename_no,
                });
            }
        }
    }
    None
}

/// Parse "buffloexplorer-261222-v27.zip" -> ("buffloexplorer", 27)
pub fn parse_zip_name(name: &str) -> Option<(String, u64)> {
    parse_zip_filename(name).map(|p| (p.base, p.version))
}

/// Web-service zips must not be cargo-run on the PC; deploy beta first.
/// v10: judged on the normalized base name, so "BuffSW_..._v57.zip"
/// and "buffsw-web-...-v57.zip" count too.
pub fn is_web_zip(name: &str) -> bool {
    let base = parse_zip_filename(name)
        .map(|p| normalize_name(&p.base))
        .unwrap_or_else(|| normalize_name(name));
    [
        "treemap",
        "musenews",
        "apt",
        "buffsw",
        "buffloversions",
        "onemoreapp",
        "ifonly",
    ]
    .iter()
    .any(|p| {
        base == *p
            || base.starts_with(&format!("{p}web"))
            || base == format!("{p}server")
    })
}

/// Match keys for one app: (key, strength). Strong = normalized id /
/// name / zip_prefix. Weaker = the same with a leading "bufflo"/"oma"
/// or a trailing "web"/"docker"/"desktop" dropped, plus the first word
/// of the display name ("buffsw (SW Web)" -> "buffsw"). v9 required an
/// exact zip_prefix hit, so e.g. seed prefix "buffsw-web" never matched
/// a real "buffsw-261222-v57.zip" file.
fn push_match_key(keys: &mut Vec<(String, u8)>, k: String, strength: u8) {
    if k.len() >= 2 && !keys.iter().any(|(e, s)| *e == k && *s >= strength) {
        keys.retain(|(e, _)| *e != k);
        keys.push((k, strength));
    }
}
fn app_match_keys(a: &AppEntry) -> Vec<(String, u8)> {
    let mut keys: Vec<(String, u8)> = Vec::new();
    for raw in [&a.id, &a.name, &a.zip_prefix] {
        push_match_key(&mut keys, normalize_name(raw), 3);
    }
    if let Some(first) = a
        .name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|s| !s.is_empty())
    {
        push_match_key(&mut keys, normalize_name(first), 2);
    }
    let strong: Vec<String> = keys.iter().map(|(k, _)| k.clone()).collect();
    for k in strong {
        for pre in ["bufflo", "oma"] {
            if let Some(rest) = k.strip_prefix(pre) {
                push_match_key(&mut keys, rest.to_string(), 2);
                // v65: 이름 변경 전후 zip이 같이 있어도 같은 앱이다.
                // bufflozip-...-v29.zip 과 omazip-...-v30.zip 이 한
                // 폴더에 있으면 옛 zip이 별도 앱을 만들어 최신 zip의
                // 일괄 대상 판정을 흐렸다. buffloX <-> omaX 별칭 키를
                // 넣어 옛 zip도 같은 앱으로 붙인다(옛 버전 표시는
                // 버전 비교로 따로 한다). MiniPlayer는 분리본과 옛
                // 앱이 따로라 제외한다(v43).
                if rest != "miniplayer" && !rest.is_empty() {
                    let other = if pre == "bufflo" { "oma" } else { "bufflo" };
                    push_match_key(&mut keys, format!("{other}{rest}"), 2);
                }
            }
        }
        for suf in ["web", "docker", "desktop", "app"] {
            if let Some(rest) = k.strip_suffix(suf) {
                push_match_key(&mut keys, rest.to_string(), 2);
            }
        }
    }
    keys
}

/// v10: find the app a candidate name (zip base, studio json id/name/
/// zip_prefix) belongs to, after normalization. The strongest unique
/// match wins; a tie between different apps is reported as ambiguous
/// instead of silently picking one (or creating a duplicate app).
pub enum AppMatch {
    Found(usize),
    Ambiguous(Vec<String>),
    None,
}
pub fn match_app(apps: &[AppEntry], candidates: &[&str]) -> AppMatch {
    let cand: Vec<String> = candidates
        .iter()
        .map(|c| normalize_name(c))
        .filter(|c| c.len() >= 2)
        .collect();
    if cand.is_empty() {
        return AppMatch::None;
    }
    let mut best: u8 = 0;
    let mut winners: Vec<usize> = Vec::new();
    for (i, a) in apps.iter().enumerate() {
        let score = app_match_keys(a)
            .iter()
            .filter(|(k, _)| cand.contains(k))
            .map(|(_, s)| *s)
            .max()
            .unwrap_or(0);
        if score > best {
            best = score;
            winners = vec![i];
        } else if score == best && score > 0 {
            winners.push(i);
        }
    }
    // v69: 옛 이름 zip(bufflobookmark-...-v9.zip)이 OMA-Bookmark
    // 별칭 키와 BuffloBookmark Docker의 docker 접미사 제거 키에
    // 같은 점수로 걸려 인식 실패가 됐다. 파일명에 docker가 없으면
    // 데스크탑 앱에, docker가 있으면 Docker 앱에 붙인다.
    if winners.len() > 1 {
        let cand_docker = cand.iter().any(|c| c.contains("docker"));
        let is_docker_app = |a: &AppEntry| {
            normalize_name(&a.name).contains("docker")
                || normalize_name(&a.id).contains("docker")
                || normalize_name(&a.zip_prefix).contains("docker")
                || normalize_name(&a.kind) == "docker"
        };
        let filtered: Vec<usize> = winners.iter().cloned()
            .filter(|&i| is_docker_app(&apps[i]) == cand_docker).collect();
        if filtered.len() == 1 {
            return AppMatch::Found(filtered[0]);
        }
        if !filtered.is_empty() {
            winners = filtered;
        }
    }
    match winners.len() {
        0 => AppMatch::None,
        1 => AppMatch::Found(winners[0]),
        _ => AppMatch::Ambiguous(winners.iter().map(|i| apps[*i].name.clone()).collect()),
    }
}

pub fn app_for_zip<'a>(apps: &'a [AppEntry], zip_name: &str) -> Option<&'a AppEntry> {
    let parsed = parse_zip_filename(zip_name)?;
    // v70: number decides. Filename token first, then the table alias
    // for old zips (bufflobookmark-... -> 001, never the Docker 151).
    let no = if parsed.app_no > 0 { parsed.app_no }
        else { app_number_for_alias(&parsed.base).unwrap_or(0) };
    if no > 0 {
        if let Some(a) = apps.iter().find(|a| app_record_number(a) == no) {
            return Some(a);
        }
    }
    // v48: an exact zip_prefix hit decides identity first. After the
    // OMA- rename the filename base (omazip) is the new zip_prefix,
    // while the studio json id stayed bufflozip for history; the old
    // score tie between the filename app and the json app split one
    // app into two tree entries and hid the detected zip from both.
    let base = normalize_name(&parsed.base);
    // v63: omazip 파일은 기록이 씨앗(zip/BuffloZip/bufflozip)으로
    // 갈라져 있어도 무조건 그 앱 것이다. 파일명이 기준이다.
    if base == "omazip" {
        if let Some(a) = apps.iter().find(|a| {
            ["zip", "bufflozip", "omazip"].contains(&normalize_name(&a.id).as_str())
                || ["zip", "bufflozip", "omazip"]
                    .contains(&normalize_name(&a.zip_prefix).as_str())
                || ["bufflozip", "omazip"].contains(&normalize_name(&a.name).as_str())
        }) {
            return Some(a);
        }
    }
    if let Some(a) = apps.iter().find(|a| normalize_name(&a.zip_prefix) == base) {
        return Some(a);
    }
    if let Some(a) = apps.iter().find(|a| normalize_name(&a.id) == base) {
        return Some(a);
    }
    match match_app(apps, &[&parsed.base]) {
        AppMatch::Found(i) => Some(&apps[i]),
        _ => None,
    }
}

/// v48: two entries are the same app when a strong identity overlaps:
/// same normalized zip_prefix, or one's id equals the other's
/// zip_prefix (seed "zip"/prefix "bufflozip" vs detected id
/// "bufflozip"/prefix "omazip"; filename app id/prefix "omazip" vs
/// json app prefix "omazip"). A shared stripped base alone is NOT
/// enough: BuffloMiniPlayer (bufflominiplayer) and the separated
/// OMA Mini Player (omaminiplayer) must stay separate (v43).
fn same_app_identity(a: &AppEntry, b: &AppEntry) -> bool {
    // v70: same fixed number = same app, whatever the names are.
    let (na, nb) = (app_record_number(a), app_record_number(b));
    if na > 0 && na == nb { return true; }
    let (ai, ap) = (normalize_name(&a.id), normalize_name(&a.zip_prefix));
    let (bi, bp) = (normalize_name(&b.id), normalize_name(&b.zip_prefix));
    if (!ap.is_empty() && ap == bp)
        || (!ai.is_empty() && ai == bi)
        || (!ai.is_empty() && ai == bp)
        || (!bi.is_empty() && bi == ap)
    {
        return true;
    }
    // v49: OMA- rename pair buffloX <-> omaX is one app even when
    // no id/prefix literally overlaps (seed zip/bufflozip vs
    // detected omazip/omazip). This duplicate survived v48 and
    // its core test failed on the v48 zip itself. Exception:
    // BuffloMiniPlayer vs the separated OMA-MiniPlayer stay apart.
    let renamed = |x: &str, y: &str| {
        let (xb, yb) = (x.strip_prefix("bufflo"), y.strip_prefix("oma"));
        match (xb, yb) {
            (Some(r), Some(r2)) => r == r2 && r != "miniplayer" && !r.is_empty(),
            _ => false,
        }
    };
    renamed(&ap, &bp) || renamed(&bp, &ap) || renamed(&ai, &bi) || renamed(&bi, &ai)
}

fn app_canonical_rank(a: &AppEntry) -> (u8, u64, usize) {
    // Prefer the renamed OMA- entry, then the newer latest, then the
    // entry carrying more version history.
    let oma = u8::from(
        normalize_name(&a.zip_prefix).starts_with("oma")
            || a.name.trim_start().to_lowercase().starts_with("oma"),
    );
    (oma, delivery_version(&a.latest).unwrap_or(0), a.versions.len())
}

/// Merge `other` into `keep`, preserving every record: version
/// history union (user memo kept), newest latest/detected, non-empty
/// descriptive fields, local UI state from whichever side has it.
fn merge_app_into(keep: &mut AppEntry, other: AppEntry) {
    for ov in other.versions {
        match keep.versions.iter_mut().find(|v| v.version == ov.version) {
            Some(v) => {
                if v.memo.trim().is_empty() {
                    v.memo = ov.memo.clone();
                }
                if v.date.trim().is_empty() {
                    v.date = ov.date.clone();
                }
                if v.note.trim().is_empty() {
                    v.note = ov.note.clone();
                }
                // A discarded/blocked record on either side stays blocked,
                // unless this is the merged latest (normalize_latest runs
                // afterwards and only resurrects the exact latest entry).
                if ov.blocked {
                    v.blocked = true;
                }
                if v.status.trim().is_empty() {
                    v.status = ov.status.clone();
                }
            }
            None => keep.versions.push(ov),
        }
    }
    if compare_versions(&other.latest, &keep.latest) == std::cmp::Ordering::Greater {
        keep.latest = other.latest.clone();
    }
    if compare_versions(&other.detected_version, &keep.detected_version)
        == std::cmp::Ordering::Greater
    {
        keep.detected_version = other.detected_version.clone();
    }
    if compare_versions(&other.versionup_version, &keep.versionup_version)
        == std::cmp::Ordering::Greater
    {
        keep.versionup_version = other.versionup_version.clone();
    }
    if compare_versions(&other.alarm_seen_version, &keep.alarm_seen_version)
        == std::cmp::Ordering::Greater
    {
        keep.alarm_seen_version = other.alarm_seen_version.clone();
    }
    // Descriptive fields: keep the canonical (newer/OMA) wording, fill
    // blanks from the other side so nothing recorded is lost.
    if keep.design.trim().is_empty() {
        keep.design = other.design.clone();
    }
    if keep.features.is_empty() {
        keep.features = other.features.clone();
    }
    if keep.memo.trim().is_empty() {
        keep.memo = other.memo.clone();
    } else if !other.memo.trim().is_empty() && other.memo != keep.memo {
        keep.memo = format!("{} / {}", keep.memo, other.memo);
    }
    for l in other.links {
        if !keep.links.contains(&l) {
            keep.links.push(l);
        }
    }
    if keep.github.trim().is_empty() {
        keep.github = other.github.clone();
    }
    if keep.site.trim().is_empty() {
        keep.site = other.site.clone();
    }
    if keep.last_run_method.trim().is_empty() {
        keep.last_run_method = other.last_run_method.clone();
    }
    if keep.source.trim().is_empty() {
        keep.source = other.source.clone();
    }
    if other.kind == "web" {
        keep.kind = "web".into();
    }
    if keep.app_no == 0 { keep.app_no = other.app_no; }
    keep.new_app_seen = keep.new_app_seen && other.new_app_seen;
    normalize_latest(keep);
}

/// v48: collapse duplicate entries for one app (seed vs filename vs
/// studio-json identities after the OMA- rename) into a single tree
/// entry. The canonical entry takes the OMA- name and zip_prefix, and
/// its id becomes that zip_prefix (omazip/omatree) so the source
/// folder, Forgejo repo and detected zip all line up. Stage/publish
/// history lives in settings keyed by app@version; the UI alias
/// lookup (bufflo<->oma, stripped base) keeps old keys visible.
/// Returns true when anything merged.
pub fn dedupe_apps(apps: &mut Vec<AppEntry>) -> bool {
    let mut changed = assign_app_numbers(apps);
    let mut i = 0;
    while i < apps.len() {
        let mut j = i + 1;
        while j < apps.len() {
            if same_app_identity(&apps[i], &apps[j]) {
                let other = apps.remove(j);
                // Canonical side stays at i; swap first when the other
                // entry ranks higher (OMA- name / newer latest).
                if app_canonical_rank(&other) > app_canonical_rank(&apps[i]) {
                    let old = std::mem::replace(&mut apps[i], other);
                    merge_app_into(&mut apps[i], old);
                } else {
                    merge_app_into(&mut apps[i], other);
                }
                changed = true;
            } else {
                j += 1;
            }
        }
        // Canonicalize a renamed OMA- app even when it stands alone:
        // id follows the oma zip_prefix so pipeSource/Forgejo/detected
        // zip agree (bufflozip id + omazip prefix -> id omazip).
        let a = &mut apps[i];
        let prefix = normalize_name(&a.zip_prefix);
        if prefix.starts_with("oma") && normalize_name(&a.id) != prefix {
            a.id = a.zip_prefix.trim().to_string();
            changed = true;
        }
        i += 1;
    }
    changed
}

/// v49: tree shows only the real apps. Real = display name is
/// "OMA-이름" (no space) and, once a scan has run, a real zip for
/// the app was detected. Old "OMA 이름" (space) entries saved in
/// the DB by earlier scans stay in the DB with their records, but
/// are hidden from the tree (not deleted): 51 of them floated in
/// the tree with no real zip, so Bufflo could not tell which was
/// real. Internal (Bufflo) apps always show. Before the first
/// scan, OMA- names show so the tree is not empty at startup.
/// The UI (app.js treeVisible/hasRealZip) mirrors this rule.
pub fn tree_visible(name: &str, release_group: bool, scanned: bool, has_real_zip: bool) -> bool {
    if !release_group {
        return true;
    }
    if !name.trim_start().starts_with("OMA-") {
        return false;
    }
    if !scanned {
        return true;
    }
    has_real_zip
}

/// Does a history entry like "v27" or "v58~v64" cover zip version `n`?
pub fn version_entry_covers(entry: &VersionEntry, n: u64) -> bool {
    let nums = version_key(&entry.version);
    if entry.version.contains('~') && nums.len() >= 2 {
        return n >= nums[0].min(nums[1]) && n <= nums[0].max(nums[1]);
    }
    nums.len() == 1 && nums[0] == n
}

/// A zip recorded as discarded/rejected/blocked in history must never run,
/// even when its number is higher than the current latest
/// (buffsw v58~v64, admin v53/v54).
pub fn zip_history_blocked(app: &AppEntry, zip_name: &str) -> bool {
    let Some((_, n)) = parse_zip_name(zip_name) else {
        return false;
    };
    // An exact "최신" entry wins over an overlapping discarded range
    // (buffsw v57 is latest while v53~v58 is recorded as discarded).
    if delivery_version(&app.latest) == Some(n)
        && app
            .versions
            .iter()
            .any(|v| v.version == app.latest && v.status == "최신" && !v.blocked)
    {
        return false;
    }
    app.versions.iter().any(|v| {
        version_entry_covers(v, n)
            && (v.blocked
                || matches!(
                    v.status.as_str(),
                    "빌드 금지" | "배포 금지" | "폐기" | "거부됨"
                ))
    })
}

/// A zip is blocked when its version is below the app's latest recorded
/// version, or when history marks that version discarded/blocked.
pub fn zip_blocked(app: &AppEntry, zip_name: &str) -> bool {
    // v53: 진짜 목록 zip은 옛 기록 때문에 막지 않아요. OMA-MP3 v6가
    // 옛 BuffloMP3 v10 기록(latest v10) 때문에 '옛 버전 · 빌드 금지'로
    // 표시돼 일괄에서 빠졌어요. 같은 날짜 옛 재작성(v3/v4)은 목록에
    // 없어서 그대로 막혀요.
    if FRESH_REAL_261224.contains(&zip_name.to_lowercase().as_str()) {
        return false;
    }
    // v63: omazip v29 이상은 옛 기록 때문에 막지 않는다.
    if zip_name.to_lowercase().starts_with("omazip") {
        if let Some((_, n)) = parse_zip_name(zip_name) {
            if n >= 29 {
                return false;
            }
        }
    }
    if zip_history_blocked(app, zip_name) {
        return true;
    }
    let Some((_, n)) = parse_zip_name(zip_name) else {
        return false;
    };
    // v10: "0.28.0" latest compares as delivery 28, so v27 is blocked
    // and v29 is not (v9 skipped the check for semver latest entirely).
    match delivery_version(&app.latest) {
        Some(latest) => n < latest,
        None => false,
    }
}

fn app(
    id: &str,
    name: &str,
    kind: &str,
    latest: &str,
    zip: &str,
    design: &str,
    feats: &[&str],
    memo: &str,
) -> AppEntry {
    AppEntry {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
        latest: latest.into(),
        zip_prefix: zip.into(),
        design: design.into(),
        features: feats.iter().map(|s| s.to_string()).collect(),
        memo: memo.into(),
        links: vec![],
        github: String::new(),
        site: String::new(),
        last_run_method: String::new(),
        alarm_seen_version: String::new(),
        detected_version: String::new(),
        versionup_version: String::new(),
        new_app_seen: true,
        // Seed entries have no folder source yet; the first scan sets
        // "release"/"internal", and until then app_group uses the name.
        source: String::new(),
        app_no: 0, // v70: seed_data() stamps numbers via assign_app_numbers
        versions: vec![VersionEntry {
            version: latest.into(),
            date: String::new(),
            note: "기록 기준 최신 전달본. 이 아래 버전은 빌드/배포 금지.".into(),
            blocked: false,
            status: "최신".into(),
            memo: String::new(),
        }],
    }
}

/// External edition seed: only the bundled sample app and OMA OMA Build Studio itself.
pub fn seed_data() -> StudioData {
    let mut apps = vec![
        app("sampleapp","Sample App","desktop","v1","sampleapp","Sample app included for KVM testing.",&["Sample zip recognition","Version display"],"sample/sampleapp-261224-v1.zip"),
        app("omabuildstudio","OMA OMA Build Studio","desktop","v1","omabuildstudio","Left app tree; right design/version/build/upload/backup tabs; bottom log.",&["App and version management","Build and test","Publish preparation","Sample zip included"],"External registration edition"),
    ];
    assign_app_numbers(&mut apps);
    StudioData { apps, settings: Settings::default(), history_merged: true }
}

/// Fill each app's version list from the recorded history seed.
/// Apps without a history entry keep their single latest entry.
pub fn apply_history(apps: &mut [AppEntry]) {
    for (id, rows) in history::history_seed() {
        if let Some(a) = apps.iter_mut().find(|a| a.id == id) {
            a.versions = rows
                .iter()
                .map(|(v, d, st, n)| VersionEntry {
                    version: v.to_string(),
                    date: d.to_string(),
                    note: n.to_string(),
                    blocked: *st != "최신" && *st != "이전 버전",
                    status: st.to_string(),
                    memo: String::new(),
                })
                .collect();
            if let Some(top) = rows.first() {
                if top.2 == "최신" {
                    a.latest = top.0.to_string();
                }
            }
        }
    }
}

/// Merge the recorded history seed into existing user data.
/// - User edits (design/features/memo/links/github/site/settings) are kept.
/// - A version present in both takes date/status/note from the record,
///   but keeps the user's own memo on that version.
/// - User-only versions (recorded by hand) are kept.
/// - Seed apps missing from existing data are added only on the first
///   merge, so an app the user deleted stays deleted afterwards.
pub fn merge_with_seed(mut existing: StudioData) -> StudioData {
    assign_app_numbers(&mut existing.apps); // v70
    if existing.settings.fresh_started {
        // v48: even after 새로 시작, collapse seed/filename/json
        // duplicates already saved in the DB into one entry.
        dedupe_apps(&mut existing.apps);
        existing.history_merged = true;
        return existing;
    }
    let seed = seed_data();
    let first = !existing.history_merged;
    for sa in &seed.apps {
        match existing.apps.iter_mut().find(|a| a.id == sa.id) {
            Some(a) => {
                for sv in &sa.versions {
                    match a.versions.iter_mut().find(|v| v.version == sv.version) {
                        Some(v) => {
                            let memo = std::mem::take(&mut v.memo);
                            *v = sv.clone();
                            v.memo = memo;
                        }
                        None => a.versions.push(sv.clone()),
                    }
                }
                // Newer recorded latest wins; a newer hand-recorded one stays.
                if compare_versions(&sa.latest, &a.latest) == std::cmp::Ordering::Greater {
                    a.latest = sa.latest.clone();
                    a.versionup_version = sa.latest.clone();
                }
                sort_versions_desc(&mut a.versions);
                // Exactly the entry matching `latest` is the current one.
                for v in &mut a.versions {
                    if v.version == a.latest && v.status != "폐기" && v.status != "거부됨" {
                        v.status = "최신".into();
                        v.blocked = false;
                    } else if v.status == "최신" {
                        v.status = "빌드 금지".into();
                        v.blocked = true;
                    }
                }
            }
            None => {
                if first {
                    existing.apps.push(sa.clone());
                }
            }
        }
    }
    dedupe_apps(&mut existing.apps);
    existing.history_merged = true;
    existing
}

// ---------- v3: run-method detection (build dropdown) ----------

/// One selectable build/run method detected inside a zip.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RunMethod {
    /// Stable id (hash of group+command+workdir); saved per app.
    pub id: String,
    pub label: String,
    /// One line: what it does and where the result lands.
    pub description: String,
    /// Dropdown group: BuildTest | 배포 | 스크립트 | Cargo | 기타 | 실행 파일 | README
    pub group: String,
    /// Shell command run inside `workdir` after the zip is extracted.
    pub command: String,
    /// Directory inside the extracted zip ("" = extraction root).
    pub workdir: String,
    /// "" or "main" (main deploy needs a confirm in the UI).
    #[serde(default)]
    pub confirm: String,
}

fn method_id(group: &str, command: &str, workdir: &str) -> String {
    // FNV-1a, stable across runs so the saved choice survives rescans.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("{group}|{command}|{workdir}").bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("m{h:016x}")
}

fn dir_of(entry: &str) -> String {
    match entry.rfind('/') {
        Some(p) => entry[..p].to_string(),
        None => String::new(),
    }
}
fn base_of(entry: &str) -> &str {
    entry.rsplit('/').next().unwrap_or(entry)
}
fn depth(entry: &str) -> usize {
    entry.matches('/').count()
}
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Parse one `unzip -Z -l` line into (entry name, executable bit).
/// Format: -rwxrwx---  3.0 unx  size tx  comp stor 26-Dec-22 07:32 name
pub fn parse_zipinfo_line(line: &str) -> Option<(String, bool)> {
    let mut it = line.splitn(10, |c: char| c.is_whitespace());
    let perm = it.next()?;
    // v53: python zipfile로 만든 zip은 파일 종류 자리가 '?'로 나와요
    // (외부 속성 종류 비트 없음). 폴더 엔트리가 없는 zip 6개
    // (Bookmark/Browser/Clip/DownloadManager/MiniInfo/SiteTester)가
    // 전부 '?'라 한 개도 인식되지 않았어요. '?'도 파일로 받아요.
    if perm.len() != 10 || !matches!(perm.chars().next(), Some('-' | 'd' | 'l' | '?')) {
        return None;
    }
    // Skip version/os/size/type/comp/method/date/time, keep the rest as name.
    let rest: Vec<&str> = line[perm.len()..].split_whitespace().collect();
    if rest.len() < 9 {
        return None;
    }
    let name = rest[8..].join(" ");
    if name.is_empty() {
        return None;
    }
    Some((name, perm.contains('x')))
}

/// Commands written in a README (code lines only). Returns shell commands.
pub fn readme_commands(readme: &str) -> Vec<String> {
    const PREFIXES: &[&str] = &[
        "./", "bash ", "sh ", "cargo ", "npm ", "pnpm ", "yarn ", "make", "docker ", "python ",
        "python3 ", "tauri ",
    ];
    let mut out: Vec<String> = Vec::new();
    for raw in readme.lines() {
        let mut line = raw.trim().trim_start_matches('`').trim();
        if let Some(rest) = line.strip_prefix("$ ") {
            line = rest.trim();
        }
        // Only accept lines that are just a command (optionally in backticks).
        let line = line.trim_end_matches('`').trim();
        if line.is_empty()
            || line.contains('<')
            || line.contains("://")
            || line.starts_with('#')
            || line.len() > 160
        {
            continue;
        }
        if PREFIXES.iter().any(|p| line.starts_with(p)) && !out.iter().any(|c| c == line) {
            out.push(line.to_string());
        }
    }
    out
}

fn package_scripts(package_json: &str) -> Vec<String> {
    let Some(start) = package_json.find("\"scripts\"") else {
        return vec![];
    };
    let rest = &package_json[start..];
    let Some(open) = rest.find('{') else {
        return vec![];
    };
    let body = &rest[open + 1..];
    let mut keys = Vec::new();
    let mut chars = body.chars().peekable();
    let mut level = 1;
    while let Some(c) = chars.next() {
        match c {
            '{' => level += 1,
            '}' => {
                level -= 1;
                if level == 0 {
                    break;
                }
            }
            '"' if level == 1 => {
                let mut key = String::new();
                for c2 in chars.by_ref() {
                    if c2 == '"' {
                        break;
                    }
                    key.push(c2);
                }
                // A key is followed by ':'; a value string is not at level 1
                // before its key, so also require the next non-space is ':'.
                let mut peek = String::new();
                for c3 in chars.by_ref() {
                    if c3.is_whitespace() {
                        continue;
                    }
                    peek.push(c3);
                    break;
                }
                if peek == ":" && !key.is_empty() {
                    keys.push(key);
                }
            }
            _ => {}
        }
    }
    keys
}

fn make_targets(makefile: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in makefile.lines() {
        if line.starts_with(|c: char| c.is_whitespace()) || line.starts_with('#') {
            continue;
        }
        if let Some((target, rest)) = line.split_once(':') {
            let t = target.trim();
            if !t.is_empty()
                && !t.contains('=')
                && !t.contains('$')
                && !t.contains('%')
                && t != ".PHONY"
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
                && !rest.starts_with('=')
                && !out.iter().any(|x: &String| x == t)
            {
                out.push(t.to_string());
            }
        }
    }
    out
}

const BUILDTEST_DESKTOP: &str = "set -e\necho 'Ubuntu 빠른 빌드: .deb만 만들어요. AppImage 포장은 최종 배포 때만 해요.'\ninner=$(find . -maxdepth 2 -name build-appimage.sh | head -1)\nif [ -n \"$inner\" ]; then cd \"$(dirname \"$inner\")\"; fi\ndeb=''\nif [ -f src-tauri/tauri.conf.json ]; then\nprod=$(sed -n 's/.*\"productName\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p' src-tauri/tauri.conf.json | head -1)\nprodn=$(printf %s \"$prod\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')\ncargo tauri build --bundles deb\ncandfile=$(mktemp)\nfor d in \"${CARGO_TARGET_DIR:-}\" src-tauri/target target /mnt/data/user/.cache/cargo-target \"$HOME/.cache/cargo-target\" /mnt/data/*/.cache/cargo-target; do\ncase \"$d\" in */.Trash*/*|*/lost+found/*) continue;; esac\nif [ -n \"$d\" ] && [ -d \"$d/release/bundle/deb\" ]; then find \"$d/release/bundle/deb\" -maxdepth 1 -name '*.deb' -type f -printf '%T@ %p\\n' >> \"$candfile\"; fi\ndone\nsort -nr \"$candfile\" > \"$candfile.sorted\"\nwhile read -r ts f; do bn=$(basename \"$f\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9.'); case \"$bn\" in \"$prodn\"*) deb=\"$f\"; break;; esac; done < \"$candfile.sorted\"\nrm -f \"$candfile\" \"$candfile.sorted\"\nif [ -z \"$deb\" ]; then echo '빌드는 끝났는데 .deb 파일을 못 찾았어요 (bundle/deb 확인).'; exit 1; fi\ncase \"$deb\" in /*) ;; *) deb=\"$(pwd)/$deb\";; esac\necho \"Ubuntu .deb 완성: $deb\"\nif [ -n \"${DEB_PATH_FILE:-}\" ]; then printf %s \"$deb\" > \"$DEB_PATH_FILE\"; fi\nelif [ -f Cargo.toml ]; then cargo build --release\nelif [ -f src-tauri/Cargo.toml ]; then cd src-tauri; cargo build --release; cd ..\nelse echo '빌드 방법을 못 찾았어요 (src-tauri/tauri.conf.json/Cargo.toml 없음)'; exit 1; fi\nif [ -n \"$deb\" ]; then\ntmp=$(mktemp -d); bin=''\nif command -v dpkg-deb >/dev/null 2>&1 && dpkg-deb -x \"$deb\" \"$tmp\"; then bin=$(find \"$tmp/usr/bin\" -maxdepth 1 -type f 2>/dev/null | head -1); fi\nif [ -n \"$bin\" ]; then echo \"실행 테스트 (.deb 안 실행 파일, 화면 닫으면 단계 완료): $bin\"; chmod +x \"$bin\"; env -u PYTHONHOME -u PYTHONPATH -u PYTHONSTARTUP -u PYTHONEXECUTABLE -u PYTHONUSERBASE -u VIRTUAL_ENV -u LD_LIBRARY_PATH -u APPDIR -u APPIMAGE \"$bin\"; else echo '.deb는 완성됐는데 실행 파일을 못 찾아 실행 테스트는 건너뛰었어요.'; fi\nrm -rf \"$tmp\"\nelse\nbin=$(find . -path '*/target/release/*' -maxdepth 6 -type f -perm -u+x ! -name '*.d' ! -name '*.rlib' | head -1)\nif [ -n \"$bin\" ]; then echo \"실행 테스트: $bin\"; \"$bin\"; else echo '빌드 완료. 실행할 파일을 못 찾아 실행 테스트는 건너뛰었어요.'; fi\nfi";


// v54: .deb 만들어서 설치 (Bufflo 2026-12-24 "오른쪽화면에 빌드,테스트
// 실행방법에는 그 명령이 없어. 추가해줘" + 내부 프로그램은 그걸로 사용).
// BuildTest 방식은 .deb를 만들어 실행 테스트만 하고 설치는 안 했어요.
// 이 방법은 메인 빌드와 같은 방식으로 ~/.local에 설치까지 해요(sudo 없음).
const DEB_INSTALL_DESKTOP: &str = "set -e\necho 'Ubuntu 빠른 빌드: .deb만 만들어요. AppImage 포장은 최종 배포 때만 해요.'\ninner=$(find . -maxdepth 2 -name build-appimage.sh | head -1)\nif [ -n \"$inner\" ]; then cd \"$(dirname \"$inner\")\"; fi\ndeb=''\nif [ -f src-tauri/tauri.conf.json ]; then\nprod=$(sed -n 's/.*\"productName\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p' src-tauri/tauri.conf.json | head -1)\nprodn=$(printf %s \"$prod\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')\ncargo tauri build --bundles deb\ncandfile=$(mktemp)\nfor d in \"${CARGO_TARGET_DIR:-}\" src-tauri/target target /mnt/data/user/.cache/cargo-target \"$HOME/.cache/cargo-target\" /mnt/data/*/.cache/cargo-target; do\ncase \"$d\" in */.Trash*/*|*/lost+found/*) continue;; esac\nif [ -n \"$d\" ] && [ -d \"$d/release/bundle/deb\" ]; then find \"$d/release/bundle/deb\" -maxdepth 1 -name '*.deb' -type f -printf '%T@ %p\\n' >> \"$candfile\"; fi\ndone\nsort -nr \"$candfile\" > \"$candfile.sorted\"\nwhile read -r ts f; do bn=$(basename \"$f\" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9.'); case \"$bn\" in \"$prodn\"*) deb=\"$f\"; break;; esac; done < \"$candfile.sorted\"\nrm -f \"$candfile\" \"$candfile.sorted\"\nif [ -z \"$deb\" ]; then echo '빌드는 끝났는데 .deb 파일을 못 찾았어요 (bundle/deb 확인).'; exit 1; fi\ncase \"$deb\" in /*) ;; *) deb=\"$(pwd)/$deb\";; esac\necho \"Ubuntu .deb 완성: $deb\"\nif [ -n \"${DEB_PATH_FILE:-}\" ]; then printf %s \"$deb\" > \"$DEB_PATH_FILE\"; fi\nelif [ -f Cargo.toml ]; then cargo build --release\nelif [ -f src-tauri/Cargo.toml ]; then cd src-tauri; cargo build --release; cd ..\nelse echo '빌드 방법을 못 찾았어요 (src-tauri/tauri.conf.json/Cargo.toml 없음)'; exit 1; fi\nif [ -z \"$deb\" ]; then echo '.deb를 못 만들어 설치를 멈췄어요 (Tauri 앱이 아니에요).'; exit 1; fi\ntmp=$(mktemp -d); bin=''\nif command -v dpkg-deb >/dev/null 2>&1 && dpkg-deb -x \"$deb\" \"$tmp\"; then bin=$(find \"$tmp/usr/bin\" -maxdepth 1 -type f 2>/dev/null | head -1); fi\nif [ -z \"$bin\" ]; then echo '.deb 안 실행 파일을 못 찾아 설치를 멈췄어요.'; rm -rf \"$tmp\"; exit 1; fi\nbinname=$(basename \"$bin\"); opt=\"$HOME/.local/opt/$binname\"\nmkdir -p \"$opt\" \"$HOME/.local/bin\" \"$HOME/.local/share/applications\"\ninstall -m 755 \"$bin\" \"$opt/$binname\"\nln -sfn \"$opt/$binname\" \"$HOME/.local/bin/$binname\"\ncp -f \"$deb\" \"$opt/\"\ndesk=$(find \"$tmp/usr/share/applications\" -maxdepth 1 -name '*.desktop' 2>/dev/null | head -1)\nif [ -n \"$desk\" ]; then sed \"s|^Exec=.*|Exec=$opt/$binname %F|\" \"$desk\" > \"$HOME/.local/share/applications/$(basename \"$desk\")\"; echo \"메뉴 등록: $HOME/.local/share/applications/$(basename \"$desk\")\"; fi\nif [ -d \"$tmp/usr/share/icons\" ]; then mkdir -p \"$HOME/.local/share/icons\"; cp -r \"$tmp/usr/share/icons/.\" \"$HOME/.local/share/icons/\" 2>/dev/null || true; fi\nrm -rf \"$tmp\"\necho \"설치 완료: $opt/$binname\"";

const BUILDTEST_WEB: &str = "set -e; \
inner=$(find . -maxdepth 2 -name deploy.sh | head -1); \
if [ -z \"$inner\" ]; then echo 'deploy.sh가 없어요. 배포할 수 없어요.'; exit 1; fi; \
cd \"$(dirname \"$inner\")\"; chmod +x deploy.sh; ./deploy.sh beta";

/// Detect every build/run method that actually exists inside a zip.
/// `entries` = all entry names, `executables` = entries with the x bit,
/// `readme`/`package_json`/`makefile` = contents of the shallowest such
/// files ("" when absent), with their directories in `*_dir`.
#[allow(clippy::too_many_arguments)]
pub fn detect_run_methods(
    entries: &[String],
    executables: &[String],
    web: bool,
    readme: &str,
    readme_dir: &str,
    package_json: &str,
    package_dir: &str,
    makefile: &str,
    makefile_dir: &str,
) -> Vec<RunMethod> {
    let mut out: Vec<RunMethod> = Vec::new();
    let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut push = |group: &str,
                    label: String,
                    description: String,
                    command: String,
                    workdir: String,
                    confirm: &str| {
        let id = method_id(group, &command, &workdir);
        if !seen_ids.insert(id.clone()) {
            return;
        }
        out.push(RunMethod {
            id,
            label,
            description,
            group: group.into(),
            command,
            workdir,
            confirm: confirm.into(),
        });
    };

    let files: Vec<&String> = entries.iter().filter(|e| !e.ends_with('/')).collect();
    let base_names: std::collections::HashSet<&str> = files.iter().map(|e| base_of(e)).collect();
    let has = |name: &str| base_names.contains(name);
    let shallow = |name: &str| {
        files
            .iter()
            .filter(|e| base_of(e) == name)
            .min_by_key(|e| depth(e))
            .map(|e| (*e).clone())
    };

    // 0) v54: .deb 빌드·설치. 데스크탑 앱이면 전부 드롭다운에 나와요.
    // 내부 프로그램(Bufflo)은 UI에서 이 방법이 기본 선택돼요.
    if !web && (has("build-appimage.sh") || has("Cargo.toml") || has("tauri.conf.json")) {
        push(
            "설치",
            ".deb 빌드·설치 (Ubuntu 빠른 빌드)".into(),
            "Ubuntu .deb만 빠르게 만들어 ~/.local에 설치해요(sudo 없음, 메뉴 등록 포함). AppImage 포장 없음. 내부 프로그램 기본 방법이에요.".into(),
            DEB_INSTALL_DESKTOP.into(),
            String::new(),
            "",
        );
    }

    // 1) BuildTest way (detect -> build -> run test / beta deploy).
    if web {
        if has("deploy.sh") {
            push(
                "BuildTest",
                "BuildTest 방식 — 베타 배포".into(),
                "PC에서 누르면 NFS 큐로 서버에 보내 서버가 deploy.sh beta를 실행해요. PC에서는 실행 안 해요. 베타 먼저 확인하는 순서예요.".into(),
                BUILDTEST_WEB.into(),
                String::new(),
                "",
            );
        }
    } else if has("build-appimage.sh") || has("Cargo.toml") {
        push(
            "BuildTest",
            "BuildTest 방식 — 빌드 후 실행 테스트".into(),
            "감지→Ubuntu 빠른 빌드(.deb만, AppImage 포장 없음)→.deb 안 실행 파일로 실행 테스트. AppImage는 최종 배포 때만 만들어요.".into(),
            BUILDTEST_DESKTOP.into(),
            String::new(),
            "",
        );
    }

    // 2) deploy.sh beta / main.
    if let Some(deploy) = shallow("deploy.sh") {
        let dir = dir_of(&deploy);
        push(
            "배포",
            "서버 베타 배포 (PC에서 요청)".into(),
            "NFS 큐로 서버에 zip을 보내 서버가 deploy.sh beta를 실행해요. SSH 키·비밀번호·토큰 없음. 먼저 확인하는 용도예요.".into(),
            "chmod +x deploy.sh && ./deploy.sh beta".into(),
            dir.clone(),
            "",
        );
        push(
            "배포",
            "서버 메인 배포 (PC에서 요청)".into(),
            "NFS 큐로 서버에 zip을 보내 서버가 deploy.sh main을 실행해요. 베타에서 확인한 뒤에만 눌러주세요.".into(),
            "chmod +x deploy.sh && ./deploy.sh".into(),
            dir,
            "main",
        );
    }

    // 3) Every .sh script in the zip (deploy.sh handled above).
    let mut scripts: Vec<&String> = files
        .iter()
        .filter(|e| e.ends_with(".sh") && base_of(e) != "deploy.sh" && depth(e) <= 3)
        .cloned()
        .collect();
    scripts.sort_by_key(|e| (depth(e), (*e).clone()));
    for script in scripts {
        let base = base_of(script).to_string();
        let dir = dir_of(script);
        let desc = match base.as_str() {
            "build-appimage.sh" => {
                "최종 배포용 AppImage를 빌드해요. 베타·메인은 Ubuntu .deb 빠른 빌드를 써요."
            }
            "build-fast.sh" => "빠른 빌드 스크립트예요. 결과는 빌드 폴더 안에 생겨요.",
            "install-appimage.sh" => "빌드된 AppImage를 설치해요.",
            _ => "zip 안에 있는 스크립트를 그대로 실행해요.",
        };
        push(
            "스크립트",
            format!("./{base}"),
            desc.into(),
            format!(
                "chmod +x {} && {}",
                shell_quote(&base),
                shell_quote(&format!("./{base}"))
            ),
            dir.clone(),
            "",
        );
        if base == "build-appimage.sh" {
            push(
                "스크립트",
                "./build-appimage.sh --install".into(),
                "최종 배포용 AppImage를 빌드하고 설치까지 해요. 베타·메인 단계에서는 안 써요.".into(),
                "chmod +x build-appimage.sh && ./build-appimage.sh --install".into(),
                dir.clone(),
                "",
            );
            if readme.contains("--install-deps") {
                push(
                    "스크립트",
                    "./build-appimage.sh --install-deps --install".into(),
                    "의존성을 설치하고 AppImage를 빌드·설치해요. 처음 빌드할 때 써요.".into(),
                    "chmod +x build-appimage.sh && ./build-appimage.sh --install-deps --install"
                        .into(),
                    dir,
                    "",
                );
            }
        }
    }

    // 4) Cargo manifests: build / release / run / test.
    let mut manifests: Vec<&String> = files
        .iter()
        .filter(|e| base_of(e) == "Cargo.toml" && depth(e) <= 3)
        .cloned()
        .collect();
    manifests.sort_by_key(|e| (depth(e), (*e).clone()));
    for manifest in manifests {
        let dir = dir_of(manifest);
        let where_ = if dir.is_empty() {
            "루트".to_string()
        } else {
            dir.clone()
        };
        for (cmd, desc) in [
            (
                "cargo build",
                "디버그 빌드예요. 결과는 target/debug 안에 생겨요.",
            ),
            (
                "cargo build --release",
                "릴리스 빌드예요. 결과는 target/release 안에 생겨요.",
            ),
            ("cargo run", "빌드하고 바로 실행해요."),
            ("cargo run --release", "릴리스로 빌드하고 바로 실행해요."),
            (
                "cargo test",
                "테스트만 돌려요. 결과는 알림창 로그로 나와요.",
            ),
        ] {
            push(
                "Cargo",
                format!("{cmd}  ({where_})"),
                desc.into(),
                cmd.into(),
                dir.clone(),
                "",
            );
        }
    }

    // 5) package.json scripts / Makefile targets / docker compose / main.py.
    if !package_json.is_empty() {
        let runner = if has("pnpm-lock.yaml") {
            "pnpm"
        } else if has("yarn.lock") {
            "yarn"
        } else {
            "npm run"
        };
        for key in package_scripts(package_json) {
            push(
                "기타",
                format!("{runner} {key}"),
                "package.json에 적힌 스크립트를 실행해요.".into(),
                format!("{runner} {}", shell_quote(&key)),
                package_dir.into(),
                "",
            );
        }
    }
    if !makefile.is_empty() {
        for target in make_targets(makefile) {
            push(
                "기타",
                format!("make {target}"),
                "Makefile에 적힌 대상을 실행해요.".into(),
                format!("make {target}"),
                makefile_dir.into(),
                "",
            );
        }
    }
    for compose in [
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
    ] {
        if let Some(f) = shallow(compose) {
            push(
                "기타",
                "docker compose up --build".into(),
                "Docker 이미지를 빌드하고 컨테이너를 띄워요.".into(),
                "docker compose up --build".into(),
                dir_of(&f),
                "",
            );
            break;
        }
    }
    if let Some(main) = shallow("main.py") {
        push(
            "기타",
            "python3 main.py".into(),
            "파이썬 메인 파일을 실행해요.".into(),
            "python3 main.py".into(),
            dir_of(&main),
            "",
        );
    }

    // 6) AppImage / executable binaries inside the zip.
    for e in &files {
        if e.to_lowercase().ends_with(".appimage") {
            let base = base_of(e).to_string();
            push(
                "실행 파일",
                format!("AppImage 실행: {base}"),
                "zip 안에 들어 있는 AppImage를 바로 실행해요.".into(),
                format!(
                    "chmod +x {} && {}",
                    shell_quote(&base),
                    shell_quote(&format!("./{base}"))
                ),
                dir_of(e),
                "",
            );
        }
    }
    for e in executables {
        let base = base_of(e);
        if e.ends_with('/')
            || e.ends_with(".sh")
            || e.to_lowercase().ends_with(".appimage")
            || depth(e) > 2
            || base.contains('.')
        {
            continue;
        }
        push(
            "실행 파일",
            format!("바이너리 실행: {base}"),
            "zip 안에 들어 있는 실행 파일을 바로 실행해요.".into(),
            format!(
                "chmod +x {} && {}",
                shell_quote(base),
                shell_quote(&format!("./{base}"))
            ),
            dir_of(e),
            "",
        );
    }

    // 7) Commands written in the README (not already listed).
    for cmd in readme_commands(readme) {
        push(
            "README",
            format!("README: {cmd}"),
            "README에 적힌 빌드/실행 명령을 그대로 실행해요.".into(),
            cmd.clone(),
            readme_dir.into(),
            if matches!(
                cmd.trim(),
                "./deploy.sh" | "bash deploy.sh" | "sh deploy.sh"
            ) {
                "main"
            } else {
                ""
            },
        );
    }

    out
}

// ---------- v3: new-version detection ----------

/// A zip whose version is newer than the app's recorded latest.
/// Criterion (shown in the UI): detected zip version > recorded latest.
/// Old/discarded zips never count; a dismissed alarm stays quiet until
/// an even newer zip appears.
/// Newer-than-latest version for the 버전업 list (alarm dismissal does
/// not remove it). Discarded/blocked history versions never count.
pub fn zip_upgraded_version(app: &AppEntry, zip_name: &str) -> Option<String> {
    if zip_history_blocked(app, zip_name) {
        return None;
    }
    let (_, n) = parse_zip_name(zip_name)?;
    // v10: numeric compare against any latest shape (v9, 0.9.0, v0.9.0);
    // v10 > v9. A version already recorded as a version-up also counts,
    // even after `latest` moved up to it.
    let latest = delivery_version(&app.latest)?;
    if n > latest || delivery_version(&app.versionup_version) == Some(n) {
        return Some(format!("v{n}"));
    }
    None
}

pub fn zip_new_version(app: &AppEntry, zip_name: &str) -> Option<String> {
    let upgraded = zip_upgraded_version(app, zip_name)?;
    let n = delivery_version(&upgraded)?;
    if let Some(seen) = delivery_version(&app.alarm_seen_version) {
        if n <= seen {
            return None;
        }
    }
    Some(upgraded)
}

// ---------- v5: OneMoreApp upload (manual click only) ----------

/// Join the configured OneMoreApp base URL and import path, validating
/// both. No token/password: this is Bufflo's own server on his LAN.
pub fn onemoreapp_endpoint(base: &str, path: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://"))
        || base
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        return Err(
            "OneMoreApp 주소는 http:// 또는 https://로 시작해야 해요. 설정을 확인해주세요.".into(),
        );
    }
    let path = path.trim();
    if !path.starts_with('/')
        || path
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
        || path.contains("..")
    {
        return Err("OneMoreApp 경로는 /api/studio/import 처럼 /로 시작해야 해요.".into());
    }
    Ok(format!("{base}{path}"))
}

/// Build the JSON payload sent to OneMoreApp: the whole StudioData, or
/// just one app when `app_id` is non-empty. Same shape as data.json, so
/// the receiving side can merge apps/version history and keep its own
/// publish state. Returns (json, app_count, version_count).
pub fn onemoreapp_payload(
    data: &StudioData,
    app_id: &str,
) -> Result<(String, usize, usize), String> {
    let mut out = data.clone();
    if !app_id.is_empty() {
        out.apps.retain(|a| a.id == app_id);
        if out.apps.is_empty() {
            return Err(format!("앱을 찾을 수 없어요: {app_id}"));
        }
    }
    // v60: OneMoreApp 관리자에서 OMA- 앱이 옛 Bufflo 이름/옛 버전으로
    // 보이지 않게 보내는 복사본만 정규화한다(Studio DB 원본은 그대로).
    // "OMA 이름"(공백) -> "OMA-이름", latest는 버전 기록 중 가장 큰 값.
    for a in out.apps.iter_mut() {
        let name = a.name.trim().to_string();
        if let Some(rest) = name.strip_prefix("OMA ") {
            a.name = format!("OMA-{}", rest.trim());
        }
        // 상태가 "최신"인 기록만 본다(옛 v10 기록이 진짜 v6를 덮지 않게).
        let top = a
            .versions
            .iter()
            .filter(|v| v.status == "최신" && !v.blocked)
            .max_by(|x, y| compare_versions(&x.version, &y.version))
            .map(|v| v.version.clone());
        if let Some(top) = top {
            if compare_versions(&top, &a.latest) == std::cmp::Ordering::Greater {
                a.latest = top;
            }
        }
    }
    let versions: usize = out.apps.iter().map(|a| a.versions.len()).sum();
    let apps = out.apps.len();
    let json = serde_json::to_string(&out).map_err(|e| e.to_string())?;
    Ok((json, apps, versions))
}

// ---------- v6: zip 안 studio json 자동 인식 ----------
//
// 규칙 (Bufflo 2026-12-22): 앱별 json은 zip 파일 안에 넣어서 주고,
// Studio가 zip 감지 때 인식해서 저장한다. 앞으로 모든 앱 zip에
// `<앱>-studio.json` (또는 `studio.json`)을 포함한다. 내용은 data.json과
// 같은 모양: {"apps":[AppEntry, ...]} (앱 1개짜리 객체도 허용).

/// zip 항목이 studio json인가: `studio.json` 또는 `*-studio.json`.
/// v10: 대소문자와 언더스코어 변형도 인식해요
/// (`BuffloExplorer-Studio.JSON`, `buffloexplorer_studio.json`).
/// v9는 소문자 정확 일치만 봐서 이런 zip은 새 앱 인식이 안 됐어요.
pub fn is_studio_json_entry(entry: &str) -> bool {
    let base = entry
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(entry)
        .to_lowercase();
    base == "studio.json" || base.ends_with("-studio.json") || base.ends_with("_studio.json")
}

/// One app recognized from a studio json, for the 알림창 report.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct StudioImportReport {
    pub app_id: String,
    pub app_name: String,
    /// True when this app was not in Studio yet and got added.
    pub added_app: bool,
    /// Version entries carried by the json for this app.
    pub versions_total: usize,
    pub versions_added: usize,
    pub versions_updated: usize,
    /// False when re-scanning the same zip changed nothing (idempotent),
    /// so the UI does not re-save or re-log every scan.
    pub changed: bool,
}

#[derive(Deserialize)]
struct StudioImportFile {
    apps: Vec<AppEntry>,
}

/// Parse a studio json text: {"apps":[...]} or a single app object.
pub fn parse_studio_json(text: &str) -> Result<Vec<AppEntry>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("studio json이 비어 있어요".into());
    }
    if let Ok(f) = serde_json::from_str::<StudioImportFile>(text) {
        if f.apps.len() > 500 {
            return Err(format!("studio json 앱이 너무 많아요: {}개", f.apps.len()));
        }
        return Ok(f.apps);
    }
    if let Ok(a) = serde_json::from_str::<AppEntry>(text) {
        if !a.id.trim().is_empty() || !a.name.trim().is_empty() {
            return Ok(vec![a]);
        }
    }
    Err("studio json 모양을 읽을 수 없어요 (apps 목록 형식이어야 해요)".into())
}

fn sanitize_imported(mut a: AppEntry) -> Option<AppEntry> {
    a.id = a.id.trim().to_string();
    if a.id.is_empty() {
        a.id = a.zip_prefix.trim().to_string();
        if a.id.is_empty() {
            a.id = a
                .name
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
        }
    }
    if a.id.is_empty() {
        return None;
    }
    if a.name.trim().is_empty() {
        a.name = a.id.clone();
    }
    if !matches!(a.kind.as_str(), "desktop" | "web" | "site") {
        a.kind = "desktop".into();
    }
    if a.zip_prefix.trim().is_empty() {
        a.zip_prefix = a.id.clone();
    }
    // Dedupe versions inside the import, keep the first record.
    let mut seen = std::collections::HashSet::new();
    a.versions
        .retain(|v| !v.version.trim().is_empty() && seen.insert(v.version.clone()));
    if a.latest.trim().is_empty() {
        a.latest = a
            .versions
            .iter()
            .filter(|v| v.status != "폐기" && v.status != "거부됨")
            .max_by(|x, y| compare_versions(&x.version, &y.version))
            .map(|v| v.version.clone())
            .unwrap_or_default();
    }
    if !a.latest.trim().is_empty() && !a.versions.iter().any(|v| v.version == a.latest) {
        a.versions.push(VersionEntry {
            version: a.latest.clone(),
            status: "최신".into(),
            ..Default::default()
        });
    }
    // A zip-carried record must not carry the user's local UI state.
    a.last_run_method = String::new();
    a.alarm_seen_version = String::new();
    a.detected_version = String::new();
    a.versionup_version = String::new();
    Some(a)
}

/// Exactly the entry matching `latest` is current; a stale "최신" left
/// behind by a merge is demoted (never resurrects a discarded entry).
fn normalize_latest(a: &mut AppEntry) {
    for v in &mut a.versions {
        if v.version == a.latest && v.status != "폐기" && v.status != "거부됨" {
            v.status = "최신".into();
            v.blocked = false;
        } else if v.status == "최신" {
            v.status = if a.kind == "web" {
                "배포 금지"
            } else {
                "빌드 금지"
            }
            .into();
            v.blocked = true;
        }
    }
    sort_versions_desc(&mut a.versions);
}

/// Merge apps recognized from studio json(s) into the Studio app list.
/// - A new app is added as-is.
/// - An existing app (same id, else same zip_prefix) keeps Bufflo's own
///   edits: design/features/memo/links/github/site/name/kind and the
///   per-version memo are never overwritten; empty fields are filled
///   from the json. last_run_method / alarm_seen_version stay local.
/// - Version history is merged: missing versions are added, a duplicate
///   version takes date/note/status/blocked from the json (memo kept),
///   unless the json is older than the recorded latest (an old zip must
///   not rewrite newer records).
/// - `latest` only ever moves forward.
pub fn merge_studio_apps(
    apps: &mut Vec<AppEntry>,
    imported: Vec<AppEntry>,
) -> Vec<StudioImportReport> {
    let mut reports = Vec::new();
    for raw in imported {
        let Some(imp) = sanitize_imported(raw) else {
            continue;
        };
        let versions_total = imp.versions.len();
        // v10: normalized matching (case/hyphen/underscore/bufflo-prefix
        // variants connect to the existing app instead of duplicating
        // it). An ambiguous match falls through to adding, but the scan
        // recognition reports it; here the exact id still wins first.
        // v48: exact zip_prefix wins first (omazip filename app vs
        // bufflozip json id tied on score and split into two entries),
        // then exact id, then the scored match.
        let imp_prefix = normalize_name(&imp.zip_prefix);
        // v70: studio json app_no (or table number) decides identity
        // before any name/prefix matching.
        let imp_no = app_record_number(&imp);
        let pos = apps.iter().position(|a| imp_no > 0 && app_record_number(a) == imp_no)
            .or_else(|| apps
            .iter()
            .position(|a| !imp_prefix.is_empty() && normalize_name(&a.zip_prefix) == imp_prefix)
            .or_else(|| apps.iter().position(|a| a.id == imp.id))
            .or_else(|| {
                apps.iter().position(|a| {
                    normalize_name(&a.zip_prefix) == normalize_name(&imp.id)
                        || normalize_name(&a.id) == imp_prefix
                })
            })
            .or_else(|| match match_app(apps, &[&imp.id, &imp.zip_prefix, &imp.name]) {
                AppMatch::Found(i) => Some(i),
                _ => None,
            }));
        match pos {
            None => {
                let mut a = imp;
                if a.app_no == 0 { a.app_no = imp_no; }
                // Local alarm state: a genuinely new app is unconfirmed
                // even if its studio json says otherwise.
                a.new_app_seen = false;
                a.detected_version = a.latest.clone();
                normalize_latest(&mut a);
                reports.push(StudioImportReport {
                    app_id: a.id.clone(),
                    app_name: a.name.clone(),
                    added_app: true,
                    versions_total,
                    versions_added: versions_total,
                    versions_updated: 0,
                    changed: true,
                });
                apps.push(a);
            }
            Some(i) => {
                let before = apps[i].clone();
                let a = &mut apps[i];
                if a.app_no == 0 && imp_no > 0 { a.app_no = imp_no; }
                // Fill only empty fields; Bufflo's edits win.
                if a.design.trim().is_empty() {
                    a.design = imp.design.clone();
                }
                if a.features.is_empty() {
                    a.features = imp.features.clone();
                }
                if a.memo.trim().is_empty() {
                    a.memo = imp.memo.clone();
                }
                if a.links.is_empty() {
                    a.links = imp.links.clone();
                }
                if a.github.trim().is_empty() {
                    a.github = imp.github.clone();
                }
                if a.site.trim().is_empty() {
                    a.site = imp.site.clone();
                }
                if a.zip_prefix.trim().is_empty() {
                    a.zip_prefix = imp.zip_prefix.clone();
                }
                // v48: OMA- rename migration. When the imported record
                // is current and carries the new OMA- name/prefix, the
                // entry follows it (name, zip_prefix, id=zip_prefix)
                // instead of keeping the Bufflo name with an oma zip
                // it could no longer find. History keys stay visible
                // through the UI bufflo<->oma alias lookup.
                let imp_is_oma = imp_prefix.starts_with("oma")
                    && imp.name.trim_start().to_lowercase().starts_with("oma");
                if imp_is_oma
                    && compare_versions(&imp.latest, &a.latest)
                        != std::cmp::Ordering::Less
                {
                    a.name = imp.name.clone();
                    a.zip_prefix = imp.zip_prefix.clone();
                    a.id = imp.zip_prefix.trim().to_string();
                    if !imp.github.trim().is_empty() {
                        a.github = imp.github.clone();
                    }
                } else if a.app_no > 0 {
                    // v70: numbered app keeps its table name; a renamed
                    // studio json must not rename it back.
                    if let Some(e) = app_number_entry(a.app_no) {
                        a.name = e.name.to_string();
                    }
                } else if normalize_name(&a.name) == normalize_name(&a.id)
                    && !imp.name.trim().is_empty()
                {
                    // Filename-created entry (name == base): take the
                    // real display name from the studio json.
                    a.name = imp.name.clone();
                }
                let import_is_current =
                    compare_versions(&imp.latest, &a.latest) != std::cmp::Ordering::Less;
                let mut added = 0usize;
                let mut updated = 0usize;
                for iv in &imp.versions {
                    match a.versions.iter_mut().find(|v| v.version == iv.version) {
                        Some(v) => {
                            if import_is_current {
                                let memo = if v.memo.trim().is_empty() {
                                    iv.memo.clone()
                                } else {
                                    v.memo.clone()
                                };
                                let mut next = iv.clone();
                                next.memo = memo;
                                if *v != next {
                                    *v = next;
                                    updated += 1;
                                }
                            }
                        }
                        None => {
                            a.versions.push(iv.clone());
                            added += 1;
                        }
                    }
                }
                if compare_versions(&imp.latest, &a.latest) == std::cmp::Ordering::Greater {
                    a.latest = imp.latest.clone();
                    // v10: remember this arrived as a version-up, so the
                    // alarm/버전업 list survives `latest` moving up.
                    a.versionup_version = imp.latest.clone();
                    if compare_versions(&imp.latest, &a.detected_version)
                        == std::cmp::Ordering::Greater
                    {
                        a.detected_version = imp.latest.clone();
                    }
                }
                normalize_latest(a);
                let changed = *a != before;
                reports.push(StudioImportReport {
                    app_id: a.id.clone(),
                    app_name: a.name.clone(),
                    added_app: false,
                    versions_total,
                    versions_added: added,
                    versions_updated: updated,
                    changed,
                });
            }
        }
    }
    dedupe_apps(apps);
    reports
}

/// Parse and merge several studio json texts (one per zip). A broken json
/// is reported in the error list and does not stop the others.
pub fn merge_studio_json_texts(
    apps: &mut Vec<AppEntry>,
    texts: &[String],
) -> (Vec<StudioImportReport>, Vec<String>) {
    let mut reports = Vec::new();
    let mut errors = Vec::new();
    for t in texts {
        match parse_studio_json(t) {
            Ok(list) => reports.extend(merge_studio_apps(apps, list)),
            Err(e) => errors.push(e),
        }
    }
    (reports, errors)
}

// ---------- v10: scan recognition (filename + studio json) ----------
//
// v9 recognition had three silent holes, which is why new apps and
// version-ups only sometimes showed:
//  1. A new app was created ONLY from a studio json inside the zip.
//     A zip without one (or with a differently-cased json name) was
//     ignored completely, with no message.
//  2. Existing-app matching compared zip_prefix character-for-
//     character, so "buffsw-...zip" never matched prefix "buffsw-web"
//     and "Bufflo-Explorer" never matched "buffloexplorer".
//  3. When a studio json DID merge, it moved `latest` up to the new
//     version, and the 버전업 list (zip version > latest) immediately
//     emptied again. Only apps whose json did not move latest (e.g.
//     BuildTest) stayed visible as version-ups.
// v10: every zip is judged by filename AND studio json, names are
// normalized before matching, an unmatched zip becomes a new app at
// once, version-ups are recorded in `versionup_version`, and every
// failure is listed with its reason.

/// Cache identity of one zip inspection. The cache is only reused when
/// path, size AND mtime all match, so a replaced/new zip is always
/// re-inspected; the manual 다시 스캔 button also bypasses it entirely.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ZipCacheKey {
    pub path: String,
    pub size: u64,
    pub mtime_nanos: u128,
}
pub fn zip_cache_key(path: &str, size: u64, mtime_nanos: u128) -> ZipCacheKey {
    ZipCacheKey {
        path: path.to_string(),
        size,
        mtime_nanos,
    }
}
pub fn zip_cache_fresh(key: &ZipCacheKey, path: &str, size: u64, mtime_nanos: u128) -> bool {
    key.path == path && key.size == size && key.mtime_nanos == mtime_nanos
}

/// Directories the scan must not descend into: the old-version backup
/// folder and whole-folder backups, so backed-up zips are never
/// re-recognized as new apps / version-ups.
pub fn is_backup_dir_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "backup"
        || n == "backups"
        || n == ".backup"
        || n.starts_with("backup-")
        || n.starts_with("backup_")
        || n.contains("-백업-")
        || n.ends_with("-백업")
}

/// One scanned zip handed to recognition.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ZipScanInput {
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub modified_ms: u64,
    /// Raw studio json texts found inside (usually 0 or 1).
    #[serde(default)]
    pub studio_texts: Vec<String>,
    /// Non-empty when the zip could not be opened/listed.
    #[serde(default)]
    pub inspect_error: String,
    /// v41: inner app zip names when this zip is a bundle
    /// (e.g. 분리본-5개-261223.zip containing omaminiplayer-...-v1.zip).
    /// A bundle is a recognized container, not a recognition failure;
    /// the caller also sends each inner zip as its own input.
    #[serde(default)]
    pub inner_zips: Vec<String>,
    /// v45: "release" | "internal" | "" (which folder it was scanned in).
    #[serde(default)]
    pub source: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ZipFailure {
    pub name: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RecognizedZip {
    pub name: String,
    pub app_id: String,
    pub app_name: String,
    pub version_label: String,
    pub added_app: bool,
    pub upgraded: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ScanRecognition {
    pub scanned: usize,
    pub recognized: usize,
    pub new_apps: usize,
    pub upgraded_apps: usize,
    pub failed: usize,
    pub recognized_zips: Vec<RecognizedZip>,
    pub new_app_ids: Vec<String>,
    pub upgraded: Vec<RecognizedZip>,
    pub failures: Vec<ZipFailure>,
    pub reports: Vec<StudioImportReport>,
    pub changed: bool,
}

fn unique_app_id(apps: &[AppEntry], base: &str) -> String {
    let stem = {
        let n = normalize_name(base);
        if n.is_empty() {
            "app".to_string()
        } else {
            n
        }
    };
    if !apps.iter().any(|a| a.id == stem) {
        return stem;
    }
    for i in 2..1000 {
        let cand = format!("{stem}{i}");
        if !apps.iter().any(|a| a.id == cand) {
            return cand;
        }
    }
    stem
}

/// Recognize one full scan deterministically. Inputs are processed in
/// a fixed order (app base, version ascending, filename), so the same
/// folder always produces the same result regardless of directory
/// listing order. Filename recognition always applies immediately
/// (new app added, version-up recorded); studio json merging applies
/// when `apply_studio_json` is set (the auto-save setting), otherwise
/// the caller previews it separately. Nothing is built or deployed.
pub fn recognize_scan(
    apps: &mut Vec<AppEntry>,
    inputs: &[ZipScanInput],
    apply_studio_json: bool,
) -> ScanRecognition {
    // v48: collapse duplicates saved by older versions before
    // matching, so a detected zip lands on the one canonical entry.
    let snapshot = apps.clone();
    dedupe_apps(apps);
    let mut out = ScanRecognition {
        scanned: inputs.len(),
        ..Default::default()
    };
    // Deterministic order: parseable zips by (normalized base, version,
    // name) so older versions merge before newer ones; the rest by name.
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    order.sort_by(|&x, &y| {
        let px = parse_zip_filename(&inputs[x].name);
        let py = parse_zip_filename(&inputs[y].name);
        match (px, py) {
            (Some(a), Some(b)) => normalize_name(&a.base)
                .cmp(&normalize_name(&b.base))
                .then(a.version.cmp(&b.version))
                .then(inputs[x].name.cmp(&inputs[y].name)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => inputs[x].name.cmp(&inputs[y].name),
        }
    });

    let mut upgraded_ids: Vec<String> = Vec::new();
    for &i in &order {
        let input = &inputs[i];
        if !input.inspect_error.trim().is_empty() {
            out.failures.push(ZipFailure {
                name: input.name.clone(),
                reason: format!("zip 손상/읽을 수 없음: {}", input.inspect_error.trim()),
            });
        }
        let Some(parsed) = parse_zip_filename(&input.name) else {
            // v41: a bundle zip (분리본-5개-261223.zip 등) has no version
            // in its own name and no studio json at the top level, but
            // the app zips inside it are the real deliveries. It is a
            // recognized container, never a failure; each inner zip is
            // recognized as its own input by the caller.
            if !input.inner_zips.is_empty() {
                out.recognized_zips.push(RecognizedZip {
                    name: input.name.clone(),
                    app_id: String::new(),
                    app_name: format!("묶음 zip · 안의 앱 {}개", input.inner_zips.len()),
                    version_label: String::new(),
                    added_app: false,
                    upgraded: false,
                });
                continue;
            }
            // A studio json identifies this zip even when the filename
            // carries no version: recognize it under the json identity
            // (exact id + latest), whatever the filename looks like.
            let studio_app = input.studio_texts.iter().find_map(|t| {
                parse_studio_json(t).ok().and_then(|mut v| {
                    if v.is_empty() { None } else { Some(v.remove(0)) }
                })
            });
            match studio_app {
                Some(imp) if !imp.id.trim().is_empty() => {
                    let exists = apps.iter().any(|a| a.id == imp.id);
                    out.recognized_zips.push(RecognizedZip {
                        name: input.name.clone(),
                        app_id: imp.id.clone(),
                        app_name: if imp.name.trim().is_empty() { imp.id.clone() } else { imp.name.clone() },
                        version_label: imp.latest.clone(),
                        added_app: !exists,
                        upgraded: false,
                    });
                }
                _ if input.studio_texts.is_empty() => {
                    out.failures.push(ZipFailure {
                        name: input.name.clone(),
                        reason: "파일명 패턴 불일치 (예: 이름-YYMMDD-v10.zip)이고 zip 안에 studio json도 없어요. 묶음 zip이면 안의 개별 zip이 인식돼요"
                            .into(),
                    });
                }
                _ => {}
            }
            continue;
        };
        // v70: number first — filename token, studio json app_no,
        // then table alias for old zips. Name matching is fallback.
        let zip_no = if parsed.app_no > 0 { parsed.app_no } else {
            input.studio_texts.iter().find_map(|t| {
                parse_studio_json(t).ok().and_then(|v| {
                    v.iter().map(|imp| app_record_number(imp)).find(|n| *n > 0)
                })
            }).unwrap_or_else(|| app_number_for_alias(&parsed.base).unwrap_or(0))
        };
        let by_number = if zip_no > 0 {
            apps.iter().position(|a| app_record_number(a) == zip_no)
        } else { None };
        let (app_idx, added_app) = match by_number {
            Some(idx) => (idx, false),
            None if zip_no > 0 => {
                // Known number, no record yet: create the canonical app
                // from the table instead of a filename-shaped duplicate.
                let e = app_number_entry(zip_no).unwrap();
                apps.push(AppEntry {
                    id: e.id.to_string(),
                    name: e.name.to_string(),
                    kind: if zip_no >= 201 { "web".into() } else { "desktop".into() },
                    latest: parsed.version_label.clone(),
                    zip_prefix: e.id.to_string(),
                    detected_version: parsed.version_label.clone(),
                    app_no: zip_no,
                    source: if zip_no <= 45 { "release".into() } else { "internal".into() },
                    versions: vec![VersionEntry {
                        version: parsed.version_label.clone(),
                        note: format!("번호 {:03}로 자동 인식", zip_no),
                        status: "최신".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
                out.new_app_ids.push(e.id.to_string());
                (apps.len() - 1, true)
            }
            None => match match_app(apps, &[&parsed.base]) {
            AppMatch::Found(idx) => (idx, false),
            AppMatch::Ambiguous(names) => {
                // v41: an exact studio-json id inside the zip decides
                // the identity even when the filename alone is ambiguous
                // (e.g. a separated OMA app vs an older Bufflo app).
                let exact = input.studio_texts.iter().find_map(|t| {
                    parse_studio_json(t).ok().and_then(|v| {
                        v.into_iter().find_map(|imp| {
                            apps.iter().position(|a| a.id == imp.id)
                        })
                    })
                });
                match exact {
                    Some(idx) => (idx, false),
                    None => {
                        out.failures.push(ZipFailure {
                            name: input.name.clone(),
                            reason: format!(
                                "같은 이름의 앱이 여러 개라 연결 못 했어요: {}",
                                names.join(", ")
                            ),
                        });
                        continue;
                    }
                }
            }
            AppMatch::None => {
                // No studio json needed: the filename alone creates the
                // app right away (highlighted + alarmed by the UI).
                let id = unique_app_id(apps, &parsed.base);
                apps.push(AppEntry {
                    id: id.clone(),
                    name: parsed.base.clone(),
                    kind: if is_web_zip(&input.name) {
                        "web".into()
                    } else {
                        "desktop".into()
                    },
                    latest: parsed.version_label.clone(),
                    zip_prefix: parsed.base.clone(),
                    design: if input.studio_texts.is_empty() {
                        "zip 파일명으로 자동 인식됐어요 (studio json 없음)".into()
                    } else {
                        String::new()
                    },
                    detected_version: parsed.version_label.clone(),
                    versions: vec![VersionEntry {
                        version: parsed.version_label.clone(),
                        note: "zip 감지로 자동 인식".into(),
                        status: "최신".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
                out.new_app_ids.push(id);
                (apps.len() - 1, true)
            }
            }
        };
        if zip_no > 0 && apps[app_idx].app_no == 0 {
            apps[app_idx].app_no = zip_no;
        }
        let mut upgraded = false;
        {
            let a = &mut apps[app_idx];
            if !input.source.is_empty() {
                a.source = input.source.clone();
            }
            let blocked_history = zip_history_blocked(a, &input.name);
            if !blocked_history
                && compare_versions(&parsed.version_label, &a.detected_version)
                    == std::cmp::Ordering::Greater
            {
                a.detected_version = parsed.version_label.clone();
            }
            let latest_num = delivery_version(&a.latest).unwrap_or(0);
            if !added_app && !blocked_history && parsed.version > latest_num {
                // Version-up: record it, move latest, demote the old
                // latest entry. `versionup_version` keeps the alarm /
                // 버전업 list alive after latest moves.
                upgraded = true;
                for v in &mut a.versions {
                    if v.status == "최신" {
                        v.status = if a.kind == "web" {
                            "배포 금지".into()
                        } else {
                            "빌드 금지".into()
                        };
                        v.blocked = true;
                    }
                }
                if let Some(v) = a.versions.iter_mut().find(|v| {
                    delivery_version(&v.version) == Some(parsed.version) && !v.version.contains('~')
                }) {
                    v.status = "최신".into();
                    v.blocked = false;
                    if v.note.trim().is_empty() {
                        v.note = "zip 감지로 자동 인식".into();
                    }
                } else {
                    a.versions.push(VersionEntry {
                        version: parsed.version_label.clone(),
                        note: "zip 감지로 자동 인식".into(),
                        status: "최신".into(),
                        ..Default::default()
                    });
                }
                a.latest = parsed.version_label.clone();
                a.versionup_version = parsed.version_label.clone();
                sort_versions_desc(&mut a.versions);
            }
        }
        let a = &apps[app_idx];
        let rec = RecognizedZip {
            name: input.name.clone(),
            app_id: a.id.clone(),
            app_name: a.name.clone(),
            version_label: parsed.version_label.clone(),
            added_app,
            upgraded,
        };
        if upgraded && !upgraded_ids.contains(&rec.app_id) {
            upgraded_ids.push(rec.app_id.clone());
            out.upgraded.push(rec.clone());
        }
        out.recognized_zips.push(rec);
    }
    out.recognized = out.recognized_zips.len();
    out.new_apps = out.new_app_ids.len();

    // Studio json pass, oldest zip first (same deterministic order),
    // identical texts merged once. A broken json is a listed failure
    // for that zip and does not stop the others.
    let mut seen_texts: Vec<&str> = Vec::new();
    for &i in &order {
        let input = &inputs[i];
        for text in &input.studio_texts {
            if text.trim().is_empty() {
                out.failures.push(ZipFailure {
                    name: input.name.clone(),
                    reason: "studio json이 비어 있어요".into(),
                });
                continue;
            }
            if seen_texts.contains(&text.as_str()) {
                continue;
            }
            seen_texts.push(text.as_str());
            match parse_studio_json(text) {
                Ok(list) => {
                    if apply_studio_json {
                        let before_ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
                        let reports = merge_studio_apps(apps, list);
                        for r in &reports {
                            if r.added_app
                                && !before_ids.contains(&r.app_id)
                                && !out.new_app_ids.contains(&r.app_id)
                            {
                                out.new_app_ids.push(r.app_id.clone());
                            }
                            if r.changed && !r.added_app {
                                if let Some(a) = apps.iter().find(|a| a.id == r.app_id) {
                                    if !a.versionup_version.is_empty()
                                        && !upgraded_ids.contains(&a.id)
                                        && compare_versions(
                                            &a.versionup_version,
                                            &a.alarm_seen_version,
                                        ) == std::cmp::Ordering::Greater
                                    {
                                        upgraded_ids.push(a.id.clone());
                                        out.upgraded.push(RecognizedZip {
                                            name: input.name.clone(),
                                            app_id: a.id.clone(),
                                            app_name: a.name.clone(),
                                            version_label: a.versionup_version.clone(),
                                            added_app: false,
                                            upgraded: true,
                                        });
                                    }
                                }
                            }
                        }
                        out.reports.extend(reports);
                    }
                }
                Err(e) => out.failures.push(ZipFailure {
                    name: input.name.clone(),
                    reason: format!("studio json 파싱 실패: {e}"),
                }),
            }
        }
    }
    // v48: the studio-json pass may have added a second identity for
    // an app the filename pass already created; collapse again so the
    // tree never shows duplicates after a scan.
    dedupe_apps(apps);
    out.new_app_ids.retain(|id| apps.iter().any(|a| &a.id == id));
    out.new_apps = out.new_app_ids.len();
    out.upgraded_apps = out.upgraded.len();
    out.failed = out.failures.len();
    out.changed = *apps != snapshot;
    out
}

// ---------- v10: 옛 버전 정리 (최신만 남기고 백업 폴더로 이동) ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct CleanupItem {
    pub name: String,
    pub path: String,
    pub app_id: String,
    pub app_name: String,
    pub version_label: String,
    pub size: u64,
    /// Destination relative to the zip folder, e.g.
    /// "backup/BuffloExplorer/buffloexplorer-261221-v26.zip".
    pub dest_rel: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CleanupPlan {
    /// Latest zip per app: never moved.
    pub keep: Vec<CleanupItem>,
    /// Older zips to move into backup/<앱이름>/.
    pub move_items: Vec<CleanupItem>,
    /// Not touched, with the reason (unparseable, ambiguous, subfolder).
    pub skipped: Vec<ZipFailure>,
    pub move_bytes: u64,
    pub keep_bytes: u64,
}

fn sanitize_folder_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim().to_string();
    if trimmed.is_empty() {
        "app".into()
    } else {
        trimmed
    }
}

/// Plan the old-version cleanup from the scanned top-level zips.
/// Per app the highest version stays (ties: newest file, then name);
/// every older zip moves to backup/<앱이름>/. Unparseable or ambiguous
/// files are skipped, never moved. Pure planning: nothing moves here.
pub fn plan_old_zip_cleanup(apps: &[AppEntry], zips: &[ZipScanInput]) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    // (app index, version, modified_ms, name) -> input index
    let mut groups: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    let mut parsed_of: Vec<Option<ParsedZipName>> = Vec::with_capacity(zips.len());
    for (i, z) in zips.iter().enumerate() {
        let parsed = parse_zip_filename(&z.name);
        match &parsed {
            None => plan.skipped.push(ZipFailure {
                name: z.name.clone(),
                reason: "파일명에서 버전을 못 읽어 정리 대상에서 뺐어요".into(),
            }),
            // v65: app_for_zip으로 묶는다. 이름 변경 전 zip
            // (bufflozip-...-v29.zip)도 OMA-Zip 그룹에 들어가
            // 최신 v30은 남고 v29만 backup 이동 대상이 된다.
            // match_app만 쓰면 옛 이름 zip이 그룹에서 빠져
            // 정리도 안 되고 최신 판정도 흐려졌다.
            Some(p) => match app_for_zip(apps, &z.name)
                .and_then(|a| apps.iter().position(|x| x.id == a.id))
            {
                Some(idx) => groups.entry(idx).or_default().push(i),
                None => match match_app(apps, &[&p.base]) {
                    AppMatch::Ambiguous(names) => plan.skipped.push(ZipFailure {
                        name: z.name.clone(),
                        reason: format!("같은 이름의 앱이 여러 개라 뺐어요: {}", names.join(", ")),
                    }),
                    _ => plan.skipped.push(ZipFailure {
                        name: z.name.clone(),
                        reason: "연결된 앱이 없어 정리 대상에서 뺐어요".into(),
                    }),
                },
            },
        }
        parsed_of.push(parsed);
    }
    let mut app_idxs: Vec<usize> = groups.keys().cloned().collect();
    app_idxs.sort_by(|&x, &y| apps[x].name.cmp(&apps[y].name));
    for idx in app_idxs {
        let a = &apps[idx];
        let mut members = groups.remove(&idx).unwrap_or_default();
        // Newest first: version desc, modified desc, name asc.
        members.sort_by(|&x, &y| {
            let vx = parsed_of[x].as_ref().map(|p| p.version).unwrap_or(0);
            let vy = parsed_of[y].as_ref().map(|p| p.version).unwrap_or(0);
            vy.cmp(&vx)
                .then(zips[y].modified_ms.cmp(&zips[x].modified_ms))
                .then(zips[x].name.cmp(&zips[y].name))
        });
        for (rank, i) in members.into_iter().enumerate() {
            let z = &zips[i];
            let p = parsed_of[i].as_ref().unwrap();
            let item = CleanupItem {
                name: z.name.clone(),
                path: z.path.clone(),
                app_id: a.id.clone(),
                app_name: a.name.clone(),
                version_label: p.version_label.clone(),
                size: z.size,
                dest_rel: format!("backup/{}/{}", sanitize_folder_name(&a.name), z.name),
            };
            if rank == 0 {
                plan.keep_bytes += item.size;
                plan.keep.push(item);
            } else {
                plan.move_bytes += item.size;
                plan.move_items.push(item);
            }
        }
    }
    plan
}

// ---------- v44: 새로 시작 (옛 이름 정리) ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FreshStartItem {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub reason: String,
    /// Move destination relative to zip folder (move items only).
    pub dest_rel: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FreshStartPlan {
    pub keep: Vec<FreshStartItem>,
    pub move_items: Vec<FreshStartItem>,
    pub keep_bytes: u64,
    pub move_bytes: u64,
    pub backup_rel: String,
    pub rules: Vec<String>,
}

/// Bufflo internal / web packages: only the newest zip per prefix stays.
const FRESH_INTERNAL_PREFIXES: &[&str] = &[
    "bufflostudio", "buffloall", "bufflobox", "bufflosrvr", "bufflobuildtest",
    "bufflobuild", "treemap-server", "musenews-server", "apt-server",
    "buffsw-server", "onemoreapp-server", "ifonly", "forgejo",
];

fn fresh_internal_prefix(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    FRESH_INTERNAL_PREFIXES.iter().copied().find(|pre| {
        lower == format!("{pre}.zip")
            || lower.starts_with(&format!("{pre}-"))
            || lower.starts_with(&format!("{pre}_"))
    })
}

/// Keep rule for one zip name, ignoring internal-newest comparison.
/// Returns Some(reason) when the zip always stays.
/// v49: the exact real 2026-12-24 zips (진짜버전-목록-261224.md,
/// 45 apps). Same-date old rewrites (omasonic/omalms v3·v4,
/// omamp3/omadlna v4, omaminiplayer v2) are NOT real and move to
/// backup even though their numbers look newer.
const FRESH_REAL_261224: &[&str] = &[
    "omabookmark-261224-v10.zip",
    "omabrowser-261224-v18.zip",
    "omacapture-261224-v4.zip",
    "omaclip-261224-v3.zip",
    "omacommftp-261224-v13.zip",
    "omacommrclone-261224-v6.zip",
    "omacompare-261224-v3.zip",
    "omaconvert-261224-v2.zip",
    "omadbclean-261224-v4.zip",
    "omadlna-261224-v6.zip",
    "omadock-261224-v3.zip",
    "omadownloadmanager-261224-v9.zip",
    "omadupe-261224-v3.zip",
    "omaexplorer-261224-v30.zip",
    "omafastcopy-261224-v3.zip",
    "omagguf-261224-v5.zip",
    "omalms-261224-v6.zip",
    "omaminiinfo-261224-v4.zip",
    "omaminiplayer-261224-v3.zip",
    "omamp3-261224-v6.zip",
    "omanet-261224-v2.zip",
    "omanetdrive-261224-v2.zip",
    "omapad-261224-v2.zip",
    "omapdf-261224-v2.zip",
    "omarealsearch-261224-v7.zip",
    "omarenamer-261224-v3.zip",
    "omaresizer-261224-v3.zip",
    "omascp-261224-v2.zip",
    "omasitetester-261224-v17.zip",
    "omasonic-261224-v22.zip",
    "omastartup-261224-v3.zip",
    "omastickymemo-261224-v3.zip",
    "omasync-261224-v2.zip",
    "omasystem-261224-v7.zip",
    "omasysteminfo-261224-v2.zip",
    "omatag-261224-v3.zip",
    "omatorrent-261224-v2.zip",
    "omatree-261224-v14.zip",
    "omatreesize-261224-v3.zip",
    "omauninstaller-261224-v4.zip",
    "omavideo-261224-v3.zip",
    "omaview-261224-v5.zip",
    "omawallpaper-261224-v3.zip",
    "omawidget-261224-v2.zip",
    "omazip-261224-v30.zip",
];

fn fresh_always_keep(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    // Date segment like -261224- : newer than the rename day stays.
    let stem = lower.strip_suffix(".zip").unwrap_or(&lower);
    let date_num: Option<u32> = stem
        .split('-')
        .find(|seg| seg.len() == 6 && seg.chars().all(|c| c.is_ascii_digit()))
        .and_then(|seg| seg.parse().ok());
    if lower.starts_with("oma") {
        if FRESH_REAL_261224.contains(&lower.as_str()) {
            return Some("진짜 OMA- zip (2026-12-24 진짜 목록)".into());
        }
        if date_num.map(|d| d > 261224).unwrap_or(false) {
            return Some("새 이름 OMA- zip (2026-12-24 이후)".into());
        }
        return None;
    }
    let is_261224 = date_num == Some(261224);
    if is_261224
        && (name.contains("단계") || name.contains("차-") || name.contains("분리본")
            || name.contains("상태창") || name.contains("런칭")
            || name.contains("sonic기준"))
    {
        return Some("새 이름 묶음 zip (2026-12-24)".into());
    }
    if date_num.map(|d| d > 261224).unwrap_or(false)
        && (name.contains("단계") || name.contains("분리본") || name.contains("상태창"))
    {
        return Some("새 이름 묶음 zip (2026-12-24 이후)".into());
    }
    None
}

/// Plan the fresh-start cleanup. Pure planning: nothing moves here.
/// Keep: 2026-12-24 OMA- zips/bundles, and the newest zip of each
/// Bufflo internal/web prefix. Everything else at the top level moves
/// to backup/<stamp>-옛이름/. `stamp` is like "261224".
pub fn plan_fresh_start(zips: &[ZipScanInput], stamp: &str) -> FreshStartPlan {
    let backup_rel = format!("backup/{stamp}-옛이름");
    let mut plan = FreshStartPlan {
        backup_rel: backup_rel.clone(),
        rules: vec![
            "유지: 진짜 목록의 2026-12-24 OMA- zip 45개와 묶음 zip(1차·2차·단계·분리본·상태창·sonic기준). 같은 날짜 옛 재작성(Sonic/LMS v3·v4 등)은 이동".into(),
            "유지: Bufflo 내부용·웹 패키지는 종류마다 최신 zip 1개만 (Studio·ALL·Box·SRVR·BuildTest·서버 패키지 등)".into(),
            format!("이동: 그 밖의 옛 zip 전부 → {backup_rel}/ (삭제 아님)"),
            "Studio 앱/단계/게시 기록은 studio.db 백업 파일을 먼저 만든 뒤 비워요. 설정(주소 등)은 유지해요.".into(),
        ],
        ..Default::default()
    };
    // Newest internal zip per prefix (version, then modified, then name).
    let mut newest: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, z) in zips.iter().enumerate() {
        if fresh_always_keep(&z.name).is_some() { continue; }
        if let Some(pre) = fresh_internal_prefix(&z.name) {
            let ver = parse_zip_filename(&z.name).map(|p| p.version).unwrap_or(0);
            let better = match newest.get(pre) {
                None => true,
                Some(&j) => {
                    let vj = parse_zip_filename(&zips[j].name).map(|p| p.version).unwrap_or(0);
                    (ver, z.modified_ms) > (vj, zips[j].modified_ms)
                }
            };
            if better { newest.insert(pre, i); }
        }
    }
    let newest_set: std::collections::HashSet<usize> = newest.values().copied().collect();
    for (i, z) in zips.iter().enumerate() {
        let keep_reason = fresh_always_keep(&z.name).or_else(|| {
            if newest_set.contains(&i) {
                Some("Bufflo 내부용·웹 최신 zip".into())
            } else { None }
        });
        match keep_reason {
            Some(reason) => {
                plan.keep_bytes += z.size;
                plan.keep.push(FreshStartItem {
                    name: z.name.clone(), path: z.path.clone(), size: z.size,
                    reason, dest_rel: String::new(),
                });
            }
            None => {
                plan.move_bytes += z.size;
                plan.move_items.push(FreshStartItem {
                    name: z.name.clone(), path: z.path.clone(), size: z.size,
                    reason: "옛 이름/옛 버전 zip".into(),
                    dest_rel: format!("{backup_rel}/{}", z.name),
                });
            }
        }
    }
    plan.keep.sort_by(|a, b| a.name.cmp(&b.name));
    plan.move_items.sort_by(|a, b| a.name.cmp(&b.name));
    plan
}

/// A destination filename that does not overwrite anything: if
/// "app-v1.zip" exists, use "app-v1-2.zip", then "-3", ...
pub fn unique_dest_name(file_name: &str, existing: &[String]) -> String {
    if !existing.iter().any(|e| e == file_name) {
        return file_name.to_string();
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (file_name.to_string(), String::new()),
    };
    for i in 2..10000 {
        let cand = format!("{stem}-{i}{ext}");
        if !existing.iter().any(|e| e == &cand) {
            return cand;
        }
    }
    file_name.to_string()
}

// ---------- v10: zip 폴더 통째 백업 ----------

/// "zip-백업-261222-2330" / with format: ".zip" / ".tar.gz" appended.
pub fn folder_backup_name(folder_name: &str, stamp_yymmdd_hhmm: &str, format: &str) -> String {
    let base = format!(
        "{}-백업-{}",
        sanitize_folder_name(folder_name),
        stamp_yymmdd_hhmm
    );
    match format {
        "zip" => format!("{base}.zip"),
        "tar" => format!("{base}.tar.gz"),
        _ => base,
    }
}

/// Parse available KiB from `df -Pk <path>` output (last data line).
pub fn parse_df_available_kb(df_output: &str) -> Option<u64> {
    let line = df_output.lines().rev().find(|l| !l.trim().is_empty())?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    // Filesystem 1024-blocks Used Available Capacity Mounted-on
    if cols.len() < 4 {
        return None;
    }
    cols[3].parse().ok()
}

// ---------- v56: 파일 자동 이동 (설정에서 켠 경우에만) ----------
//
// 감시 폴더 맨 위 파일 중 이름이 oma-/oma 로 시작하면 oma 폴더로,
// bufflo-/bufflo 로 시작하면 bufflo 폴더로 이동한다. 실제 파일명이
// omazip-..., bufflostudio-... 모양이라 하이픈 없는 앞부분도 받는다.
// 다운로드 중인 파일(.part, .crdownload 등, 크기가 변하는 파일)은
// 크기가 stable 시간 동안 안 변할 때까지 기다린다. 같은 이름이 있으면
// 덮어쓰지 않고 (1), (2)를 붙인다.

/// "~/다운로드" 같은 경로의 ~ 를 홈 폴더로 펼친다.
pub fn expand_home(path: &str) -> PathBuf {
    let p = path.trim();
    if p == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

/// 파일 이름에 맞는 대상 폴더. 대소문자는 무시한다.
pub fn file_router_dest(name: &str, oma_dir: &Path, bufflo_dir: &Path) -> Option<PathBuf> {
    let lower = name.to_lowercase();
    if lower.starts_with("buildstudio") || lower.starts_with("bufflo-") || lower.starts_with("bufflo") {
        Some(bufflo_dir.to_path_buf())
    } else if lower.starts_with("oma-") || lower.starts_with("oma") {
        Some(oma_dir.to_path_buf())
    } else {
        None
    }
}

const FILE_ROUTER_IGNORE_SUFFIXES: [&str; 5] =
    [".part", ".crdownload", ".download", ".partial", ".tmp"];

/// 같은 이름이 있으면 (1), (2)를 붙인 경로. 덮어쓰지 않는다.
pub fn unique_dest_path(dest_dir: &Path, name: &str) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let mut n = 1;
    loop {
        let candidate = dest_dir.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// 덮어쓰지 않고 이동한다. 같은 파일시스템이면 hard link로 원자적으로
/// 만들고 원본을 지운다(대상 존재 시 실패). 다른 파일시스템이면
/// create_new로 복사한 뒤 원본을 지운다.
fn move_no_overwrite(src: &Path, target: &Path) -> Result<(), String> {
    match std::fs::hard_link(src, target) {
        Ok(()) => {
            std::fs::remove_file(src).map_err(|e| format!("원본 삭제 실패: {e}"))?;
            Ok(())
        }
        Err(e) if target.exists() => Err(format!("같은 이름이 이미 있어요: {e}")),
        Err(_) => {
            let mut input =
                std::fs::File::open(src).map_err(|e| format!("읽기 실패: {e}"))?;
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
                .map_err(|e| format!("대상 만들기 실패: {e}"))?;
            std::io::copy(&mut input, &mut output)
                .map_err(|e| format!("복사 실패: {e}"))?;
            drop(output);
            drop(input);
            std::fs::remove_file(src).map_err(|e| format!("원본 삭제 실패: {e}"))?;
            Ok(())
        }
    }
}

/// 감시 상태: 파일 -> (크기, 수정시각 나노초, 안정되기 시작한 시각)
#[derive(Default)]
pub struct FileRouterState {
    seen: HashMap<PathBuf, (u64, i128, Instant)>,
}

impl FileRouterState {
    pub fn clear(&mut self) {
        self.seen.clear();
    }
}

#[derive(Default, Debug)]
pub struct FileRouterResult {
    /// (원본, 이동한 곳)
    pub moved: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<String>,
}

/// 한 번 스캔한다. 크기가 `stable` 동안 안 변한 파일만 이동한다.
/// `now`를 받는 이유는 테스트에서 시간을 조절하기 위해서다.
pub fn file_router_scan(
    watch_dir: &Path,
    oma_dir: &Path,
    bufflo_dir: &Path,
    state: &mut FileRouterState,
    now: Instant,
    stable: Duration,
) -> FileRouterResult {
    let mut result = FileRouterResult::default();
    let entries = match std::fs::read_dir(watch_dir) {
        Ok(e) => e,
        Err(e) => {
            result
                .errors
                .push(format!("감시 폴더를 읽을 수 없어요: {} ({e})", watch_dir.display()));
            return result;
        }
    };
    let mut current: HashMap<PathBuf, (u64, i128, Instant)> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else { continue };
        if !file_type.is_file() {
            continue; // 폴더·심볼릭 링크는 이동하지 않는다
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let lower = name.to_lowercase();
        if FILE_ROUTER_IGNORE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
            continue; // 다운로드 중 임시 파일
        }
        let Some(dest_dir) = file_router_dest(&name, oma_dir, bufflo_dir) else {
            continue;
        };
        if path.parent() == Some(dest_dir.as_path()) {
            continue; // 이미 대상 폴더 안
        }
        let Ok(meta) = entry.metadata() else { continue };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let since = match state.seen.get(&path) {
            Some(&(size, mtime, since)) if size == meta.len() && mtime == mtime_ns => since,
            _ => now, // 처음 봤거나 크기가 변함: 다시 기다린다
        };
        current.insert(path.clone(), (meta.len(), mtime_ns, since));
        if now.duration_since(since) >= stable {
            match std::fs::create_dir_all(&dest_dir) {
                Ok(()) => {
                    let target = unique_dest_path(&dest_dir, &name);
                    match move_no_overwrite(&path, &target) {
                        Ok(()) => {
                            result.moved.push((path.clone(), target));
                            current.remove(&path);
                        }
                        Err(e) => result
                            .errors
                            .push(format!("이동 실패: {name} -> {} ({e})", dest_dir.display())),
                    }
                }
                Err(e) => result
                    .errors
                    .push(format!("대상 폴더 만들기 실패: {} ({e})", dest_dir.display())),
            }
        }
    }
    state.seen = current;
    result
}

#[cfg(test)]
mod file_router_tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("studio-file-router-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("oma")).unwrap();
        std::fs::create_dir_all(dir.join("bufflo")).unwrap();
        dir
    }

    fn scan(root: &Path, state: &mut FileRouterState, now: Instant) -> FileRouterResult {
        file_router_scan(
            root,
            &root.join("oma"),
            &root.join("bufflo"),
            state,
            now,
            Duration::from_secs(2),
        )
    }

    #[test]
    fn v56_router_moves_oma_and_bufflo_only() {
        let root = temp_root("move");
        for name in [
            "oma-zip.zip",
            "omazip-261224-v30.zip",
            "OMA-Upper.zip",
            "bufflo-studio.zip",
            "bufflostudio-261224-v55.zip",
            "other.zip",
        ] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let mut state = FileRouterState::default();
        let t0 = Instant::now();
        assert!(scan(&root, &mut state, t0).moved.is_empty(), "안정 대기 전에는 이동 없음");
        let r = scan(&root, &mut state, t0 + Duration::from_secs(3));
        assert_eq!(r.moved.len(), 5, "{:?}", r.errors);
        assert!(root.join("oma/oma-zip.zip").exists());
        assert!(root.join("oma/omazip-261224-v30.zip").exists());
        assert!(root.join("oma/OMA-Upper.zip").exists());
        assert!(root.join("bufflo/bufflo-studio.zip").exists());
        assert!(root.join("bufflo/bufflostudio-261224-v55.zip").exists());
        assert!(root.join("other.zip").exists(), "규칙에 없는 파일은 그대로");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn v56_router_duplicate_gets_number_not_overwrite() {
        let root = temp_root("dup");
        std::fs::write(root.join("oma/oma-zip.zip"), b"old").unwrap();
        std::fs::write(root.join("oma-zip.zip"), b"new").unwrap();
        let mut state = FileRouterState::default();
        let t0 = Instant::now();
        scan(&root, &mut state, t0);
        let r = scan(&root, &mut state, t0 + Duration::from_secs(3));
        assert_eq!(r.moved.len(), 1);
        assert_eq!(std::fs::read(root.join("oma/oma-zip.zip")).unwrap(), b"old".to_vec());
        assert_eq!(std::fs::read(root.join("oma/oma-zip (1).zip")).unwrap(), b"new".to_vec());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn v56_router_waits_for_download_and_growing_file() {
        let root = temp_root("wait");
        std::fs::write(root.join("oma-big.zip.part"), b"half").unwrap();
        std::fs::write(root.join("bufflo-grow.zip"), b"1").unwrap();
        let mut state = FileRouterState::default();
        let t0 = Instant::now();
        scan(&root, &mut state, t0);
        // .part는 이름이 바뀌기 전에는, 커지는 파일은 크기가 변하면 대기
        std::fs::write(root.join("bufflo-grow.zip"), b"12345").unwrap();
        let r = scan(&root, &mut state, t0 + Duration::from_secs(3));
        assert!(r.moved.is_empty(), "{:?}", r.moved);
        assert!(root.join("oma-big.zip.part").exists());
        // 다운로드 완료(.part -> .zip) 후 안정되면 이동
        std::fs::rename(root.join("oma-big.zip.part"), root.join("oma-big.zip")).unwrap();
        let t1 = t0 + Duration::from_secs(4);
        scan(&root, &mut state, t1);
        let r = scan(&root, &mut state, t1 + Duration::from_secs(3));
        assert_eq!(r.moved.len(), 2, "{:?}", r.errors);
        assert!(root.join("oma/oma-big.zip").exists());
        assert!(root.join("bufflo/bufflo-grow.zip").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn v56_router_default_off() {
        let s = Settings::default();
        assert!(!s.file_router_enabled, "기본 꺼짐");
        assert_eq!(s.file_router_watch_dir, "~/다운로드");
        assert_eq!(s.file_router_oma_dir, "~/다운로드/oma");
        assert_eq!(s.file_router_bufflo_dir, "~/다운로드/bufflo");
    }
}
