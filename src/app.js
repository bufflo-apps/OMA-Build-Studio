"use strict";
const invoke = window.__TAURI__?.core?.invoke;
const listen = window.__TAURI__?.event?.listen;
const THEMES = [["black","Black"],["darkgreen","Dark Green"],["navy","Navy"],["darkgray","Dark Gray"],
 ["cafe","Cafe Caramel"],["lightgray","Light Gray"],["slate","Slate Blue"],["beigepink","Beige Pink"],
 ["lavender","Lavender"],["white","Clean White"]];
const KINDS = [["desktop","데스크탑"],["web","웹서비스"],["site","사이트 / Docker"]];
let data = null, selId = null, tab = new URLSearchParams(location.search).get("tab") || "design", zips = [], tools = {};
let treeFilter = new URLSearchParams(location.search).get("filter") || "all"; // all | upgraded
let justAddedIds = new Set(); // studio json으로 방금 추가된 앱 (트리에서 강조)
let showAllZips = false; // 빌드 탭: 전체 zip 보기 (기본은 선택 앱 zip)
let scanAttempted = false; // 시작할 때/빌드 탭 처음 열 때 감지만 자동 실행
function autoRecognitionEnabled(){ return !data || !data.settings || data.settings.auto_recognition_enabled !== false; }
function forgejoEnabled(){ return !!(data && data.settings && data.settings.forgejo_enabled); }
function googleUploadEnabled(){ return !!(data && data.settings && data.settings.google_upload_enabled); }
function githubUploadEnabled(){ return !!(data && data.settings && data.settings.github_upload_enabled); }
let lastScanStats = null; // {scanned, recognized, new_apps, upgraded_apps, failed}
let scanFailures = []; // [{name, reason}] 인식 실패 목록
let cleanupPreview = null, restorePreview = null, folderBackupPreview = null;
let freshPreview = null, freshResult = null; // v44 새로 시작
let cleanupResults = null, restoreResults = null;
let folderBackupFormat = "folder"; // folder | zip | tar
let serverAlarms = {}; // appId -> "vN" seen via BuffloVersions fetch

const $ = s => document.querySelector(s);
const esc = s => String(s ?? "").replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
// Log lines are batched and the terminal is capped, so a long build log
// cannot grow memory without bound or freeze the UI line by line.
const LOG_MAX_LINES = 2000, LOG_MAX_CHARS = 250000;
let logQueue = [], logTimer = null;
function flushLog() {
  logTimer = null;
  if (!logQueue.length) return;
  const b = $("#term-body");
  let text = b.textContent + logQueue.join("");
  logQueue = [];
  if (text.length > LOG_MAX_CHARS) text = text.slice(text.length - LOG_MAX_CHARS);
  const lines = text.split("\n");
  if (lines.length > LOG_MAX_LINES) text = lines.slice(lines.length - LOG_MAX_LINES).join("\n");
  b.textContent = text;
  b.scrollTop = b.scrollHeight;
}
function log(line) {
  const t = new Date().toTimeString().slice(0,8);
  logQueue.push(`[${t}] ${line}\n`);
  if (logQueue.length >= 200) flushLog();
  else if (!logTimer) logTimer = setTimeout(flushLog, 50);
}
// Saves are serialized so overlapping edits cannot race each other, and a
// failed save is shown instead of silently lost.
let saveChain = Promise.resolve(), loadFailed = false;
function save() {
  if (!invoke) return Promise.resolve();
  if (loadFailed) { log("[실패] 데이터를 못 읽은 상태라 저장을 막았어요. 앱을 다시 시작해주세요."); return Promise.resolve(); }
  saveChain = saveChain.then(() => invoke("save_data", { data }))
    .catch(e => log(`[실패] 저장하지 못했어요: ${e}`));
  return saveChain;
}
const app = () => data.apps.find(a => a.id === selId && treeVisible(a)) || visibleApps()[0] || data.apps[0];
// v45: 내부용 zip 폴더. 설정이 비면 배포용 zip 폴더 안 internal/.
function internalZipDir() {
  const s = data.settings;
  const v = (s.internal_zip_dir || "").trim();
  if (v) return v;
  // v64: 파일 자동 이동은 bufflo 파일을 ~/다운로드/bufflo 로 옮기는데
  // 내부 폴더 기본값이 배포 폴더 안 internal/이라 bufflostudio zip이
  // 스캔에 안 잡혔다. 배포 폴더가 .../oma 면 형제 .../bufflo 를 쓴다.
  const router = (s.file_router_bufflo_dir || "").trim();
  if (router && !router.startsWith("~")) return router;
  const zip = (s.zip_dir || "").replace(/\/$/, "");
  if (/\/oma$/i.test(zip)) return zip.replace(/\/oma$/i, "/bufflo");
  if (router) return router;
  return zip + "/internal";
}
// v62: 배포용 판정은 내부 id와 상관없어요. 이름이 OMA-이거나,
// zip 접두사가 oma이거나, 감지된 zip 파일명이 oma로 시작하거나,
// 감지된 zip 안 studio json 이름이 OMA-이면 배포용이에요.
// (OMA-Zip은 id가 옛 bufflozip이고 앱 이름 기록도 옛 BuffloZip으로
// 남아 있어, 이름/접두사만 보면 일괄에서 빠졌어요.)
// v63: omazip zip 파일이 감지되면 무조건 배포용 OMA-Zip이다.
// v62 판정은 zip 행의 app_id가 앱 기록 id와 같아야만 먹어서,
// 기록이 씨앗(zip/BuffloZip/bufflozip)과 감지 항목으로 갈라져 있거나
// zip 행이 다른 id로 붙으면 실제 화면에서 또 빠졌다. 파일명 자체를
// 기준으로 삼고, 스캔 뒤 기록을 하나로 합쳐 고정한다.
function omaZipFiles() {
  return zips.filter(z => /^omazip[-_.]/i.test(z.name || ""))
    .sort((x, y) => (zipVersionNum(y.name) || 0) - (zipVersionNum(x.name) || 0));
}
function isZipAliasApp(a) {
  return [a.id, a.name, a.zip_prefix].some(v =>
    ["zip", "bufflozip", "omazip"].includes(histNorm(v)));
}
function ensureOmaZipApp() {
  const found = omaZipFiles();
  if (!found.length || !data || !Array.isArray(data.apps)) return false;
  const z = found[0];
  const n = zipVersionNum(z.name) ?? deliveryNum(z.version_label);
  const aliases = data.apps.filter(isZipAliasApp);
  let a = aliases.find(x => /^OMA-Zip$/i.test((x.name || "").trim()))
    || aliases.find(x => histNorm(x.zip_prefix) === "omazip")
    || aliases.find(x => histNorm(x.id) === "bufflozip")
    || aliases[0];
  if (!a) {
    a = { id: "omazip", name: "OMA-Zip", kind: "desktop",
      latest: n ? "v" + n : "", zip_prefix: "omazip", design: "",
      features: [], memo: "", links: [], github: "", site: "",
      last_run_method: "", alarm_seen_version: "", detected_version: "",
      versionup_version: "", new_app_seen: true, source: "release",
      versions: [] };
    data.apps.push(a);
  }
  // 갈라진 옛 기록(zip/bufflozip)은 버전 이력만 합치고 하나로 만든다.
  for (const other of aliases) {
    if (other === a) continue;
    for (const v of (other.versions || []))
      if (!(a.versions || []).some(x => x.version === v.version))
        (a.versions = a.versions || []).push(v);
    if (!a.design && other.design) a.design = other.design;
    if (!(a.features || []).length && (other.features || []).length)
      a.features = other.features;
    if (!a.github && other.github) a.github = other.github;
  }
  if (aliases.length > 1)
    data.apps = data.apps.filter(x => x === a || !isZipAliasApp(x));
  a.name = "OMA-Zip";
  a.zip_prefix = "omazip";
  a.source = "release";
  if (a.kind === "web") a.kind = "desktop";
  if (n) a.latest = "v" + n; // 감지된 zip 버전이 곧 일괄 대상 버전
  // v65: 가장 새 omazip만 실행 가능, 그보다 옛 omazip/bufflozip은
  // 옛 버전으로 분리 표시한다. 전부 blocked=false로 풀면 옛 zip이
  // 최신처럼 보여 일괄/빌드 판정이 흐려졌다.
  for (const f of found) {
    f.app_id = a.id;
    const fn = zipVersionNum(f.name) ?? deliveryNum(f.version_label);
    f.blocked = n !== null && fn !== null && fn < n;
  }
  for (const f of zips) {
    if (/^bufflozip[-_.]/i.test(f.name || "")) {
      f.app_id = a.id;
      const fn = zipVersionNum(f.name) ?? deliveryNum(f.version_label);
      if (n !== null && fn !== null && fn < n) f.blocked = true;
    }
  }
  return true;
}
// v65: 스캔 직후 zip 행의 옛 버전 표시를 다시 맞춘다. scan_zips의
// blocked는 인식 전 기록(latest v29)으로 계산돼, 같은 폴더에
// v29+v30이 같이 있으면 v29도 실행 가능으로 보였다. 앱별 감지
// 최고 버전보다 낮은 zip은 옛 버전(blocked)으로, 최고 버전은
// 실행 가능으로 분리한다. 진짜 버전 예외(REAL_EXACT)는 유지.
function normalizeZipRows() {
  const best = new Map();
  for (const z of zips) {
    const n = zipVersionNum(z.name) ?? deliveryNum(z.version_label);
    if (!z.app_id || n === null) continue;
    if (!best.has(z.app_id) || n > best.get(z.app_id)) best.set(z.app_id, n);
  }
  for (const z of zips) {
    const n = zipVersionNum(z.name) ?? deliveryNum(z.version_label);
    if (!z.app_id || n === null || !best.has(z.app_id)) continue;
    if (REAL_EXACT[z.app_id] !== undefined) {
      z.blocked = n !== REAL_EXACT[z.app_id];
    } else if (n < best.get(z.app_id)) {
      z.blocked = true; // 옛 버전: backup 이동 대상/옛 버전 표시
    } else if (n === best.get(z.app_id)) {
      // 최고 버전은 옛 기록 때문에 막지 않는다(폐기 기록 zip은
      // 파일명 날짜까지 같은 진짜 목록이 아니면 그대로 둔다).
      const a = data && data.apps.find(x => x.id === z.app_id);
      if (!a || latestNum(a) === null || n >= latestNum(a)) z.blocked = false;
    }
  }
}

// v67: 버전이 29에 묶여 보이던 문제. 최신 기록(a.latest)은 v30으로
// 올라가도 버전 히스토리 맨 위와 게시 기록이 v29로 남아 화면마다
// 다른 숫자가 보였다. 감지된 zip 버전을 기준으로 최신 기록과
// 히스토리를 함께 맞추고, 게시된 버전은 따로 표시한다.
function detectedZipBest(a) {
  let best = null;
  for (const z of zips) {
    const mine = z.app_id === a.id ||
      (isZipAliasApp(a) && /^omazip[-_.]/i.test(z.name || ""));
    if (!mine) continue;
    const n = zipVersionNum(z.name) ?? deliveryNum(z.version_label);
    if (n === null) continue;
    if (REAL_EXACT[a.id] !== undefined && n !== REAL_EXACT[a.id]) continue;
    if (!best || n > best.n) best = { n, zip: z };
  }
  return best;
}
function syncLatestToDetected(a) {
  const best = detectedZipBest(a);
  if (!best) return null;
  const v = "v" + best.n;
  const ln = latestNum(a);
  if (ln !== null && best.n < ln) return null; // 기록이 더 새면 안 내림
  let changed = false;
  if (a.latest !== v) { a.latest = v; changed = true; }
  a.versions = a.versions || [];
  let entry = a.versions.find(x => x.version === v);
  if (!entry) {
    entry = { version: v, date: new Date().toLocaleDateString("sv-SE"),
      note: `감지된 zip(${best.zip.name}) 버전으로 맞췄어요.`,
      blocked: false, status: "최신", memo: "" };
    a.versions.unshift(entry); changed = true;
  }
  for (const x of a.versions) {
    if (x === entry) {
      if (x.blocked || x.status !== "최신") { x.blocked = false; x.status = "최신"; changed = true; }
    } else if (x.status === "최신") {
      x.status = "이전 버전"; changed = true;
    }
  }
  // 히스토리 맨 위가 최신 버전이 되게 정렬(숫자 큰 순, 같은 버전 유지)
  const before = a.versions.map(x => x.version).join(",");
  a.versions.sort((x, y) => (deliveryNum(y.version) || 0) - (deliveryNum(x.version) || 0));
  if (a.versions.map(x => x.version).join(",") !== before) changed = true;
  if (a.detected_version !== v) { a.detected_version = v; changed = true; }
  return changed ? v : null;
}
function syncAllLatestToDetected() {
  if (!data || !Array.isArray(data.apps)) return [];
  const out = [];
  for (const a of data.apps) {
    const v = syncLatestToDetected(a);
    if (v) out.push(`${appLabel(a)} ${v}`);
  }
  return out;
}
function publishedVersionOf(a) {
  const rows = histEntries(publishState(), a).filter(st => st.state);
  const done = rows.find(st => st.state === "success" || st.state === "partial");
  return done ? (done.version || "") : "";
}
function isOmaApp(a) {
  if (isZipAliasApp(a) && omaZipFiles().length) return true;
  if (/^OMA-/i.test((a.name || "").trim())) return true;
  if (/^oma/i.test((a.zip_prefix || "").trim())) return true;
  return zips.some(z => z.app_id === a.id &&
    (/^oma/i.test(z.name || "") ||
     (z.studio_texts || []).some(t => /"name"\s*:\s*"OMA-/i.test(t))));
}
const OMA_CANON = { explorer:"OMA-Explorer", zip:"OMA-Zip", commftp:"OMA-CommanderFTP",
  commrclone:"OMA-CommanderRclone", downloadmanager:"OMA-DownloadManager",
  sitetester:"OMA-SiteTester", realsearch:"OMA-RealSearch", miniplayer:"OMA-MiniPlayer",
  miniinfo:"OMA-MiniInfo", systeminfo:"OMA-SystemInfo", stickymemo:"OMA-StickyMemo",
  treesize:"OMA-TreeSize", netdrive:"OMA-NetDrive", fastcopy:"OMA-FastCopy" };
function omaDisplayName(a) {
  // v64: 이름/id/접두사가 omaexplorer처럼 붙어 있어도 OMA-Explorer로 통일.
  // zip 행이 다른 id에 붙어 있어도 이름 자체로 판정한다.
  for (const v of [a.name, a.id, a.zip_prefix]) {
    const t = String(v || "").trim();
    const m = /^oma[-_ ]?([a-z0-9]+)$/i.exec(t);
    if (m) {
      const key = m[1].toLowerCase();
      return OMA_CANON[key] || ("OMA-" + key.charAt(0).toUpperCase() + key.slice(1));
    }
    if (/^bufflo(explorer|zip)$/i.test(t))
      return OMA_CANON[t.toLowerCase().replace(/^bufflo/, "")];
  }
  if (/^OMA-/i.test((a.name || "").trim())) return a.name.trim();
  for (const z of zips.filter(z => z.app_id === a.id)) {
    for (const t of (z.studio_texts || [])) {
      try {
        const v = JSON.parse(t);
        const imp = (v.apps || [v])[0];
        if (imp && /^OMA-/i.test((imp.name || "").trim())) return imp.name.trim();
      } catch {}
    }
    const m = /^oma([a-z0-9]+)-/i.exec(z.name || "");
    if (m) return "OMA-" + m[1].charAt(0).toUpperCase() + m[1].slice(1);
  }
  return a.name;
}
// v45: 트리 구분. 폴더 출처(source)가 먼저, 없으면 이름(OMA-=배포용).
function appGroup(a) {
  if (isOmaApp(a)) return "release";
  if (a.source === "release" || a.source === "internal") return a.source;
  const z = zips.find(z => z.app_id === a.id && z.source);
  if (z) return z.source;
  return /^oma/i.test((a.name || "").trim()) ? "release" : "internal";
}

// v49: 트리에는 진짜만 보여요. 진짜 = 표시 이름이 OMA-이름(공백 없음)
// 이고, 스캔 뒤에는 그 앱의 진짜 zip이 감지된 것만이에요.
// OMA 이름(공백) 옛 항목은 DB에 기록을 보존한 채 트리에서 숨겨요
// (삭제 아님). 씨앗/스캔으로 쌓인 옛 OMA 항목 51개가 진짜 zip도
// 없이 떠서 어느 게 진짜인지 알 수 없던 문제예요.
// 스캔 전에는 OMA- 이름만 먼저 보여주고, 스캔이 끝나면 감지된
// 진짜 zip이 없는 배포용 앱은 숨겨요. 내부용(Bufflo)은 항상 보여요.
let scanDone = false; // 첫 스캔 완료 여부 (scan()에서 켜요)
const REAL_EXACT = { omalms: 6, omasonic: 22, omadlna: 6, omamp3: 6 }; // v53: 병합 복구 v6가 진짜 (MP3는 옛 v10 기록보다 숫자 작음) // 진짜 목록 예외: 숫자 큰 옛 재작성(v3/v4)은 진짜가 아니에요
function hasRealZip(a) {
  if (isZipAliasApp(a) && omaZipFiles().length) return true; // v63 무조건
  const prefix = histNorm(a.zip_prefix || a.id);
  const latest = latestNum(a);
  return zips.some(z => {
    if (z.blocked) return false;
    const mine = z.app_id === a.id || zipBaseNorm(z.name) === prefix ||
      zipBaseNorm(z.name) === zipBaseNorm(omaDisplayName(a));
    if (!mine) return false;
    const n = zipVersionNum(z.name) ?? deliveryNum(z.version_label);
    if (n === null) return false;
    if (REAL_EXACT[a.id] !== undefined && n === REAL_EXACT[a.id]) return true;
    if (REAL_EXACT[a.id] !== undefined && latest === REAL_EXACT[a.id])
      return n === REAL_EXACT[a.id];
    return latest === null || n >= latest;
  });
}
function treeVisible(a) {
  if (appGroup(a) !== "release") return true; // 내부용(Bufflo)은 항상
  if (!isOmaApp(a)) return false; // OMA 공백 옛 항목 숨김 (감지 zip oma 접두사·studio json 이름도 배포용)
  if (!scanDone) return true; // 스캔 전에는 OMA- 이름만 먼저
  return hasRealZip(a);
}
function visibleApps() { return data.apps.filter(treeVisible); }
function hiddenOldCount() { return data.apps.length - visibleApps().length; }

const DEMO_HIST = {
  explorer: [["v27","2026-12-22","최신","압축 빠름+이미 압축된 파일 무압축+병렬, 모든 파일 작업 진행 팝업"],
    ["v26","2026-12-22","빌드 금지","TreeSize 백그라운드 스캔·캐시, 오버/우클릭 크기 보기"],
    ["v25","2026-12-22","빌드 금지","rclone/FTP/SSH를 로컬 탐색기와 같은 모양으로 통일"],
    ["v24","2026-12-22","빌드 금지","v23 컴파일 오류 E0119 수정"],
    ["v23","2026-12-22","폐기","BuildTest 탭. PC 빌드 E0119 실패로 v24 교체"],
    ["v19","2026-12-22","빌드 금지","2x2 네 창 기능 탭, 창끼리 드래그앤드롭"],
    ["v18","2026-12-22","빌드 금지","오른쪽 패널 하나 안에서만 열기"],
    ["v6~v10","","기록 없음","세부 기록 없음"],
    ["v1","2026-12-21","빌드 금지","리눅스 탐색기 첫 버전"]],
  buffsw: [["v57","2026-12-21","최신","실서버 메인, 공개 111개. 디자인 기준본"],
    ["v58~v64","2026-12-21","폐기","멋대로 구조·API·삭제 방식 바꿈. 배포 금지"],
    ["v53~v58","2026-12-21","폐기","범위 초과 해석(전부 내림·웹 관리자)"],
    ["v46~v48","2026-12-22","거부됨","옛 v45 기준 되돌리기, Bufflo가 방향 거부"],
    ["v45","2026-12-20","이전 버전","Bufflo가 직접 배포·등록했던 원본 기준"],
    ["v37","2026-12-18","배포 금지","로고 BuffSW TreeMap"],
    ["v23","2026-12-18","배포 금지","SW Web 명칭, 베타 배포 확인"],
    ["v2~v6","2026-12-18","배포 금지","웹서비스 전환, 베타/메인 분리"]],
  musenews: [["v16","2026-12-22","최신","왼쪽 트리+오른쪽 기사+아래 알림창"],
    ["v15","2026-12-22","배포 금지","디자인 100종"],
    ["v10","2026-12-22","배포 금지","스카이 그리드 기본, 베타 배포 경로 실패"],
    ["v7","2026-12-21","배포 금지","밝은 뉴스 디자인, treemap DB 사용"]],
};
function demoData() {
  const mk = (id,name,kind,latest,design,feats,memo) => ({id,name,kind,latest,zip_prefix:id,
    design,features:feats,memo,links:[],github:"",site:"",last_run_method:"",alarm_seen_version:"",
    detected_version:latest,versionup_version:"",new_app_seen:true,
    versions:(DEMO_HIST[id]||[[latest,"","최신","기록 기준 최신 전달본. 이 아래 버전은 빌드/배포 금지."]])
      .map(([version,date,status,note])=>({version,date,status,note,memo:"",blocked:status!=="최신"}))});
  return { settings:{zip_dir:"~/bufflo/zip",build_dir:"~/bin/build",
      versions_server:"",rclone_remote:"",backup_folder:"",google_upload_enabled:false,github_upload_enabled:false,
      onemoreapp_url:"",server_host:"",server_user:"",forgejo_enabled:false,forgejo_url:"",forgejo_owner:"",forgejo_nfs_path:"",source_root:"~/src",server_source_root:"",pipeline_state:"{}",github_org:"",github_publish_state:"{}",onemoreapp_path:"",auto_recognition_enabled:true,
      auto_backup:false,studio_json_auto_save:true,folder_backup_dir:"",theme:"cafe",lang:"ko",alarm_expanded:false,internal_zip_dir:"",auto_move_old_versions:false,beta_build_enabled:false,file_router_enabled:false,file_router_watch_dir:"~/다운로드",file_router_oma_dir:"~/다운로드/oma",file_router_bufflo_dir:"~/다운로드/bufflo"},
    apps:[
      mk("explorer","BuffloExplorer","desktop","v27","2x2 네 창, 창마다 기능 탭.",["로컬 탐색기","rclone","TreeSize","BuildTest 탭"],"PC 확인 중"),
      mk("all","BuffloALL","desktop","v11","미니 2x2/1x2/1.",["System","BuildTest","Mini MP3","Memo"],""),
      mk("zip","BuffloZip","desktop","v28","Ark 같은 화면.",["압축 풀기","경로 20개"],"완료 선언"),
      mk("build","BuffloBuild","desktop","v41","왼쪽 설정, 가운데 프로그램.",["zip 빌드","GitHub 게시"],"자동 게시 없음"),
      mk("treemap","treemap","web","v47","중요이슈→종합기사→시장일기→급등알람.",["주식 트리맵","급등알람"],"베타 먼저"),
      mk("musenews","musenews","web","v16","왼쪽 트리+오른쪽 기사+아래 알림창.",["뉴스 보기","알림창"],"베타 먼저"),
      mk("buffsw","buffsw (SW Web)","web","v57","쉬운 프로그램 공개.",["프로그램 소개"],"공개 111개"),
      mk("studio","OMA Build Studio","desktop","v3","왼쪽 앱 트리, 오른쪽 관리, 아래 알림창.",["앱 관리","버전관리","빌드","업로드","구글 백업","zip 안 studio json 자동 인식","파일명 인식·실패 목록","옛 버전 백업 이동","폴더 통째 백업","SQLite 저장","알람 한 줄 요약","중복 다운로드 파일명 인식","단계적 클릭 배포","GitHub 게시(소스→Releases, 빌드 따로·자동 게시 없음)","Forgejo push 전 git 자동 준비(폴더 비면 최신 zip 풀기·git init·remote 등록)","Forgejo NFS push(SSH 키·비밀번호·토큰 없이 공유 폴더 bare 저장소)","서버에서 빌드(NFS 큐 요청·결과 회수, SSH 키 없음)","PC에서 웹서비스 서버 배포(NFS 큐로 서버 deploy.sh 실행, buffsw v4 포함)","PC 빌드 1개와 서버 빌드 1개 동시 실행","배포 버튼 2개(Ubuntu .deb 먼저·AppImage 나중, 같은 Releases)","베타·메인 Ubuntu .deb 빠른 빌드(AppImage는 최종만)","빌드·게시 이력 버전별 보존(별칭 키 조회·저장 병합)"],"이 프로그램"),
      mk("omaview","OMA-View","desktop","v1","ACDSee 방식 이미지뷰어. zip 안 omaview-studio.json으로 자동 인식됐어요.",["폴더 트리+썸네일 격자","크게 보기+필름스트립","인쇄 레이아웃","일괄 변환"],"studio json 자동 인식 예시"),
      mk("omacapture","OMA-Capture","desktop","v1","Snagit 방식 화면 캡처. zip 안 omacapture-studio.json으로 자동 인식됐어요.",["영역/전체/창 캡처","화살표·글자·번호·모자이크","저장·클립보드 복사","히스토리"],"studio json 자동 인식 예시"),
    ]};
}


// 새 버전 판정: 감지한 zip 버전이 기록된 최신보다 클 때만 새 버전이에요.
// 옛 버전/폐기 버전 zip은 새 버전으로 치지 않아요.
function deliveryNum(label) {
  // v10 > v9 숫자 비교. "v27"→27, "0.28.0"/"v0.10.0"→28/10
  const nums = String(label || "").match(/\d+/g)?.map(Number) || [];
  if (!nums.length) return null;
  return nums.length >= 2 && nums[0] === 0 ? nums[1] : nums[0];
}
function zipVersionNum(name) {
  // v12: repeated-download names like app-v7(2).zip / app-v7 (2).zip
  // are the same version, not a parse failure.
  name = String(name).replace(/\s*\(\d+\)(\.zip)$/i, "$1");
  const m = String(name).match(/[-_. ]?[vV](\d+(?:\.\d+){0,2})(?:[-_. ].*)?\.zip$/i)
    || String(name).match(/[-_.](\d{1,4})\.zip$/i);
  return m ? deliveryNum(m[1]) : null;
}
function latestNum(a) { return deliveryNum(a.latest); }
// v55: 진짜 버전이 옛 기록보다 작은 앱(MP3 v6 vs 옛 v10)은 진짜 버전을 쓴다.
function effLatest(a) { return REAL_EXACT[a.id] !== undefined ? "v" + REAL_EXACT[a.id] : (a.latest || ""); }
function fmtBytes(n) {
  n = Number(n) || 0;
  if (n >= 1e9) return (n/1e9).toFixed(1) + "GB";
  if (n >= 1e6) return (n/1e6).toFixed(1) + "MB";
  if (n >= 1e3) return (n/1e3).toFixed(0) + "KB";
  return n + "B";
}
function upgradedApps() {
  // 버전업: 기록된 최신보다 큰 zip이 감지된 앱만 (알람을 껐어도 목록에는 남아요)
  const out = [];
  for (const a of visibleApps()) {
    const ln = latestNum(a);
    if (ln === null && !a.versionup_version) continue;
    let best = null;
    for (const z of zips.filter(z => z.app_id === a.id)) {
      // Backend 판정: 폐기/차단 버전은 upgraded_version에 안 들어와요.
      const n = z.upgraded_version ? Number(z.upgraded_version.slice(1)) : null;
      if (n !== null && n > ln && (best === null || n > best)) best = n;
    }
    const sv = serverAlarms[a.id] ? Number(serverAlarms[a.id].slice(1)) : null;
    if (sv !== null && sv > ln && (best === null || sv > best)) best = sv;
    // v10: 버전업으로 기록된 버전은 latest가 올라간 뒤에도 목록에 남아요.
    const vu = deliveryNum(a.versionup_version);
    if (vu !== null && (best === null || vu > best)) best = vu;
    if (best !== null && (ln === null || best >= ln)) out.push({ app: a, version: "v" + best });
  }
  return out;
}
function activeAlarms() {
  // 알람: 버전업 중 아직 확인 안 한 것만. 확인하면 그 버전은 조용해지고,
  // 더 새 버전이 생기면 다시 떠요.
  return upgradedApps().filter(({ app, version }) =>
    Number(version.slice(1)) > (Number(String(app.alarm_seen_version || "").replace(/^v/, "")) || 0));
}
function unconfirmedNewApps() {
  return visibleApps().filter(a => a.new_app_seen === false || justAddedIds.has(a.id));
}
async function confirmAllAlarms() {
  const newApps = unconfirmedNewApps();
  const alarms = activeAlarms();
  for (const a of newApps) a.new_app_seen = true;
  for (const { app, version } of alarms) app.alarm_seen_version = version;
  justAddedIds.clear();
  data.settings.alarm_expanded = false;
  await save();
  log(`[알람] 새앱 ${newApps.length}개·새버전 ${alarms.length}개를 모두 확인했어요. 알람은 접힌 상태로 저장했어요.`);
  render();
}
function renderAlarm() {
  const bar = $("#alarm-bar");
  const alarms = activeAlarms();
  const newApps = unconfirmedNewApps();
  const failures = scanFailures.length;
  if (!alarms.length && !newApps.length && !failures) {
    bar.innerHTML = ""; bar.className = ""; return;
  }
  const expanded = data.settings.alarm_expanded === true;
  bar.className = "on";
  // v12: never list dozens of badges in the top bar. One summary line;
  // the full list only appears after 펼치기, in a capped scroll box.
  const details = !expanded ? "" : `<div class="alarm-details">
    ${newApps.length ? `<div class="alarm-group">새앱 ${newApps.length}개</div>` +
      newApps.map(a => `<div class="alarm-row">
        <button class="alarm-item" data-alarm-app="${a.id}">${esc(a.name)} ${esc(a.latest)} 새로 인식했어요</button>
        <button class="alarm-ok" data-newapp-ok="${a.id}">확인</button></div>`).join("") : ""}
    ${alarms.length ? `<div class="alarm-group">새버전 ${alarms.length}개</div>` +
      alarms.map(({ app, version }) => `<div class="alarm-row">
        <button class="alarm-item" data-alarm-app="${app.id}">${esc(app.name)} ${esc(version)} 새로 올라왔어요</button>
        <button class="alarm-ok" data-alarm-ok="${app.id}" data-alarm-ver="${esc(version)}">확인</button></div>`).join("") : ""}
    ${failures ? `<div class="alarm-group">인식 실패 ${failures}개</div>
      <div class="alarm-row"><span>파일별 이유는 빌드 탭 인식 실패 목록에서 보세요.</span>
      <button class="alarm-ok" data-failure-detail="1">실패 상세 보기</button></div>` : ""}
  </div>`;
  bar.innerHTML = `<div class="alarm-summary">
      <span class="alarm-badge">알람</span>
      <strong>새앱 ${newApps.length}개 · 새버전 ${alarms.length}개 · 실패 ${failures}개</strong>
      <span class="muted alarm-hint">펼치면 목록에서 한 번에 확인할 수 있어요</span>
      <span class="spacer"></span>
      <button class="alarm-ok" data-alarm-toggle="1">${expanded ? "접기" : "펼치기"}</button>
      ${(newApps.length || alarms.length) ? '<button class="alarm-ok" data-alarm-all-ok="1">모두 확인</button>' : ""}
    </div>${details}`;
  const toggle = bar.querySelector("[data-alarm-toggle]");
  if (toggle) toggle.onclick = async () => {
    data.settings.alarm_expanded = !expanded;
    await save();
    renderAlarm();
  };
  const allOk = bar.querySelector("[data-alarm-all-ok]");
  if (allOk) allOk.onclick = confirmAllAlarms;
  bar.querySelectorAll("[data-newapp-ok]").forEach(b => b.onclick = async () => {
    const a = data.apps.find(x => x.id === b.dataset.newappOk);
    if (a) a.new_app_seen = true;
    justAddedIds.delete(b.dataset.newappOk);
    if (!unconfirmedNewApps().length && !activeAlarms().length)
      data.settings.alarm_expanded = false;
    await save(); render();
  });
  bar.querySelectorAll("[data-alarm-app]").forEach(b => b.onclick = () => {
    selId = b.dataset.alarmApp; tab = "versions"; render();
  });
  bar.querySelectorAll("[data-alarm-ok]").forEach(b => b.onclick = async () => {
    const a = data.apps.find(x => x.id === b.dataset.alarmOk);
    if (a) a.alarm_seen_version = b.dataset.alarmVer;
    if (!unconfirmedNewApps().length && !activeAlarms().length)
      data.settings.alarm_expanded = false;
    await save();
    log(`${a ? a.name : ""} ${b.dataset.alarmVer} 새버전 알람을 확인했어요. 더 새 버전이 생기면 다시 떠요.`);
    render();
  });
  const failureDetail = bar.querySelector("[data-failure-detail]");
  if (failureDetail) failureDetail.onclick = () => { tab = "build"; render(); };
}

function renderTree() {
  const upgraded = upgradedApps();
  const upgradedIds = new Set(upgraded.map(u => u.app.id));
  const vis = visibleApps();
  const relN = vis.filter(a => appGroup(a) === "release").length;
  const intN = vis.length - relN;
  const hiddenN = data.apps.length - vis.length;
  const filterBar = `<div class="tree-filter">
      <button data-tree-filter="all" class="${treeFilter==="all"?"primary":""}">전체 보기</button>
      <button data-tree-filter="upgraded" class="${treeFilter==="upgraded"?"primary":""}">버전업 ${upgraded.length}</button>
    </div>
    <div class="muted" style="padding:2px 6px;font-size:12px">배포용 ${relN}개 / 내부용 ${intN}개${hiddenN ? ` · 옛 OMA 항목 ${hiddenN}개 숨김 (기록은 보존, 삭제 아님)` : ""}${scanDone ? "" : " · 스캔하면 진짜 zip 있는 것만 남아요"}</div>
    ${treeFilter==="upgraded" ? '<div class="muted" style="padding:2px 6px;font-size:12px">기록된 최신보다 큰 zip이 감지된 앱만 보여요. 옛/폐기 zip은 안 쳐요.</div>' : ""}`;
  const GROUPS = [["release","배포용 (OMA-)"],["internal","내부용 (Bufflo)"]];
  $("#tree").innerHTML = filterBar + GROUPS.map(([g,label]) => {
    const items = vis.filter(a => appGroup(a) === g &&
      (treeFilter !== "upgraded" || upgradedIds.has(a.id)));
    if (!items.length) return "";
    return `<div class="group">${label} (${items.length})</div>` + items.map(a =>
      `<div class="tree-item ${a.id===selId?"on":""}${justAddedIds.has(a.id)?" just-added":""}" data-id="${a.id}">
         <span>${esc(appLabel(a))}${(justAddedIds.has(a.id)||a.new_app_seen===false)?' <span class="alarm-badge">새로 추가</span>':""}${upgradedIds.has(a.id)?' <span class="alarm-badge">새버전</span>':""}</span><span class="v">${esc(a.latest||"버전 미확인")}</span></div>`).join("");
  }).join("");
  document.querySelectorAll(".tree-item").forEach(el =>
    el.onclick = () => { selId = el.dataset.id;
      verQuery = ""; verFilter = "전체";
      if (treeFilter === "upgraded") tab = "versions";
      render(); });
  document.querySelectorAll("[data-tree-filter]").forEach(b =>
    b.onclick = () => { treeFilter = b.dataset.treeFilter; renderTree(); });
}

function renderHead() {
  const a = app();
  if (!a) { $("#app-head").innerHTML = `<h1>새로 시작했어요</h1>
    <span class="badge">다시 스캔하면 새 이름 앱만 나와요</span>
    <div class="head-shot-row"><button class="primary head-shot-btn" disabled>📷 캡처 여러 장 올리기</button>
    <span class="muted">왼쪽에서 OMA 앱을 고르면 켜져요</span></div>`; return; }
  const no = appNo(a);
  const canShot = githubUploadEnabled() && ((no>=1 && no<=45) || no===112); // GitHub 업로드 설정 켠 경우만
  // v80: 예전에는 OMA 앱을 골랐을 때만 제목 옆에 버튼이 붙어,
  // 내부용 앱이 선택돼 있으면 버튼 자체가 사라져 안 보였다.
  // 이제 제목 아래 별도 줄에 항상 크게 보여주고, OMA가 아니면 이유를 적는다.
  $("#app-head").innerHTML = `<h1>${esc(appLabel(a))}</h1>
    <span class="badge">${esc(KINDS.find(k=>k[0]===a.kind)?.[1]||a.kind)}</span>
    <span class="badge">최신 ${esc(a.latest||"미확인")}</span>
    ${a.site?`<span class="badge">${esc(a.site)}</span>`:""}
    <div class="head-shot-row">
      <button class="primary head-shot-btn" id="btn-head-shot" ${canShot?"":"disabled"}
        title="사진 여러 장을 한 번에 골라 GitHub README에 반영해요">📷 캡처 여러 장 올리기</button>
      <span class="muted" style="font-size:12px">${canShot
        ? "사진 여러 장 한 번에 선택 가능 · GitHub README에 반영"
        : (!githubUploadEnabled() ? "GitHub 업로드가 꺼져 있어요. 설정에서 GitHub 업로드를 켜면 캡처 올리기가 켜져요" : "지금은 캡처 대상이 아니에요. 왼쪽에서 OMA 앱(001~045)이나 OMA Build Studio(112)를 고르면 켜져요")}</span>
      <input type="file" id="head-shot-file" accept="image/png,image/jpeg,image/webp" multiple style="display:none">
    </div>`;
  const shotBtn = $("#btn-head-shot"), shotFile = $("#head-shot-file");
  if (shotBtn && shotFile && canShot) {
    shotBtn.onclick = () => { shotFile.value = ""; shotFile.click(); };
    shotFile.onchange = () => { if (shotFile.files.length) uploadScreenshotMain(a, [...shotFile.files], shotBtn); };
  }
}

// v78 Studio 메인에서 바로 캡처 올리기 + v80 여러 장.
// 고른 순서대로 1번, 2번…으로 GitHub README에 저장한다.
// 한 장/한 곳이 실패해도 나머지는 계속하고 진행·완료를 알림창에 남긴다.
async function uploadScreenshotMain(a, files, btn) {
  const no = appNo(a);
  const name = no === 112 ? "OMA Build Studio" : (omaDisplayName(a) || a.name || a.id || "").replace(/^\d{3}\s+/, "");
  let slug = String(a.zip_prefix || a.id || "").toLowerCase().replace(/[^a-z0-9]/g, "");
  if (no === 112) slug = "buildstudio"; // v95: 자기 자신은 oma 접두사를 붙이지 않는다
  else {
    if (slug.startsWith("bufflo")) slug = "oma" + slug.slice(6);
    if (!slug.startsWith("oma")) slug = "oma" + slug;
  }
  return uploadScreenshotFor(no, name, slug, files, btn, null);
}
// v85: 캡처 올리기는 한 곳에서만 구현한다. Studio 메인 제목 아래 버튼과
// v89: 웹어드민 분리 뒤에도 Studio 메인 캡처는 이 길을 그대로 쓴다.
async function uploadScreenshotFor(no, name, slug, files, btn, onMsg) {
  if (!githubUploadEnabled()) { log("[캡처] GitHub 업로드가 꺼져 있어요. 설정에서 켜주세요."); return; }
  if (!invoke) { log("(샘플 화면) 캡처 올리기는 실제 앱에서 돼요"); return; }
  if (btn) btn.disabled = true;
  let okFiles = 0;
  try {
    for (let i=0; i<files.length; i++) {
      const file = files[i], index = i+1;
      if (file.size > 6*1024*1024) { log(`[캡처 ${index}/${files.length}] ${name} ${file.name} 파일이 6MB를 넘어 건너뛰어요.`); continue; }
      log(`[캡처 ${index}/${files.length}] ${String(no).padStart(3,"0")} ${name} GitHub에 올리는 중… ${file.name}`);
      if(onMsg) onMsg(`캡처 ${index}/${files.length}장 올리는 중… ${name}`);
      const b64 = await new Promise((res, rej) => {
        const rd = new FileReader();
        rd.onload = () => res(String(rd.result).split(",")[1] || "");
        rd.onerror = rej; rd.readAsDataURL(file);
      }).catch(e => { log(`[캡처 ${index}/${files.length}] ${name} 파일 읽기 실패: ${e}`); return ""; });
      if (!b64) continue;
      try {
        const done = await invoke("github_screenshot", { name, slug, mime: file.type || "image/png", base64: b64, index });
        okFiles++;
        log(`[캡처 ${index}/${files.length}] ${name} 완료: GitHub ${done}`);
      } catch (e) { log(`[캡처 ${index}/${files.length}] ${name} 실패: GitHub ${e}`); }
    }
    log(`[캡처] ${name} 전부 끝났어요. ${okFiles}/${files.length}장 반영됐어요.`);
    if(onMsg) onMsg(`캡처 ${name} ${okFiles}/${files.length}장 반영됐어요.`);
  } finally { if (btn) btn.disabled = false; }
}

function tabDesign(a) {
  return `<div class="card"><h3>설계 / 구조</h3><p>${esc(a.design)||'<span class="muted">아직 안 적었어요</span>'}</p>
    <label>설계 메모 수정</label><textarea id="f-design">${esc(a.design)}</textarea></div>
  <div class="card"><h3>기능 목록</h3><ul class="feat">${a.features.map(f=>`<li>${esc(f)}</li>`).join("")}</ul>
    <label>기능 (한 줄에 하나)</label><textarea id="f-feats">${esc(a.features.join("\n"))}</textarea></div>
  <div class="card"><h3>메모 / 문서 링크</h3>
    <label>메모</label><textarea id="f-memo">${esc(a.memo)}</textarea>
    <label>링크 (한 줄에 하나)</label><textarea id="f-links">${esc(a.links.join("\n"))}</textarea>
    <label>GitHub 저장소 (예: my-org/my-app)</label>
    <input type="text" id="f-github" value="${esc(a.github)}">
    <label>사이트 주소</label><input type="text" id="f-site" value="${esc(a.site)}">
    <p class="row"><button class="primary" id="save-design">저장</button>
    <button id="del-app">이 앱 목록에서 삭제</button></p></div>`;
}

const STATUS_CLASS = {"최신":"st-latest","빌드 금지":"st-blocked","배포 금지":"st-blocked",
  "폐기":"st-dead","거부됨":"st-dead","기록 없음":"st-none","이전 버전":"st-prev"};
let verQuery = "", verFilter = "전체";
function tabVersions(a) {
  const all = a.versions || [];
  const counts = {};
  all.forEach(v => counts[v.status||"이전 버전"] = (counts[v.status||"이전 버전"]||0)+1);
  const q = verQuery.trim().toLowerCase();
  const rows = all.filter(v =>
      (verFilter==="전체" || (v.status||"이전 버전")===verFilter) &&
      (!q || `${v.version} ${v.date} ${v.status} ${v.note} ${v.memo||""}`.toLowerCase().includes(q)))
    .map(v => {
      const st = v.status || (v.blocked ? "빌드 금지" : "최신");
      return `<tr class="${st==="폐기"||st==="거부됨"?"dead-row":""}">
      <td><b>${esc(v.version)}</b></td>
      <td><span class="st ${STATUS_CLASS[st]||"st-prev"}">${esc(st)}</span></td>
      <td>${esc(v.date)||'<span class="muted">기록 없음</span>'}</td>
      <td>${esc(v.note)}${v.memo?`<div class="vmemo">내 메모: ${esc(v.memo)}</div>`:""}</td>
      <td><button data-vmemo="${esc(v.version)}">메모</button></td></tr>`;
    }).join("");
  const filters = ["전체",...Object.keys(counts)].map(f =>
    `<button data-vfilter="${esc(f)}" class="${verFilter===f?"primary":""}">${esc(f)}${f==="전체"?` ${all.length}`:` ${counts[f]}`}</button>`).join(" ");
  const det = detectedZipBest(a);
  const pubV = publishedVersionOf(a);
  const needSync = det && (a.latest !== "v" + det.n || !all.some(x => x.version === "v" + det.n));
  const upCard = `<div class="card"><h3>버전업 — 지금 상태</h3>
    <p>최신 버전 <b>${esc(a.latest||"미확인")}</b> · 감지된 zip <b>${det ? "v"+det.n+" ("+esc(det.zip.name)+")" : "없음"}</b> · 게시된 버전 <b>${esc(pubV||"없음")}</b></p>
    <p class="muted">버전업 방법: 새 zip을 zip 폴더에 넣고 <b>다시 스캔</b>하면 감지된 zip 버전으로 자동 맞아요.
    게시된 버전은 게시가 끝나야 올라가요. 최신이 v30인데 게시가 v29면 "새 버전 미게시"가 정상이에요.</p>
    <p class="row"><button class="primary" id="sync-latest" ${det?"":"disabled"}>감지된 zip 버전으로 맞추기${det?" (v"+det.n+")":""}</button>
    <button id="scan-ver">다시 스캔</button>
    ${needSync?'<span class="blocked">기록과 감지된 zip이 달라요. 맞추기 버튼을 누르세요.</span>':""}</p></div>`;
  return upCard + `<div class="card"><h3>버전 히스토리 (${all.length}건)</h3>
    <p class="muted">최신이 맨 위예요. 폐기·거부됨은 왜 쓰면 안 되는지 같이 적어뒀어요.
    기록에 없는 버전은 "기록 없음"으로 표시해요.</p>
    <div class="row"><input type="text" id="ver-q" placeholder="버전·내용 검색" value="${esc(verQuery)}" style="flex:1;min-width:180px">
    ${filters}</div>
    <table><tr><th>버전</th><th>상태</th><th>날짜</th><th>뭐가 달라졌는지</th><th></th></tr>
    ${rows || '<tr><td colspan="6" class="muted">찾는 버전이 없어요</td></tr>'}</table></div>
  <div class="card"><h3>새 버전 기록</h3>
    <div class="row"><input type="text" id="nv-ver" placeholder="v28" style="width:120px">
    <input type="text" id="nv-note" placeholder="뭐가 좋아졌는지" style="flex:1">
    <button class="primary" id="nv-add">기록</button></div></div>
  <div class="card"><h3>BuffloVersions 연동</h3>
    <p class="muted">서버 주소는 설정에서 바꿔요. 버튼을 눌러야 가져와요.
    가져온 정보는 아래 알림창에 비교 표시만 하고, 이 히스토리를 덮지 않아요.</p>
    <p class="row"><span>${esc(data.settings.versions_server)}</span>
    <button id="ver-fetch">목록 가져오기 (비교 표시)</button></p></div>`;
}

function methodOptions(z, a) {
  const groups = [];
  for (const m of (z.methods || [])) {
    if (!groups.includes(m.group)) groups.push(m.group);
  }
  const sel = selectedMethod(z, a);
  const saved = sel && sel.id;
  return groups.map(g =>
    `<optgroup label="${esc(g)}">` +
    z.methods.filter(m => m.group === g).map(m =>
      `<option value="${esc(m.id)}" ${m.id === saved ? "selected" : ""}>${esc(m.label)}</option>`).join("") +
    `</optgroup>`).join("");
}
function selectedMethod(z, a) {
  const ms = z.methods || [];
  const saved = ms.find(m => m.id === (a && a.last_run_method));
  if (saved) return saved;
  // v54: 내부 프로그램(Bufflo)은 .deb 빌드·설치가 기본 선택이에요.
  // Bufflo가 다른 방법을 고르면 그 선택이 저장돼 다음부터 그게 기본이에요.
  if (a && appGroup(a) === "internal") {
    const deb = ms.find(m => (m.label || "").startsWith(".deb 빌드·설치"));
    if (deb) return deb;
  }
  return ms[0] || null;
}
function shownZipList(a) {
  const mine = zips.filter(z => z.app_id === a.id);
  const runnable = mine.some(z => !z.blocked && (z.methods || []).length);
  // v9: 선택 앱 zip이 없거나 전부 옛 버전(차단)이면 전체 zip을 보여줘요.
  // 빌드/실행 버튼이 화면에서 사라진 것처럼 보이지 않게요.
  return (showAllZips || !mine.length || !runnable) ? zips : mine;
}
function zipRows(a) {
  const mine = zips.filter(z => z.app_id === a.id);
  const list = shownZipList(a);
  if (!list.length) return `<p class="muted">아직 감지한 zip이 없어요. 위 "zip 감지"를 눌러주세요. (자동으로 빌드하지 않아요)</p>`;
  const fallback = list === zips && mine.length && !showAllZips
    ? `<p class="muted">선택한 앱 zip은 옛 버전이라 실행이 막혀 있어요. 전체 zip을 같이 보여줘요.</p>` : "";
  return fallback + `<table><tr><th>파일</th><th>크기</th><th>날짜</th><th>상태</th></tr>` +
    list.map((z, i) => {
      const za = data.apps.find(x => x.id === z.app_id) || a;
      const m = selectedMethod(z, za);
      const isNew = z.upgraded_version || "";
      return `<tr><td>${esc(z.name)}${isNew ? ` <span class="alarm-badge">새버전 ${esc(isNew)}</span>` : ""}${z.studio_json_name ? ` <span class="import-badge" title="${esc(z.studio_json_name)}">studio json 인식</span>` : ""}${(z.inner_zips||[]).length ? ` <span class="import-badge">묶음 zip · 안의 앱 ${z.inner_zips.length}개</span>` : ""}${z.bundle_inner ? ` <span class="import-badge">묶음 안 개별 zip</span>` : ""}${z.failure_reason ? ` <span class="blocked" title="${esc(z.failure_reason)}">인식 실패</span>` : ""}</td>
      <td>${(z.size/1024).toFixed(0)}KB</td>
      <td>${z.modified_ms ? esc(new Date(z.modified_ms).toLocaleString("ko-KR",{hour12:false})) : ""}</td>
      <td>${z.blocked?'<span class="blocked">옛 버전 · '+(z.web?"배포":"빌드")+' 금지</span>'
            : isNew?'<span class="ok">새 버전 감지됨</span>'
            : z.web?(z.has_deploy?`<span class="ok">웹서비스 · 배포 가능 (${betaEnabled() ? "베타 먼저" : "메인 바로"})</span>`
                                  :'<span class="blocked">deploy.sh 없음 · 배포 불가</span>')
            : '<span class="ok">빌드 가능</span>'}</td></tr>
      <tr class="method-row"><td colspan="4">
        <div class="row">
          <label style="margin:0">실행 방법</label>
          <select data-method-sel="${i}" style="flex:1;min-width:260px" ${z.blocked||!m?"disabled":""}>
            ${m ? methodOptions(z, za) : '<option>zip 안에서 실행 방법을 못 찾았어요</option>'}
          </select>
          <button class="primary" data-method-run="${i}" ${z.blocked||!m?"disabled":""}>${z.blocked?"실행 금지":z.web?"배포 실행":"빌드·실행"}</button>
          <button data-backup="${esc(z.path)}">구글 백업</button>
        </div>
        <div class="muted method-desc" data-method-desc="${i}">${m ? esc(m.description) : ""}</div>
      </td></tr>`;
    }).join("") + `</table>
    <p class="row"><button id="job-cancel">실행 중인 작업 취소</button>
    <span class="muted">드롭다운에는 zip 안에 실제로 있는 방법만 나와요. 고르고 실행을 눌러야 시작해요. 자동 실행은 없어요.</span></p>`;
}

function scanStatsLine() {
  if (!lastScanStats) return "아직 스캔 안 했어요";
  const s = lastScanStats;
  return `스캔한 zip ${s.scanned}개 · 인식 ${s.recognized}개 · 새앱 ${s.new_apps}개 · 버전업 ${s.upgraded_apps}개 · 실패 ${s.failed}개`;
}
function failuresCard() {
  if (!scanFailures.length) return "";
  return `<div class="card"><h3>인식 실패 ${scanFailures.length}개</h3>
    <p class="muted">왜 인식이 안 됐는지 이유예요. 파일명을 이름-YYMMDD-v10.zip 모양으로 바꾸거나
    zip 안에 studio json을 넣으면 인식돼요. 묶음 zip(분리본-5개 등)은 실패가 아니에요.
    안의 개별 앱 zip이 각각 인식되고, 단계 버튼을 누를 때 zip 폴더에 풀려요.</p>
    <table><tr><th>파일</th><th>이유</th></tr>
    ${scanFailures.map(f => `<tr><td>${esc(f.name)}</td><td>${esc(f.reason)}</td></tr>`).join("")}
    </table></div>`;
}
function moveResultsHtml(results, title) {
  if (!results) return "";
  const ok = results.filter(r => r.ok).length;
  return `<p><b>${title}: 성공 ${ok}개 · 실패/건너뜀 ${results.length - ok}개</b></p>
    <table><tr><th>파일</th><th>상태</th><th>어디로/이유</th></tr>
    ${results.map(r => `<tr><td>${esc(r.name)}</td>
      <td>${r.ok ? '<span class="ok">완료</span>' : '<span class="blocked">건너뜀</span>'}</td>
      <td class="muted">${esc(r.ok ? r.to : r.reason)}</td></tr>`).join("")}</table>`;
}
// v44 새로 시작: 옛 이름 zip을 backup/<날짜>-옛이름/으로 이동하고
// studio.db 백업 후 앱/단계/게시 기록을 비워 새 이름만 다시 스캔한다.
// 미리보기 -> 확인 버튼 순서, 자동 실행 없음, 삭제 없음.
function freshCard() {
  const p = freshPreview;
  const preview = !p ? "" : `
    <p><b>미리보기: 유지 ${p.plan.keep.length}개 (${fmtBytes(p.plan.keep_bytes)}) ·
    이동 ${p.plan.move_items.length}개 (${fmtBytes(p.plan.move_bytes)}) ·
    Studio 옛 앱 ${p.old_apps.length}개 비우기</b></p>
    <ul class="muted">${p.plan.rules.map(r => `<li>${esc(r)}</li>`).join("")}</ul>
    <p class="muted">studio.db 백업 파일: ${esc(p.db_backup_name)} (데이터 폴더에 새로 만들어요, 덮어쓰지 않아요)</p>
    <table><tr><th>구분</th><th>파일</th><th>크기</th><th>이유/이동 위치</th></tr>
    ${p.plan.keep.map(k => `<tr><td><span class="ok">유지</span></td><td>${esc(k.name)}</td>
      <td>${fmtBytes(k.size)}</td><td class="muted">${esc(k.reason)}</td></tr>`).join("")}
    ${p.plan.move_items.map(k => `<tr><td><span class="blocked">이동</span></td><td>${esc(k.name)}</td>
      <td>${fmtBytes(k.size)}</td><td class="muted">${esc(k.dest_rel)}</td></tr>`).join("")}
    </table>
    <p class="muted">비워지는 옛 앱 목록: ${esc(p.old_apps.join(", ") || "없음")}</p>
    <p class="row"><button class="primary" id="fresh-run">
      확인했어요, 옛 zip ${p.plan.move_items.length}개 이동하고 새로 시작</button>
    <span class="muted">삭제가 아니라 이동이에요. 설정(주소 등)은 그대로예요.</span></p>`;
  const r = freshResult;
  const result = !r ? "" : `
    <p><b>새로 시작 완료: 이동 성공 ${r.moved.filter(x => x.ok).length}개 ·
    실패/건너뜀 ${r.moved.filter(x => !x.ok).length}개</b><br>
    <span class="muted">backup 위치: ${esc(r.backup_dir)}<br>
    studio.db 백업: ${esc(r.db_backup || "없음 (DB 파일이 없었어요)")}<br>
    되돌리기: backup 폴더의 zip을 zip 폴더로 다시 옮기고 다시 스캔하면 돼요.
    옛 앱/기록까지 되돌리려면 Studio를 끄고 studio.db 백업 파일을 studio.db로 교체하세요.</span></p>
    ${moveResultsHtml(r.moved, "옛 zip 이동 결과")}`;
  return `<div class="card"><h3>새로 시작 (옛 이름 정리)</h3>
    <p class="muted">전체보기가 난장판일 때 쓰는 정리예요. 새 이름 OMA- zip과
    Bufflo 내부용 최신 zip만 남기고, 옛 zip은 backup/날짜-옛이름/으로
    <b>이동</b>해요(삭제 아님). studio.db는 백업 파일을 먼저 만든 뒤
    앱/단계/게시 기록을 비우고, 설정은 유지해요. 끝나면 다시 스캔해서
    새 목록만 보여요. 미리보기를 보고 확인 버튼을 눌러야 실행해요.</p>
    <p class="row"><button id="fresh-preview">새로 시작 미리보기</button></p>
    ${preview}${result}</div>`;
}
function cleanupCard() {
  const p = cleanupPreview;
  const preview = !p ? "" : `
    <p><b>미리보기: 최신 유지 ${p.keep.length}개 (${fmtBytes(p.keep_bytes)}) ·
    백업으로 이동 ${p.move_items.length}개 (${fmtBytes(p.move_bytes)}) ·
    건드리지 않음 ${p.skipped.length}개</b></p>
    <table><tr><th>구분</th><th>앱</th><th>파일</th><th>버전</th><th>크기</th><th>이동 위치</th></tr>
    ${p.keep.map(k => `<tr><td><span class="ok">최신 유지</span></td><td>${esc(k.app_name)}</td>
      <td>${esc(k.name)}</td><td>${esc(k.version_label)}</td><td>${fmtBytes(k.size)}</td><td class="muted">그대로</td></tr>`).join("")}
    ${p.move_items.map(k => `<tr><td><span class="blocked">이동</span></td><td>${esc(k.app_name)}</td>
      <td>${esc(k.name)}</td><td>${esc(k.version_label)}</td><td>${fmtBytes(k.size)}</td><td class="muted">${esc(k.dest_rel)}</td></tr>`).join("")}
    ${p.skipped.map(k => `<tr><td class="muted">제외</td><td></td>
      <td>${esc(k.name)}</td><td></td><td></td><td class="muted">${esc(k.reason)}</td></tr>`).join("")}
    </table>
    <p class="row"><button class="primary" id="cleanup-move" ${p.move_items.length ? "" : "disabled"}>
      확인했어요, 옛 버전 ${p.move_items.length}개 백업으로 이동</button>
    <span class="muted">삭제가 아니라 이동이에요. 같은 이름이 백업에 있으면 -2를 붙여 덮어쓰지 않아요.</span></p>`;
  const rp = restorePreview;
  const restore = !rp ? "" : `
    <p><b>복원 미리보기: 백업 zip ${rp.length}개 (${fmtBytes(rp.reduce((n, x) => n + x.size, 0))}) ·
    이름 겹쳐 건너뜀 ${rp.filter(x => x.conflict).length}개</b></p>
    <table><tr><th>파일</th><th>크기</th><th>상태</th></tr>
    ${rp.map(x => `<tr><td>${esc(x.name)}</td><td>${fmtBytes(x.size)}</td>
      <td>${x.conflict ? '<span class="blocked">같은 이름이 있어 건너뜀</span>' : '<span class="ok">복원 가능</span>'}</td></tr>`).join("")}
    </table>
    <p class="row"><button class="primary" id="cleanup-restore" ${rp.some(x => !x.conflict) ? "" : "disabled"}>
      확인했어요, 원래 폴더로 복원</button></p>`;
  return `<div class="card"><h3>옛 버전 정리 (최신만 남기고 백업으로 이동)</h3>
    <p class="muted">앱마다 최신 zip 1개만 zip 폴더에 남기고, 이전 버전은
    zip폴더/backup/앱이름/ 으로 <b>이동</b>해요. 삭제하지 않고, 최신은 절대 이동하지 않아요.
    백업 폴더 안 zip은 스캔에서 제외돼서 새앱/버전으로 다시 인식되지 않아요.
    미리보기를 보고 확인 버튼을 눌러야 이동해요.</p>
    <p class="muted">새 버전이 들어오면 구버전을 백업으로 옮기는 자동 이동은
    설정에서 켜야 동작해요 (지금: <b>${data.settings.auto_move_old_versions ? "켜짐 — 스캔할 때마다 구버전 이동" : "꺼짐 — 감지만 해요"}</b>).
    배포용 폴더와 내부용 폴더(${esc(internalZipDir())})를 각각 정리해요.</p>
    <p class="row"><button id="cleanup-preview">이동 목록 미리보기</button>
    <button id="cleanup-move-now">구버전 백업으로 이동</button>
    <button id="restore-preview">백업에서 복원 미리보기</button></p>
    ${preview}${moveResultsHtml(cleanupResults, "옛 버전 이동 결과")}
    ${restore}${moveResultsHtml(restoreResults, "복원 결과")}</div>`;
}
function folderBackupCard() {
  const p = folderBackupPreview;
  const preview = !p ? "" : `
    <p><b>미리보기: 파일 ${p.file_count}개 · 총 ${fmtBytes(p.total_bytes)} →
    ${esc(p.dest)}</b><br>
    디스크 여유 ${fmtBytes(p.free_bytes)} ·
    ${p.enough ? '<span class="ok">공간 충분해요</span>' : '<span class="blocked">공간이 부족해요</span>'}
    <span class="muted">같은 이름 백업이 있으면 -2를 붙여 새로 만들어요. 원본은 삭제하지 않아요.</span></p>
    <p class="row"><button class="primary" id="folder-backup-run" ${p.enough ? "" : "disabled"}>
      확인했어요, 폴더 통째 백업 실행</button>
    <span class="muted">진행 상황은 아래 알림창에 파일별로 나와요. 취소 버튼으로 멈출 수 있어요.</span></p>`;
  return `<div class="card"><h3>zip 폴더 통째 백업</h3>
    <p class="muted">zip 폴더 전체를 날짜 붙은 백업으로 복사해요
    (예: zip-백업-261222-2330). 위 "옛 버전 정리"와 달라요: 정리는 옛 버전을
    backup/ 안으로 옮겨 폴더를 가볍게 하고, 통째 백업은 원본을 그대로 두고
    복사본을 따로 만들어요. 백업 위치는 설정에서 바꿀 수 있어요
    (지금: ${esc(data.settings.folder_backup_dir || "zip 폴더 옆")}).</p>
    <div class="row"><label style="margin:0">형식</label>
    <select id="folder-backup-format">
      <option value="folder" ${folderBackupFormat === "folder" ? "selected" : ""}>폴더 복사 (기본)</option>
      <option value="zip" ${folderBackupFormat === "zip" ? "selected" : ""}>zip 압축</option>
      <option value="tar" ${folderBackupFormat === "tar" ? "selected" : ""}>tar.gz 압축</option>
    </select>
    <button id="folder-backup-preview">백업 미리보기</button></div>
    ${preview}</div>`;
}

// ---- v13 stepwise pipeline: 확인 -> Forgejo push -> 베타 -> 베타 확인
// -> 메인 -> 열기/실행. Every step is a separate click; nothing chains
// automatically. v52 (Bufflo 2026-12-24 "베타 하지말고 실제빌드
// 진행해서 제일 빨리 빌드 되는걸로"): 베타는 기본 꺼짐이라 단계·일괄
// 모두 베타 없이 실제 메인 빌드(.deb만)부터 바로 가고, 메인 잠금도
// 없다. 설정에서 베타를 켠 경우에만 옛 베타->베타 확인->메인 순서와
// 메인 잠금이 적용된다. State is saved in settings.pipeline_state.
function betaEnabled() { return data.settings.beta_build_enabled === true; }
const PIPE_DIRS = {};
function isWebDeploy(a) {
  // v68: has_deploy alone must not mark a desktop app as web.
  // OMA-Zip ships src-tauri/templates/deploy.sh, which made has_deploy
  // true and disabled every publish button. Only kind/web counts.
  if (a.kind === "web") return true;
  const z = pipeLatestZip(a);
  return !!(z && z.web);
}
let pipeRunning = new Map(); // jobId -> {appId, appName, step, lane}
let pipeJobStep = {}; // jobId -> {appId, step, lane, ok}
let pipeSaveQueue = Promise.resolve();
function jobLane(job) {
  if (job === "server_build" || job === "server_deploy_nfs") return "server";
  if (job === "run_method" || job === "build_zip" || job === "build_appimage") return "pc";
  return "";
}
function laneName(lane) { return lane === "server" ? "서버" : lane === "pc" ? "PC" : ""; }
function activeLaneJob(lane) {
  if (!lane) return null;
  for (const [jobId, meta] of activeJobMeta) if (meta.lane === lane) return {jobId, ...meta};
  return null;
}
function pipeState() {
  try { return JSON.parse(data.settings.pipeline_state || "{}"); } catch { return {}; }
}
// v36 빌드 이력: 기록 키를 앱@버전으로 나눠 버전이 올라가도 옛 이력이
// 숨거나 덮이지 않는다. 옛 키(앱 id만)와 별칭 키(studio json id
// bufflodownloadmanager vs seed id dlmgr, bufflosystem vs system)도
// 찾아 보여준다. 업로드 후 이력이 사라져 보이던 원인이다.
function histNorm(x) { return String(x || "").toLowerCase().replace(/[^a-z0-9]/g, ""); }
function histAliases(a) {
  const out = new Set();
  for (const raw of [a.id, a.name, a.zip_prefix]) {
    const n = histNorm(raw); if (!n) continue;
    out.add(n);
    for (const pre of ["bufflo", "oma"])
      if (n.startsWith(pre) && n.length > pre.length) out.add(n.slice(pre.length));
    // v48: OMA- rename keeps old stage/publish keys visible
    // (bufflozip@... <-> omazip@...).
    if (n.startsWith("oma") && n.length > 3) out.add("bufflo" + n.slice(3));
    if (n.startsWith("bufflo") && n.length > 6) out.add("oma" + n.slice(6));
  }
  return out;
}
function histEntries(state, a) {
  const aliases = histAliases(a), out = [];
  for (const [key, st] of Object.entries(state || {})) {
    if (!st || typeof st !== "object" || st.reset) continue;
    const base = key.split("@")[0];
    if (aliases.has(histNorm(base))) out.push({ key, ...st });
  }
  return out.sort((x, y) => String(y.at || "").localeCompare(String(x.at || "")));
}
// v43: 옛 BuffloMiniPlayer(v4)와 분리본 OMA Mini Player(v1)처럼 이름이
// 비슷한 앱은 화면에서 구분해 보여준다. 섞어서 zip을 가져오지 않는다.
const APP_NO_BY_ALIAS = {"omabookmark":1,"bufflobookmark":1,"bookmark":1,"omabookmark":1,"omabrowser":2,"bufflobrowser":2,"browser":2,"omabrowser":2,"omacapture":3,"bufflocapture":3,"capture":3,"omacapture":3,"omaclip":4,"buffloclip":4,"clip":4,"omaclip":4,"omacommftp":5,"bufflocommftp":5,"commftp":5,"commanderftp":5,"omacommanderftp":5,"bufflocommanderftp":5,"omacommftp":5,"omacommrclone":6,"bufflocommrclone":6,"commrclone":6,"commanderrclone":6,"omacommanderrclone":6,"omacommrclone":6,"omacompare":7,"bufflocompare":7,"compare":7,"omacompare":7,"omaconvert":8,"buffloconvert":8,"convert":8,"omaconvert":8,"omadbclean":9,"bufflodbclean":9,"dbclean":9,"omadbclean":9,"omadlna":10,"bufflodlna":10,"dlna":10,"omadlna":10,"omadock":11,"bufflodock":11,"dock":11,"cdock":11,"omadock":11,"omadownloadmanager":12,"bufflodownloadmanager":12,"downloadmanager":12,"dlmgr":12,"omadlmgr":12,"omadownloadmanager":12,"omadupe":13,"bufflodupe":13,"dupe":13,"omadupe":13,"omaexplorer":14,"buffloexplorer":14,"explorer":14,"omaexplorer":14,"omafastcopy":15,"bufflofastcopy":15,"fastcopy":15,"omafastcopy":15,"omagguf":16,"bufflogguf":16,"gguf":16,"omagguf":16,"omalms":17,"bufflolms":17,"lms":17,"omalms":17,"omaminiinfo":18,"bufflominiinfo":18,"miniinfo":18,"omaminiinfo":18,"omaminiplayer":19,"omaminiplayer":19,"omamp3":20,"bufflomp3":20,"mp3":20,"omamp3":20,"omanet":21,"bufflonet":21,"net":21,"omanet":21,"omanetdrive":22,"bufflonetdrive":22,"netdrive":22,"omanetdrive":22,"omapad":23,"bufflopad":23,"pad":23,"omapad":23,"omapdf":24,"bufflopdf":24,"pdf":24,"omapdf":24,"omarealsearch":25,"bufflorealsearch":25,"realsearch":25,"omarealsearch":25,"omarenamer":26,"bufflorenamer":26,"renamer":26,"omarenamer":26,"omaresizer":27,"buffloresizer":27,"resizer":27,"omaresizer":27,"omascp":28,"buffloscp":28,"scp":28,"omascp":28,"omasitetester":29,"bufflositetester":29,"sitetester":29,"omasitetester":29,"omasonic":30,"bufflosonic":30,"sonic":30,"omasonic":30,"omastartup":31,"bufflostartup":31,"startup":31,"omastartup":31,"omastickymemo":32,"bufflostickymemo":32,"stickymemo":32,"omastickymemo":32,"omasync":33,"bufflosync":33,"sync":33,"omasync":33,"omasystem":34,"bufflosystem":34,"omasystem":34,"omasysteminfo":35,"bufflosysteminfo":35,"systeminfo":35,"omasysteminfo":35,"omatag":36,"bufflotag":36,"tag":36,"omatag":36,"omatorrent":37,"bufflotorrent":37,"torrent":37,"omatorrent":37,"omatree":38,"bufflotree":38,"tree":38,"omatree":38,"omatreesize":39,"bufflotreesize":39,"treesize":39,"omatreesize":39,"omauninstaller":40,"bufflouninstaller":40,"uninstaller":40,"omauninstaller":40,"omavideo":41,"bufflovideo":41,"video":41,"omavideo":41,"omaview":42,"buffloview":42,"view":42,"omaview":42,"omawallpaper":43,"bufflowallpaper":43,"wallpaper":43,"omawallpaper":43,"omawidget":44,"bufflowidget":44,"widget":44,"omawidget":44,"omazip":45,"bufflozip":45,"zip":45,"omazip":45,"omabuildstudio":112,"buildstudio":112,"bufflostudio":101,"studio":101,"studio":101,"bufflobox":102,"box":102,"bufflobox":102,"bufflosrvr":103,"srvr":103,"bufflosrvr":103,"buffloall":104,"buffloall":104,"bufflobuild":105,"bufflobuild":105,"bufflobuildtest":106,"buildtest":106,"bufflobuildtest":106,"bufflodownload":107,"bufflodownload":107,"bufflofiles":108,"bufflofiles":108,"buffloadmin":109,"bufflotreemapadmin":109,"buffloadmin":109,"bufflominiplayer":110,"miniplayer":110,"miniplayer":110,"bufflomusic":111,"music":111,"bufflomusic":111,"bufflobookmarkdocker":151,"bookmarkdocker":151,"omabookmarkdocker":151,"bufflobookmarkdocker":151,"bufflositetesterdocker":152,"sitetesterdocker":152,"omasitetesterdocker":152,"bufflositetesterdocker":152,"bufflomusicdocker":153,"musicdocker":153,"omamusicdocker":153,"bufflomusicdocker":153,"treemap":201,"treemap":201,"musenews":202,"musenews":202,"apt":203,"apt":203,"buffsw":204,"buffswweb":204,"buffsw":204,"onemoreapp":205,"onemoreapp":205,"ifonly":206,"ifonly":206,"forgejo":207,"forgejo":207,"buffloversions":208,"buffloversions":208};
/* v71: 승인 목록 이름 변형 별칭 */ APP_NO_BY_ALIAS["omaftp"]=5;APP_NO_BY_ALIAS["bufflocommanderrclone"]=6;APP_NO_BY_ALIAS["omadownloadmgr"]=12;APP_NO_BY_ALIAS["bufflodlmgr"]=12;APP_NO_BY_ALIAS["downloadmgr"]=12;
function appNo(a) {
  if (!a) return 0;
  if (a.app_no > 0) return a.app_no;
  for (const v of [a.zip_prefix, a.id, a.name]) {
    const n = APP_NO_BY_ALIAS[histNorm(v)];
    if (n) return n;
  }
  return 0;
}
function appNoLabel(a) { const n = appNo(a); return n ? String(n).padStart(3, "0") + " " : ""; }
function appLabel(a) {
  if (!a) return "";
  if (a.id === "miniplayer") return appNoLabel(a) + "BuffloMiniPlayer (옛 미니 플레이어)";
  if (a.id === "omaminiplayer") return appNoLabel(a) + "OMA-MiniPlayer (분리본)";
  // v70: 번호가 신원이다. 화면에도 번호를 같이 보여준다.
  return appNoLabel(a) + (omaDisplayName(a) || a.name || a.id || "");
}
function similarApps(a) {
  const base = histNorm(a.id).replace(/^(bufflo|oma)/, "");
  return data.apps.filter(x => x.id !== a.id &&
    histNorm(x.id).replace(/^(bufflo|oma)/, "") === base);
}
function noLatestZipMsg(a) {
  const sim = similarApps(a).map(x => {
    const z = pipeLatestZip(x);
    return z ? `${appLabel(x)} ${x.latest} zip(${z.name})이 감지돼 있어요. 그 앱을 골라서 눌러주세요.`
             : `${appLabel(x)} ${x.latest}도 따로 있어요.`;
  }).join(" ");
  return `${appLabel(a)} ${a.latest || ""} 최신 zip이 감지 목록에 없어요. ` +
    `빌드·테스트 탭에서 다시 스캔한 뒤 눌러주세요.${sim ? " " + sim : ""}`;
}
function pipeFor(a) {
  const all = pipeState();
  const cur = all[`${a.id}@${a.latest}`];
  if (cur && !cur.reset) return cur;
  // 옛 키/별칭 키에 같은 버전 기록이 있으면 이어서 쓴다.
  const legacy = histEntries(all, a).find(st => st.version === a.latest);
  return legacy || { version: a.latest || "" };
}
function pipeHistoryLine(a) {
  const rows = histEntries(pipeState(), a);
  if (!rows.length) return "";
  const stepName = { checked:"확인", pushed:"Forgejo", beta:"베타", beta_ok:"베타확인", main:"메인" };
  const txt = rows.slice(0, 4).map(st => {
    const done = Object.keys(stepName).filter(k => st[k]).map(k => stepName[k] + "✓").join(" ");
    return `${esc(st.version || "?")} ${done || "기록"}${st.at ? " · " + esc(st.at) : ""}`;
  }).join(" / ");
  return `<p class="muted">빌드 이력: ${txt}</p>`;
}
async function pipeSave(a, patch) {
  // PC/서버 작업이 동시에 끝나도 단계 기록이 서로 덮지 않게 저장만 줄 세운다.
  const task = pipeSaveQueue.then(async () => {
    const all = pipeState();
    all[`${a.id}@${a.latest}`] = { ...pipeFor(a), ...patch, version: a.latest || "",
      at: new Date().toLocaleString("ko-KR",{hour12:false}) };
    data.settings.pipeline_state = JSON.stringify(all);
    await save(); renderTab();
  });
  pipeSaveQueue = task.catch(() => {});
  return task;
}
function pipeUrls(a) {
  // External edition has no built-in internal site addresses.
  return { beta:"", main:a.site || "" };
}
function pipeAppDir(a) {
  // v48: renamed OMA- apps live under their oma zip_prefix folder
  // (src/omazip), matching the detected zip and Forgejo repo name.
  const prefix = histNorm(a.zip_prefix);
  if (prefix.startsWith("oma")) return a.zip_prefix.trim();
  return PIPE_DIRS[a.id] || a.id;
}
function pipeSource(a) {
  const root = (data.settings.source_root || "~/src").replace(/\/$/,"");
  return `${root}/${pipeAppDir(a)}`;
}
function pipeRemoteDir(a) {
  const root = (data.settings.server_source_root || "").replace(/\/$/,"");
  return root ? `${root}/${PIPE_DIRS[a.id] || a.id}` : "";
}
function pipeForgejoUrl(a) {
  // v21: SSH 키/비밀번호/토큰 없이 집 안 NFS 공유 폴더의 bare 저장소로 push한다.
  // 설정에서 Forgejo를 켜고 공유 폴더를 넣은 경우에만 push한다.
  if (!forgejoEnabled()) return ""; const root = (data.settings.forgejo_nfs_path || "").trim().replace(/\/$/,"");
  if (!root) return "";
  return `${root}/${pipeAppDir(a)}.git`;
}
function zipBaseNorm(name) {
  // Filename base without date/version: omazip-261224-v30.zip -> omazip.
  return histNorm(String(name || "").replace(/\.zip$/i, "")
    .replace(/[-_. ]?(?:\d{6}|\d{8})?[-_. ]?[vV]\d+(?:\.\d+){0,2}(?:[-_. ].*)?$/, "")
    .replace(/[-_. ]\d{1,4}$/, ""));
}
function pipeLatestZip(a) {
  // v41: version may come from the studio json inside the zip when
  // the filename carries none; bundle-inner rows count like real zips.
  // v48: also match by filename base / aliases, so a detected zip is
  // found even when its row still carries the pre-rename app id
  // (bufflozip) while the entry is already omazip, or vice versa.
  const aliases = histAliases(a);
  const versionOk = z => !z.blocked &&
    (zipVersionNum(z.name) ?? deliveryNum(z.version_label)) !== null &&
    ((zipVersionNum(z.name) ?? deliveryNum(z.version_label)) === latestNum(a) ||
     (zipVersionNum(z.name) ?? deliveryNum(z.version_label)) === REAL_EXACT[a.id]);
  return zips.find(z => z.app_id === a.id && versionOk(z))
    || zips.find(z => versionOk(z) &&
      (aliases.has(histNorm(z.app_id)) || aliases.has(zipBaseNorm(z.name))));
}
// v41: an app zip inside a bundle (분리본-5개 등) is extracted into
// the zip folder only when Bufflo clicks a step/run button.
async function zipFilePath(z) {
  if (!z || !z.bundle_inner) return z ? z.path : "";
  log(`[묶음] ${z.name}을(를) zip 폴더에 풀어요 (버튼을 눌러서 실행해요)`);
  const p = await invoke("extract_bundle_zip", { bundlePath: z.path,
    innerName: z.bundle_inner, destDir: data.settings.zip_dir });
  z.path = p; z.bundle_inner = "";
  log(`[묶음] 풀었어요: ${p}`);
  return p;
}
function pipelineCard(a) {
  const st = pipeFor(a), urls = pipeUrls(a), web = isWebDeploy(a);
  const runningJobs = [...pipeRunning.values()];
  const running = runningJobs.some(x => x.appId === a.id);
  const pcJob = activeLaneJob("pc"), serverJob = activeLaneJob("server");
  const betaLaneBusy = web ? !!serverJob : !!pcJob;
  const mainLaneBusy = web ? !!serverJob : !!pcJob;
  const laneStatus = [pcJob ? `PC 빌드 중: ${pcJob.appName}` : "PC 빌드 비어 있음",
    serverJob ? `서버 빌드 중: ${serverJob.appName}` : "서버 빌드 비어 있음"].join(" · ");
  const mark = ok => ok ? '<span class="ok">완료</span>' : '<span class="muted">대기</span>';
  const step = (n, title, desc, btn, ok, disabled, extra="") => `
    <div class="pipe-step ${ok?"done":""}"><div class="pipe-n">${ok?"✓":n}</div>
      <div class="pipe-body"><b>${title}</b> ${mark(ok)}<div class="muted">${desc}</div>${extra}</div>
      ${btn ? `<button class="primary" data-pipe="${btn}" ${disabled||running?"disabled":""}>${title}</button>` : ""}</div>`;
  const beta = betaEnabled();
  // v52: 베타 꺼짐(기본)이면 베타·베타 확인 단계를 아예 빼고 메인
  // 잠금도 없다. 켠 경우에만 옛 순서 그대로다.
  const mainLocked = beta && !st.beta_ok;
  let n = 0;
  const steps = [
    step(++n,"확인", beta ? "소스 git 상태와 베타/메인/Forgejo 응답을 보기만 해요."
      : "소스 git 상태와 메인/Forgejo 응답을 보기만 해요.","check",st.checked,false),
    step(++n,"Forgejo push", pipeForgejoUrl(a) ? esc(pipeForgejoUrl(a))+" · NFS 공유 폴더로 push해요(SSH 키·비밀번호·토큰 없음). git 저장소가 아니어도 준비부터 자동으로 해요." : "설정에서 Forgejo를 켜고 공유 저장소 폴더를 넣어야 해요.","push",st.pushed,!pipeForgejoUrl(a),
      `<div class="row" style="margin-top:6px"><button data-pipe="git-prep" ${!pipeForgejoUrl(a)||running?"disabled":""}>git 준비만 먼저</button></div>`),
  ];
  if (beta) {
    steps.push(step(++n, web?"베타 빌드·배포":"베타 빌드·실행", web?"PC에서 누르면 NFS 큐로 최신 zip을 서버에 보내 서버가 deploy.sh beta를 실행해요. PC에서는 실행 안 해요(SSH 키·비밀번호·토큰 없음).":"Ubuntu .deb만 빠르게 빌드하고 .deb 안 실행 파일로 테스트해요(AppImage 포장 없음). 화면을 닫으면 단계가 완료돼요. 서버에서 빌드해 .deb만 가져올 수도 있어요(NFS, SSH 키 없음).","beta",st.beta,betaLaneBusy,
      web?"":`<div class="row" style="margin-top:6px"><button data-pipe="server-beta" ${running||serverJob?"disabled":""}>서버에서 빌드 (베타)</button></div>`));
    steps.push(step(++n,"베타 확인", web?"베타 주소를 열고 직접 본 뒤 확인 버튼을 눌러요.":"실행 화면을 직접 본 뒤 확인 버튼을 눌러요. 베타 .deb가 Ubuntu 게시 파일이에요.",null,st.beta_ok,!st.beta,
      `<div class="row" style="margin-top:6px">${urls.beta?`<button data-pipe="open-beta">베타 열기</button>`:""}
       <button data-pipe="beta-ok" ${!st.beta||running?"disabled":""}>베타 확인했음</button></div>`));
  }
  steps.push(step(++n, web?"메인 빌드·배포":"메인 빌드·설치 (.deb만)",
    mainLocked ? "베타 확인 후에만 눌러져요."
      : web ? "PC에서 누르면 NFS 큐로 서버가 deploy.sh main을 실행해요."
      : "실제 메인 빌드예요. Ubuntu .deb만 가장 빠르게 만들어 ~/.local에 설치해요(sudo 없음). AppImage는 안 만들어요.",
    "main", st.main, mainLocked || mainLaneBusy,
    web?"":`<div class="row" style="margin-top:6px"><button data-pipe="server-main" ${mainLocked||running||serverJob?"disabled":""}>서버에서 빌드 (메인)</button></div>`));
  steps.push(step(++n, web?"메인 열기":"실행 확인", web?esc(urls.main||"메인 주소 미정"):"설치된 앱(~/.local)을 직접 실행해 확인해요. 그다음 업로드 탭에서 Ubuntu(.deb) 먼저 게시하고, AppImage는 최종 때만 빌드·게시해요.", web?"open-main":null, st.main, !st.main || (web && !urls.main)));
  return `<div class="card pipe-card"><h3>단계적 배포 — ${esc(appLabel(a))} ${esc(a.latest||"")}</h3>
    <p class="muted">한 단계씩 클릭해야 다음으로 가요. 자동 실행·자동 메인 배포 없음.
    ${beta ? (web ? `서버 ${esc(data.settings.server_host||"")} · 베타 ${esc(urls.beta||"주소 미정")} · 메인 ${esc(urls.main||"주소 미정")}`
          : "데스크탑 베타·메인은 Ubuntu 빠른 빌드(.deb만)예요. AppImage 포장은 최종 배포 때만 해요.")
      : (web ? `베타 없이 메인 배포부터 바로 해요 (베타는 설정에서 켠 경우에만). 서버 ${esc(data.settings.server_host||"")} · 메인 ${esc(urls.main||"주소 미정")}`
          : "베타 없이 실제 메인 빌드(.deb만)부터 바로 해요. 베타는 설정에서 켠 경우에만 해요. AppImage 포장은 최종 배포 때만 해요.")}
    ${st.at ? `· 마지막 단계 ${esc(st.at)}` : ""}</p>
    ${steps.join("")}
    ${web ? "" : pipeHistoryLine(a)}
    <p class="row"><button id="pipe-cancel" ${running?"":"disabled"}>실행 중인 단계 취소</button>
    <button data-pipe="reset" ${running?"disabled":""}>이 버전 단계 초기화</button>
    <span class="muted">${esc(laneStatus)}. PC 1개와 서버 1개는 동시에 돼요. 같은 앱 단계는 한 번에 하나만 돼요. 서버 빌드는 NFS 큐로 요청하고 결과 .deb를 가져와요(SSH 키·비밀번호·토큰 없음).</span></p></div>`;
}
async function runPipeJob(a, stepName, job, args) {
  if (!invoke) { log("(샘플 화면) 단계 실행은 실제 앱에서 돼요"); return; }
  const lane = jobLane(job);
  const sameApp = [...pipeRunning.values()].find(x => x.appId === a.id);
  if (sameApp) { log(`${a.name} 단계가 이미 실행 중이에요. 같은 앱은 한 번에 하나만 돼요.`); return; }
  const busy = activeLaneJob(lane);
  if (busy) { log(`${laneName(lane)} 빌드가 이미 실행 중이에요: ${busy.appName}. ${lane === "pc" ? "서버" : "PC"} 빌드는 따로 시작할 수 있어요.`); return; }
  const jobId = `${job}-${Date.now()}-${++jobSeq}`;
  const meta = { appId:a.id, appName:a.name, step:stepName, lane };
  pipeRunning.set(jobId, meta);
  activeJobs.set(jobId, `pipe:${a.id}:${stepName}`);
  activeJobMeta.set(jobId, meta);
  pipeJobStep[jobId] = { ...meta, ok:false };
  renderTab();
  try { await invoke("run_job", { job, args, jobId }); }
  catch (e) { activeJobs.delete(jobId); activeJobMeta.delete(jobId); delete pipeJobStep[jobId];
    pipeRunning.delete(jobId); log(`[실패] ${e}`); renderTab(); }
}

// v50: OMA- 전체 일괄 빌드·배포. Bufflo가 미리보기를 보고 [전부 실행]을
// 눌러야 시작한다(자동 실행 없음). 앱을 순서대로 하나씩 처리하고,
// 실패한 앱은 이유를 기록하고 다음 앱으로 계속 간다. 이미 완료된
// 단계는 건너뛴다. buffsw는 대기함까지만(공개 승인은 Bufflo),
// OneMoreApp은 올리기까지만(게시는 관리자에서 Bufflo) 한다.
// v52: 베타 기본 꺼짐 — 일괄은 베타 없이 실제 메인 빌드(.deb만,
// AppImage 없음)부터 바로 간다. 베타는 설정에서 켠 경우에만 낀다.
// 이미 빌드 완료 기록이 있거나 기록된 .deb(v51)가 그대로 쓸 수
// 있으면 재빌드하지 않고 건너뛴다(변경 없는 앱 재빌드 금지).
let batchPreview = null; // [{app, steps:[{key,label,run,skipReason}]}]
let batchState = null; // {running,cancel,total,done,current,results:[]}
let jobWaiters = {}; // jobId -> resolve({ok})
function batchSteps() {
  const steps = [];
  if (forgejoEnabled()) steps.push(["push", "Forgejo push"]);
  if (betaEnabled()) steps.push(["beta", "베타 빌드"]);
  steps.push(["main", "메인 빌드 (.deb만)"]);
  if (githubUploadEnabled()) steps.push(["publish", "GitHub 게시"]);
  return steps;
}
function batchOrderText() {
  return batchSteps().map(([, label]) => label).join(" → ");
}
function batchApps() {
  return visibleApps().filter(a => appGroup(a) === "release" &&
    hasRealZip(a) && !isWebDeploy(a));
}
function batchPlanFor(a, recordedDeb = "") {
  const st = pipeFor(a), pst = publishCurrent(a) || {};
  const pdetail = String(pst.detail || "");
  const ghDone = !!pst.github_url || pdetail.includes("GitHub 완료");
  const relDone = !!pst.release_url || pdetail.includes("Releases 완료");
  const inboxDone = !!pst.inbox_path || pdetail.includes("대기함 완료");
  const pubDone = pst.state === "success" || (ghDone && relDone);
  // v52: 메인 완료 기록이 없어도 기록된 .deb가 그대로 게시 가능하면
  // 빌드 완료로 보고 재빌드하지 않는다.
  const debSkip = !st.main && !!recordedDeb;
  // v66: 게시할 버전인데 쓸 .deb 기록이 없으면 메인 완료 기록이
  // 있어도(옛 버전 빌드 등) 메인 빌드를 다시 해서 게시로 잇는다.
  // 예: OMA-Zip v29 게시됨·v30 미게시인데 v30 .deb가 없어 게시가 멈춤.
  const needBuildForPublish = !pubDone && !recordedDeb;
  const done = { push: !!st.pushed, beta: !!st.beta,
    main: (!!st.main || debSkip) && !needBuildForPublish,
    publish: pubDone };
  return batchSteps().map(([key, label]) => ({ key, label,
    run: !done[key],
    skipReason: !done[key] ? ""
      : (key === "main" && debSkip)
        ? "빌드 완료 .deb 기록 있음 · 재빌드 안 함" : "이미 완료" }));
}
// v52 미리보기: 앱마다 기록된 .deb가 있는지 먼저 확인해(파일 읽기만,
// 빌드 아님) 재빌드할 앱과 건너뛸 앱을 미리보기에서 갈라 보여준다.
async function batchMakePreview() {
  normalizeZipRows(); // v65: 옛 zip이 최신 판정을 흐리지 않게
  ensureOmaZipApp(); // v63: 미리보기 직전에도 한 번 더 고정
  normalizeZipRows();
  const apps = batchApps();
  return Promise.all(apps.map(async a => {
    let recordedDeb = "";
    if (invoke) { // v66: 메인 기록 있어도 .deb 실물 확인
      try {
        recordedDeb = await invoke("recorded_deb_path", {
          appId: a.id, appName: a.name, version: effLatest(a),
          zipPath: (pipeLatestZip(a) || {}).path || "" }) || "";
      } catch { recordedDeb = ""; }
    }
    return { app: a, steps: batchPlanFor(a, recordedDeb) };
  }));
}
function batchCard() {
  const beta = betaEnabled();
  // 개수 기준은 실행할 앱 개수 하나로 통일한다(대상/제외 개수 표시 금지).
  const runRows = batchPreview ? batchPreview.filter(r => r.steps.some(x => x.run)) : null;
  const runN = (batchState && batchState.running) ? batchState.total : (runRows ? runRows.length : null);
  const head = `<div class="card"><h3>전체 일괄 빌드·게시</h3>
    <p class="muted">배포용 앱 기준이에요. ${runN === null ? "실행할 단계가 있는 배포용 앱만" : `실행할 앱 ${runN}개를`} 순서대로 하나씩
    ${esc(batchOrderText())}까지 해요.
    ${beta ? "베타 확인은 [전부 실행] 클릭으로 대신해요(미리보기에서 확인한 것으로 쳐요)."
           : "베타 없이 실제 메인 빌드(.deb만, AppImage 없음)부터 바로 해요. 베타는 설정에서 켠 경우에만 해요."}
    Forgejo 단계는 설정에서 Forgejo를 켠 경우에만, GitHub 게시 단계는 설정에서 GitHub 업로드를 켠 경우에만 들어가요.
    이미 완료된 단계와 빌드 완료 .deb 기록이 있는 앱은 재빌드하지 않고 건너뛰고,
    실패한 앱은 이유를 기록하고 다음 앱으로 계속 가요.
    미리보기를 보고 [전부 실행]을 눌러야 시작해요. 자동 실행은 없어요.</p>`;
  if (batchState && batchState.running) {
    const s = batchState;
    return head + `<p><b>진행 중: ${s.done}/${s.total} 완료 · 현재 ${esc(s.current || "-")} · 남은 ${s.total - s.done}개</b></p>
      <div style="background:var(--border,#ddd);height:10px;border-radius:5px"><div style="background:var(--accent,#b07d4f);height:10px;border-radius:5px;width:${s.total ? Math.round(s.done / s.total * 100) : 0}%"></div></div>
      <p class="row"><button id="batch-cancel" ${s.cancel ? "disabled" : ""}>${s.cancel ? "취소 예약됨 (현재 앱 끝나면 멈춤)" : "취소 (현재 앱 끝나면 멈춤)"}</button></p>
      ${batchResultsTable(s.results)}</div>`;
  }
  let body = `<p class="row"><button class="primary" id="batch-preview">일괄 미리보기</button></p>`;
  if (batchPreview) {
    body += `<p>실행할 앱 ${runN}개</p>
      <table><tr><th>앱</th><th>버전</th><th>현재 단계</th><th>실행할 단계</th></tr>
      ${runRows.map(r => `<tr><td>${esc(appLabel(r.app))}</td><td>${esc(effLatest(r.app))}</td>
        <td>${r.steps.filter(x => !x.run).map(x => x.label + "✓" +
          (x.skipReason && x.skipReason !== "이미 완료" ? ` (${esc(x.skipReason)})` : "")).join(" ") || "없음"}</td>
        <td>${r.steps.filter(x => x.run).map(x => x.label).join(" → ")}</td></tr>`).join("")}
      </table>
      <p class="row"><button class="primary" id="batch-run" ${runN ? "" : "disabled"}>전부 실행 (${runN}개 앱)</button></p>
      ${(() => { const doneRows = batchPreview.filter(r => !r.steps.some(x => x.run));
        return doneRows.length ? `<p class="muted">이미 전부 완료돼서 실행 목록에 안 나오는 앱: ${doneRows.map(r => esc(appLabel(r.app)) + " " + esc(effLatest(r.app))).join(", ")}</p>` : ""; })()}`;
  }
  if (batchState && batchState.results.length) {
    const ok = batchState.results.filter(r => r.ok);
    const bad = batchState.results.filter(r => !r.ok);
    body += `<h4>일괄 결과 요약</h4>
      <p>실행한 앱 ${batchState.total}개<br>
      성공 ${ok.length}개${ok.length ? ": " + ok.map(r => esc(r.name)).join(", ") : ""}<br>
      실패 ${bad.length}개${bad.length ? ": " + bad.map(r => esc(r.name) + " (" + esc(r.reason) + ")").join(", ") : ""}${(batchState.doneNames || []).length ? `<br>이미 전부 완료돼서 실행 목록에 안 나온 앱: ${batchState.doneNames.map(esc).join(", ")}` : ""}</p>
      ${bad.length ? '<p class="muted">실패한 앱은 이유를 고친 뒤 다시 일괄 실행하면 완료된 단계는 건너뛰어요.</p>' : ""}
      ${batchResultsTable(batchState.results)}`;
  }
  return head + body + `</div>`;
}
function batchResultsTable(results) {
  if (!results.length) return "";
  return `<table><tr><th>앱</th><th>결과</th><th>단계별</th></tr>
    ${results.map(r => `<tr><td>${esc(r.name)} ${esc(r.version || "")}</td>
      <td>${r.ok ? '<span class="ok">성공</span>' : '<span class="blocked">실패</span>'}</td>
      <td>${esc(r.detail || "")}</td></tr>`).join("")}</table>`;
}
// 일괄 실행 핵심: executor(app, stepKey) -> {ok, reason}. 실패하면 그 앱의
// 남은 단계를 건너뛰고 다음 앱으로 간다. 취소는 앱 사이에서 확인한다.
async function batchExecute(rows, executor, hooks = {}) {
  const results = [];
  for (const row of rows) {
    if (hooks.shouldCancel && hooks.shouldCancel()) break;
    if (hooks.onApp) hooks.onApp(row.app);
    const detail = [];
    let ok = true, reason = "";
    for (const step of row.steps) {
      if (!step.run) {
        detail.push(step.label + " 건너뜀" +
          (step.skipReason && step.skipReason !== "이미 완료"
            ? ` (${step.skipReason})` : ""));
        continue;
      }
      // v52: 미리보기 뒤 설정을 껐어도 베타는 실행하지 않는다.
      if (step.key === "beta" && !betaEnabled()) {
        detail.push(step.label + " 건너뜀 (베타 설정 꺼짐)"); continue;
      }
      const r = await executor(row.app, step.key);
      if (r && r.ok && r.skipped) detail.push(step.label + " 건너뜀 (" + r.skipped + ")");
      else if (r && r.ok) detail.push(step.label + " 완료");
      else { ok = false; reason = (r && r.reason) || (step.label + " 실패");
        detail.push(step.label + " 실패: " + reason); break; }
    }
    results.push({ name: appLabel(row.app), version: effLatest(row.app),
      ok, reason, detail: detail.join(" · ") });
    if (hooks.onDone) hooks.onDone(results);
  }
  return results;
}
function batchWaitJob(jobId) {
  return new Promise(resolve => { jobWaiters[jobId] = resolve; });
}
async function batchRunJob(a, stepKey, job, args) {
  // 기존 단계/게시 기록 경로(pipeJobStep/publishJobApp)를 그대로 타서
  // 완료 기록이 앱별 단계와 똑같이 남는다.
  const lane = jobLane(job);
  const busy = activeLaneJob(lane);
  if (busy) return { ok: false, reason: `${laneName(lane)} 빌드가 이미 실행 중: ${busy.appName}` };
  const jobId = `${job}-${Date.now()}-${++jobSeq}`;
  const meta = { appId: a.id, appName: a.name, step: stepKey, lane };
  if (["push", "beta", "main"].includes(stepKey)) {
    pipeRunning.set(jobId, meta); pipeJobStep[jobId] = { ...meta, ok: false };
  }
  if (stepKey === "publish")
    publishJobApp[jobId] = { appId: a.id, version: effLatest(a), dry: false,
      ok: false, detail: "", artifactKind: "ubuntu" };
  activeJobs.set(jobId, `batch:${a.id}:${stepKey}`);
  activeJobMeta.set(jobId, meta);
  const done = batchWaitJob(jobId);
  try { await invoke("run_job", { job, args, jobId }); }
  catch (e) { delete jobWaiters[jobId]; activeJobs.delete(jobId);
    activeJobMeta.delete(jobId); pipeRunning.delete(jobId);
    delete pipeJobStep[jobId]; delete publishJobApp[jobId];
    return { ok: false, reason: String(e && e.message || e) }; }
  const r = await done;
  return r && r.ok ? { ok: true } : { ok: false, reason: (r && r.reason) || "작업 실패 (로그 확인)" };
}
async function batchStep(a, key) {
  const s = data.settings, z = pipeLatestZip(a);
  if (!z) return { ok: false, reason: "최신 zip 감지 안 됨" };
  if (z.bundle_inner) { try { await zipFilePath(z); }
    catch (e) { return { ok: false, reason: String(e && e.message || e) }; } }
  if (key === "push") {
    if (!pipeForgejoUrl(a)) return { ok: false, reason: "Forgejo 설정 꺼짐 또는 공유 저장소 폴더 없음" };
    return batchRunJob(a, "push", "forgejo_push",
      [pipeSource(a), pipeForgejoUrl(a), effLatest(a), z.path, (s.forgejo_owner || "").trim()]);
  }
  if (key === "beta") {
    if (!betaEnabled()) return { ok: true, skipped: "베타 설정 꺼짐" };
    const m = (z.methods || []).find(x => x.group === "BuildTest" && x.confirm !== "main")
      || (z.methods || []).find(x => x.confirm !== "main");
    if (!m) return { ok: false, reason: "실행 방법을 못 찾음" };
    const r = await batchRunJob(a, "beta", "run_method", [z.path, s.build_dir, m.id, a.id, effLatest(a), a.name]);
    if (r.ok) await pipeSave(a, { beta_ok: true }); // 전부 실행 클릭이 베타 확인을 대신
    return r;
  }
  if (key === "main") {
    // v52: 베타 꺼짐(기본)이면 베타 확인 잠금이 없어 바로 실제 빌드.
    // 이미 빌드 완료 .deb 기록이 있으면 재빌드하지 않고 게시로 간다
    // (베타를 켜서 방금 베타 .deb를 만든 경우도 같은 .deb 재사용).
    try {
      const recordedDeb = await invoke("recorded_deb_path", {
        appId: a.id, appName: a.name, version: effLatest(a),
        zipPath: z.path || "" });
      if (recordedDeb) {
        log(`[일괄] ${appLabel(a)} 빌드 완료 .deb 기록이 있어 재빌드 안 해요: ${recordedDeb}`);
        return { ok: true, skipped: "빌드 완료 .deb 기록 있음 · 재빌드 안 함" };
      }
    } catch { /* 기록 확인 실패면 그냥 빌드한다 */ }
    if (betaEnabled() && !pipeFor(a).beta_ok) await pipeSave(a, { beta_ok: true });
    return batchRunJob(a, "main", "build_zip", [z.path, s.build_dir, a.id, effLatest(a), a.name]);
  }
  if (key === "publish") {
    if (!githubUploadEnabled()) return { ok: false, reason: "GitHub 업로드 설정 꺼짐" };
    if (!tools.gh) return { ok: false, reason: "gh 명령 없음" };
    const pst = publishCurrent(a) || {}, pd = String(pst.detail || "");
    const gh = !!pst.github_url || pd.includes("GitHub 완료") ? "0" : "1";
    const rel = !!pst.release_url || pd.includes("Releases 완료") ? "0" : "1";
    const sw = "0"; // 외부용: 내부 대기함 등록 없음
    await publishSave(a, { state: "publishing", detail: "일괄 게시 시작" });
    const r = await batchRunJob(a, "publish", "github_publish", [
      a.id, a.name, a.kind, effLatest(a), z.path, s.build_dir,
      s.source_root || "~/src", s.github_org || "",
      (a.design || "").split("\n")[0] || "", gh, rel, sw, "0", "ubuntu"]);
    const after = publishCurrent(a) || {};
    if (after.state === "success") return { ok: true };
    if (after.state === "partial")
      return { ok: false, reason: after.github_reason || after.release_reason || "일부 게시 (대기함은 완료)" };
    return r.ok ? { ok: true } : r;
  }
  return { ok: false, reason: "알 수 없는 단계 " + key };
}
async function batchRunAll() {
  if (!invoke || !batchPreview || (batchState && batchState.running)) return;
  const rows = batchPreview.filter(r => r.steps.some(x => x.run));
  if (!rows.length) return;
  if (!confirm(`배포용 앱 ${rows.length}개를 전부 실행할까요?\n순서: ${batchOrderText()}\n${betaEnabled() ? "" : "베타 없이 실제 메인 빌드(.deb만)부터 바로 해요.\n"}이미 완료된 단계와 빌드 완료 .deb 기록이 있는 앱은 재빌드하지 않고 건너뛰고, 실패한 앱은 다음 앱으로 계속 가요.`)) return;
  const doneNames = batchPreview.filter(r => !r.steps.some(x => x.run))
    .map(r => `${appLabel(r.app)} ${effLatest(r.app)}`);
  batchState = { running: true, cancel: false, total: rows.length, done: 0, doneNames,
    current: "", results: [] };
  renderTab();
  const results = await batchExecute(rows, async (a, key) => {
    log(`[일괄] ${appLabel(a)} ${effLatest(a)} ${key} 시작`);
    const r = await batchStep(a, key);
    log(`[일괄] ${appLabel(a)} ${key} ${r.ok ? "완료" : "실패: " + r.reason}`);
    return r;
  }, { shouldCancel: () => batchState.cancel,
    onApp: a => { batchState.current = appLabel(a); renderTab(); },
    onDone: rs => { batchState.results = rs; batchState.done = rs.length; renderTab(); } });
  batchState = { running: false, cancel: batchState.cancel, total: rows.length, doneNames,
    done: results.length, current: "", results };
  batchPreview = await batchMakePreview();
  const okN = results.filter(r => r.ok).length;
  log(`[일괄] 끝: 성공 ${okN}개 · 실패 ${results.length - okN}개${batchState.cancel ? " · 취소로 멈춤" : ""}.`);
  renderTab();
}

function tabBuild(a) {
  if (!a) return `${batchCard()}<div class="card"><h3>빌드 · 테스트</h3>
    <p class="muted">앱 목록이 비어 있어요. 다시 스캔하면 zip 폴더에 남은
    새 이름 zip만 인식해요.</p>
    <p class="row"><button class="primary" id="scan2">다시 스캔</button>
    <span class="muted">${scanStatsLine()}</span></p></div>
    ${freshCard()}`;
  return `${batchCard()}${pipelineCard(a)}<div class="card"><h3>빌드 · 테스트</h3>
    <p class="muted">배포용 zip 폴더: ${esc(data.settings.zip_dir)} · 내부용 zip 폴더: ${esc(internalZipDir())} · 빌드 폴더: ${esc(data.settings.build_dir)}/&lt;zip이름&gt;<br>
    감지만 해요. zip마다 드롭다운에서 실행 방법을 고르고 실행을 눌러야 시작해요.<br>
    zip 인식은 파일명과 zip 안 studio json 둘 다로 해요. studio json이 없어도
    파일명(예: 이름-YYMMDD-v10.zip)으로 새앱/버전업을 인식하고, 이름의 대소문자·하이픈 차이는 무시해요.
    인식 실패는 아래에 이유와 같이 나와요.<br>
    드롭다운에는 BuildTest 방식과 zip 안에 실제로 있는 빌드·실행 방법 전부
    (스크립트, deploy 베타/메인, cargo, README 명령, AppImage 등)가 나와요.
    마지막 고른 방법은 앱별로 저장돼요.</p>
    <p class="row"><button class="primary" id="scan2">다시 스캔</button>
    <button id="toggle-zips">${showAllZips?"선택 앱 zip만 보기":"전체 zip 보기"}</button>
    <span class="muted">${scanStatsLine()} · 실행 가능 ${zips.filter(z=>!z.blocked&&(z.methods||[]).length).length}개 · cargo ${tools.cargo?"있음":"없음"} · unzip ${tools.unzip?"있음":"없음"}</span></p>
    ${zipRows(a)}</div>
    ${failuresCard()}
    ${freshCard()}
    ${cleanupCard()}
    ${folderBackupCard()}`;
}

// v17 GitHub 게시 상태 (BuffloBuild v41 이식): 앱·버전별로 마지막 결과를
// settings.github_publish_state(SQLite)에 남겨 다시 켜도 보인다.
let publishJobApp = {}; // jobId -> {appId, version, dry, ok, detail}
function publishState() {
  try { return JSON.parse(data.settings.github_publish_state || "{}"); } catch { return {}; }
}
async function publishSave(a, patch) {
  const all = publishState();
  const key = `${a.id}@${a.latest}`;
  all[key] = { ...(all[key] || {}), ...patch, version: a.latest || "",
    at: new Date().toLocaleString("ko-KR",{hour12:false}) };
  data.settings.github_publish_state = JSON.stringify(all);
  await save();
}
function publishCurrent(a) {
  const rows = histEntries(publishState(), a).filter(st => st.state);
  return rows.find(x => x.version === a.latest) || null;
}
function publishBadge(a) {
  const rows = histEntries(publishState(), a).filter(st => st.state);
  const st = rows.find(x => x.version === a.latest) || rows[0];
  const hist = rows.length > 1
    ? `<br><span class="muted">게시 이력: ${rows.slice(0, 4).map(x =>
        `${esc(x.version || "?")} ${esc(x.state)}${x.at ? " · " + esc(x.at) : ""}`).join(" / ")}</span>` : "";
  if (!st) return '<span class="muted">아직 게시 안 함</span>';
  if (st.version && st.version !== a.latest)
    return `최신 버전 <b>${esc(a.latest||"")}</b> · 게시된 버전 <b>${esc(st.version)}</b> · <span class="blocked">새 버전 미게시</span><br><span class="muted">버전업은 이미 됐어요. 아래 게시 버튼을 눌러야 게시된 버전이 ${esc(a.latest||"")}로 올라가요.</span>${hist}`;
  const label = {success:"게시 완료",partial:"일부 게시",failed:"게시 실패",publishing:"게시 중"}[st.state] || st.state;
  const links = [st.github_url?`<a href="${esc(st.github_url)}" target="_blank">GitHub</a>`:"",
    st.release_url?`<a href="${esc(st.release_url)}" target="_blank">Releases</a>`:""].filter(Boolean).join(" · ");
  const reasons = [st.github_reason?`GitHub 이유: ${esc(st.github_reason)}`:"",
    st.release_reason?`Releases 이유: ${esc(st.release_reason)}`:""].filter(Boolean).join("<br>");
  return `${esc(label)} ${esc(st.version||"")} · ${esc(st.at||"")}${st.detail?` · ${esc(st.detail)}`:""}${links?` · ${links}`:""}${reasons?`<br><span class="blocked">${reasons}</span>`:""}${st.inbox_path?`<br><span class="muted">대기함 완료: ${esc(st.inbox_path)} (다시 게시해도 중복 안 쌓여요)</span>`:""}${hist}`;
}

function tabUpload(a) {
  // 릴리스 파일은 기록된 최신 버전과 정확히 같은 zip만 써요.
  const latestZip = pipeLatestZip(a);
  const org = data.settings.github_org || "";
  const web = isWebDeploy(a);
  // v43 재시도: 같은 버전에서 이미 완료된 단계는 기본으로 끈다.
  // 대기함만 완료됐으면 GitHub/Releases만 다시 시도한다.
  const pst = publishCurrent(a) || {};
  const pdetail = String(pst.detail || "");
  const ghDone = !!pst.github_url || pdetail.includes("GitHub 완료");
  const relDone = !!pst.release_url || pdetail.includes("Releases 완료");
  const inboxDone = !!pst.inbox_path || pdetail.includes("대기함 완료");
  return `<div class="card"><h3>업로드 / 게시</h3>
    <p class="muted">자동 게시 없음. 게시는 Bufflo가 버튼을 눌러야 해요. ${betaEnabled() ? "웹서비스는 베타 먼저 확인한 뒤 메인이에요." : "베타 없이 메인부터 바로 해요 (베타는 설정에서 켠 경우에만)."}</p>
    <h3>GitHub 게시 — 소스 → Releases</h3>
    ${githubUploadEnabled() ? "" : '<p class="blocked">GitHub 업로드가 꺼져 있어요. 설정에서 GitHub 업로드를 켜야 게시 버튼이 켜져요. 기능은 그대로 있어요.</p>'}
    <p class="muted">BuffloBuild 게시 기능을 Studio에 합쳤어요. <b>빌드 따로, 게시 따로</b>예요.
    게시 버튼은 절대 빌드하지 않고, 고른 파일(Ubuntu .deb/AppImage)이 없으면 먼저 빌드하라고 멈춰요. 파일명 버전이 최신 버전과 같으면 zip보다 오래돼도 게시돼요.
메인 단계가 만든 .deb(베타를 켠 경우 베타 .deb도 같은 게시 파일)로 <b>1 Ubuntu 먼저</b> 올리고, AppImage는 최종 배포 때만 아래 <b>AppImage 빌드 (최종만)</b>으로 만들어 <b>2 AppImage 나중</b>으로 같은 Releases에 붙여요.
    순서: ① GitHub ${org ? "조직("+esc(org)+")" : "계정"} 저장소 생성·소스 push ② Releases에 고른 파일 첨부
    gh 로그인(gh auth login)만 쓰고 Studio에 토큰·비밀번호를 저장하지 않아요.</p>
    <p>${publishBadge(a)}</p>
    <p class="row">
      <label><input type="checkbox" id="pub-gh" ${ghDone?"":"checked"}> GitHub 소스${ghDone?" (이미 완료)":""}</label>
      <label><input type="checkbox" id="pub-rel" ${relDone?"":"checked"}> Releases 파일${relDone?" (이미 완료)":""}</label>
      <label><input type="checkbox" id="pub-dry"> 미리보기만 (실제로 안 올림)</label>
    </p>
    <p class="row">
      <button class="primary" id="build-then-publish" ${(!githubUploadEnabled()||!tools.gh||web||!latestZip)?"disabled":""}>메인 빌드 (.deb) 후 게시</button>
      <button class="primary" data-gh-publish="ubuntu" ${(!githubUploadEnabled()||!tools.gh||web||!latestZip)?"disabled":""}>1 Ubuntu 먼저 게시 (.deb)</button>
      <button id="build-appimage-final" ${(web||!latestZip)?"disabled":""}>AppImage 빌드 (최종만)</button>
      <button class="primary" data-gh-publish="appimage" ${(!githubUploadEnabled()||!tools.gh||web||!latestZip)?"disabled":""}>2 AppImage 나중 게시</button>
      <button id="job-cancel2">실행 중인 게시 취소</button>
      ${web?'<span class="muted">웹서비스는 빌드·테스트 탭 단계 배포로 해요</span>':""}
      ${!tools.gh?'<span class="blocked">gh 명령이 없어서 게시 버튼이 꺼져 있어요. gh 설치·로그인 후 다시 스캔하세요</span>':""}
      ${!latestZip&&!web?'<span class="muted">먼저 최신 zip 감지 (빌드·테스트 탭)</span>':""}
    </p>
    <p class="muted">새 버전 미게시인데 .deb가 없으면 <b>메인 빌드 (.deb) 후 게시</b>를 누르세요. 메인 빌드 → GitHub 게시 순서로 한 번에 해요. 이미 빌드된 .deb가 있으면 재빌드하지 않아요.</p>
    <p class="muted">대상: ${esc(appLabel(a))} ${esc(a.latest||"")} · zip ${latestZip?esc(latestZip.name):"없음"} ·
    소스는 빌드 폴더에 풀린 것 먼저, 없으면 ${esc(pipeSource(a))}</p>
    <table>
    <tr><td>웹서비스 배포</td><td class="muted">${web?(betaEnabled()?"deploy.sh beta 먼저 → 확인 → deploy.sh 메인":"deploy.sh 메인 바로 (베타 없음)"):"데스크탑 앱이라 해당 없음"}</td>
      <td><span class="muted">빌드·테스트 탭에서 ${betaEnabled()?"베타/메인":"메인"} 배포 실행</span></td></tr>
    </table></div>`;
}

// v74: 구글 백업 루트는 gdrive:/oma-software/ 고정 구조.
// 옛 기본값(bufflo-backup)이 설정에 남아 있어도 oma-software로 올린다.
// 사용자가 다른 폴더를 직접 넣었으면 그 값을 존중한다.
function backupFolder() {
  return ((data.settings && data.settings.backup_folder) || "").trim().replace(/^\/+|\/+$/g, "");
}
function googleReady(){ return googleUploadEnabled() && !!(data.settings.rclone_remote||"").trim() && !!backupFolder(); }
function tabBackup(a) {
  const s = data.settings;
  // v74: 구글 /oma-software 폴더를 만들고 안에 종류별 폴더를 각각 만들어 백업.
  // v72: 한 번에 전부 rclone 구글 백업. 자동 실행 없음, 미리보기 후
  // Bufflo가 버튼을 눌러야만 실행. 삭제(sync) 없이 copy만 한다.
  return `<div class="card"><h3>구글 백업 (rclone)</h3>
    <p class="muted">remote: ${esc(s.rclone_remote || "설정 안 됨")}: · 폴더: ${esc(backupFolder() || "설정 안 됨")} ·
    rclone ${tools.rclone?"있음":"없음 — 설치해야 백업돼요"} ·
    자동 백업 없음 (버튼을 눌러야 백업)${googleReady() ? "" : " · 설정에서 Google 업로드를 켜고 remote·폴더를 넣어야 해요"}</p>
    <p class="muted">전부 백업 대상: 배포용 zip 폴더(${esc(s.zip_dir)}) ·
    내부용 zip 폴더(${esc(internalZipDir())}) ·
    소스 폴더(${esc(s.source_root || "~/src")}, target/node_modules 제외) ·
    Studio DB<br>
    구글 쪽 ${esc(s.rclone_remote)}:/${esc(backupFolder())}/ 폴더를 만들고, 그 안에 zip · zip-internal · src · studio 폴더를 각각 만들어 복사해요. 소스는 src 아래 앱 폴더 그대로 올라가요.
    삭제는 하지 않아요(copy). 진행률·완료·실패는 아래 알림창에 나와요.</p>
    <p class="row"><button id="bk-all-preview" ${tools.rclone&&googleReady()?"":"disabled"}>전부 백업 미리보기 (dry-run)</button>
    <button class="primary" id="bk-all" ${tools.rclone&&googleReady()?"":"disabled"}>한번에 전부 구글 백업</button>
    <button id="bk-list" ${tools.rclone&&googleReady()?"":"disabled"}>백업 목록 보기</button></p>
    <label>복원할 파일 이름 (백업 목록에서 복사)</label>
    <div class="row"><input type="text" id="bk-file" style="flex:1" placeholder="sampleapp-261224-v1.zip">
    <button id="bk-restore" ${tools.rclone&&googleReady()?"":"disabled"}>zip 폴더로 복원</button></div></div>`;
}

// External edition: no server-services menu, no site admin buttons,
// and no built-in internal site addresses. Auto-recognition, Forgejo,
// and Google upload are configured in Settings.

function renderTab() {
  const a = app();
  document.querySelectorAll("#tabs button").forEach(b =>
    b.classList.toggle("on", b.dataset.tab === tab));
  if (!["design","versions","build","upload","backup"].includes(tab)) tab = "design";
  $("#tab-body").innerHTML =
    tab==="design" ? tabDesign(a) : tab==="versions" ? tabVersions(a) :
    tab==="build" ? tabBuild(a) : tab==="upload" ? tabUpload(a) : tabBackup(a);
  bindTab(a);
  // v9: 빌드 탭을 처음 열면 감지만 한 번 자동으로 해요 (빌드/배포 자동 실행 없음).
  // 감지 전에는 zip별 빌드 버튼이 없어서 사라진 것처럼 보였어요.
  if (tab === "build" && invoke && autoRecognitionEnabled() && !scanAttempted && !scanning) {
    scanAttempted = true;
    scan(false);
  }
}

const activeJobs = new Map(); // jobId -> dedupe key ("" = no dedupe)
const activeJobMeta = new Map(); // jobId -> {appId, appName, step, lane}
let jobSeq = 0;
async function runJob(job, args, dedupeKey = "", meta = {}) {
  if (!invoke) { log(`(샘플 화면) ${job} 실행은 실제 앱에서 돼요`); return; }
  if (dedupeKey && [...activeJobs.values()].includes(dedupeKey)) {
    log("같은 작업이 이미 실행 중이에요. 끝나거나 취소한 뒤 다시 눌러주세요.");
    return;
  }
  const lane = meta.lane || jobLane(job);
  const busy = activeLaneJob(lane);
  if (busy) {
    log(`${laneName(lane)} 빌드가 이미 실행 중이에요: ${busy.appName}. ${lane === "pc" ? "서버" : "PC"} 빌드는 따로 시작할 수 있어요.`);
    return;
  }
  const jobId = `${job}-${Date.now()}-${++jobSeq}`;
  activeJobs.set(jobId, dedupeKey);
  activeJobMeta.set(jobId, { appId:meta.appId || "", appName:meta.appName || job,
    step:meta.step || "", lane });
  if (lane) renderTab();
  try { await invoke("run_job", { job, args, jobId }); }
  catch (e) { activeJobs.delete(jobId); activeJobMeta.delete(jobId); log(`[실패] ${e}`); if (lane) renderTab(); }
}
let scanning = false;
let pendingImport = null; // {texts, reports} when auto-save is off
function importReportLine(r) {
  const parts = [];
  if (r.added_app) parts.push("새 앱 추가");
  if (r.versions_added) parts.push(`버전 ${r.versions_added}건 추가`);
  if (r.versions_updated) parts.push(`버전 ${r.versions_updated}건 갱신`);
  return `[studio json] ${r.app_name}: 버전 ${r.versions_total}건 인식` +
    (parts.length ? ` · ${parts.join(" · ")}` : " · 이미 반영돼 있어요");
}
function renderImportBar() {
  const bar = $("#import-bar");
  if (!pendingImport) { bar.innerHTML = ""; bar.className = ""; return; }
  bar.className = "on";
  const names = pendingImport.reports.filter(r => r.changed)
    .map(r => `${r.app_name} (버전 ${r.versions_total}건${r.added_app ? ", 새 앱" : ""})`).join(", ");
  bar.innerHTML = `<span class="import-badge">studio json 인식</span>
    <span>${esc(names)} — 아직 저장 안 했어요. 내 수정·메모는 보존하고 합쳐요.</span>
    <button class="primary" id="import-save">인식한 내용 저장</button>
    <button id="import-ignore">무시</button>`;
  $("#import-save").onclick = async () => {
    const texts = pendingImport.texts;
    pendingImport = null; renderImportBar();
    await applyStudioImport(texts, true);
  };
  $("#import-ignore").onclick = () => {
    pendingImport = null; renderImportBar();
    log("[studio json] 인식한 내용을 저장하지 않고 무시했어요");
  };
}
// Merge recognized studio jsons in chunks of 50, so a folder with
// hundreds of zips never hits a per-call limit (v9 sent them all at
// once and the whole import failed past the cap). Auto-save on: apply
// + save immediately. Off: preview reports, hold the texts, save only
// on the button. Filename recognition is separate and always immediate.
async function importStudioChunked(texts, baseData) {
  let cur = baseData, reports = [], errors = [];
  for (let i = 0; i < texts.length; i += 50) {
    const res = await invoke("import_studio_json",
      { data: cur, texts: texts.slice(i, i + 50) });
    cur = res.data;
    reports = reports.concat(res.reports);
    errors = errors.concat(res.errors);
  }
  return { data: cur, reports, errors };
}
async function applyStudioImport(texts, fromButton) {
  const res = await importStudioChunked(texts, data);
  for (const e of res.errors) log(`[실패] studio json: ${e}`);
  const changed = res.reports.filter(r => r.changed);
  if (!fromButton && data.settings.studio_json_auto_save === false) {
    if (changed.length) {
      pendingImport = { texts, reports: res.reports };
      log(`[studio json] ${changed.length}개 앱 인식했어요 (저장 버튼을 눌러야 저장돼요)`);
      renderImportBar();
    } else if (res.reports.length) {
      log(`[studio json] ${res.reports.length}개 앱 인식, 이미 반영돼 있어요`);
    }
    return false;
  }
  if (changed.length) {
    const keepPipe = data.settings.pipeline_state;
    const keepPub = data.settings.github_publish_state;
    data = res.data;
    data.settings.pipeline_state = keepPipe;
    data.settings.github_publish_state = keepPub;
    // v8: 재시작 없이 바로 보이게, 저장 전에 화면부터 즉시 갱신해요.
    const added = changed.filter(r => r.added_app);
    justAddedIds = new Set([...justAddedIds, ...added.map(r => r.app_id)]);
    if (added.length) {
      treeFilter = "all";
      selId = added[added.length - 1].app_id;
      verQuery = ""; verFilter = "전체";
    } else if (!data.apps.some(a => a.id === selId)) {
      selId = data.apps[0]?.id;
    }
    render();
    const el = document.querySelector(`.tree-item[data-id="${CSS.escape(selId)}"]`);
    if (el) el.scrollIntoView({ block: "nearest" });
    await save();
    log(`[studio json] ${changed.length}개 앱 반영해서 저장했어요`);
    if (added.length)
      log(`[studio json] 새 앱 ${added.length}개를 왼쪽 목록에 바로 추가했어요 (재시작 필요 없어요)`);
    return true;
  }
  if (res.reports.length)
    log(`[studio json] ${res.reports.length}개 앱 인식, 이미 반영돼 있어요`);
  return false;
}
// v10 scan: whole zip folder every time (backup folders excluded),
// filename + studio json recognition, counts + failure reasons.
// Detection only: nothing is built, deployed, or moved here.
// force=true (다시 스캔 버튼) bypasses the inspection cache entirely.
async function scan(force = false, internalRescan = false) {
  if (!invoke) { log("(샘플 화면) zip 감지는 실제 앱에서 돼요"); return; }
  if (scanning) { log("zip 스캔이 이미 진행 중이에요"); return; }
  scanning = true;
  scanAttempted = true;
  try {
    zips = await invoke("scan_zips",
      { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps, force });
    const inputs = zips.map(z => ({
      name: z.name, path: z.path, size: z.size, modified_ms: z.modified_ms,
      studio_texts: z.studio_texts && z.studio_texts.length
        ? z.studio_texts : (z.studio_json ? [z.studio_json] : []),
      inspect_error: z.failure_reason && z.failure_reason.startsWith("zip 손상")
        ? z.failure_reason.replace(/^zip 손상\/읽을 수 없음: /, "") : "",
      inner_zips: z.inner_zips || [],
      source: z.source || "",
    }));
    const autoSave = data.settings.studio_json_auto_save !== false;
    const res = await invoke("recognize_scan",
      { data, inputs, applyStudioJson: autoSave });
    const r = res.recognition;
    const dataChanged = r.changed;
    if (dataChanged) {
      // v36: 스캔이 도는 동안 끝난 빌드/게시 이력이 스캔 시작 시점
      // 스냅샷으로 되돌아가지 않게 현재 이력을 유지한다.
      const keepPipe = data.settings.pipeline_state;
      const keepPub = data.settings.github_publish_state;
      data = res.data;
      data.settings.pipeline_state = keepPipe;
      data.settings.github_publish_state = keepPub;
    }
    if (!internalRescan) {
      lastScanStats = { scanned: r.scanned, recognized: r.recognized,
        new_apps: r.new_apps, upgraded_apps: r.upgraded_apps, failed: r.failed };
      scanFailures = r.failures;
      log(`[스캔] ${scanStatsLine()} (자동 빌드 안 함)`);
      // v12: details live in the expanded alarm / build tab. The log
      // gets one summary line per kind, never one line per zip.
      if (r.new_apps || r.upgraded_apps)
        log(`[알람] 새앱 ${r.new_apps}개 · 새버전 ${r.upgraded_apps}개 — 상단 알람을 펼치면 목록에서 한 번에 확인할 수 있어요`);
      if (r.failures.length)
        log(`[인식 실패] ${r.failures.length}개 — 파일별 이유는 빌드 탭 인식 실패 목록에서 보세요`);
      const changedReports = r.reports.filter(x => x.changed);
      if (changedReports.length)
        log(`[studio json] ${changedReports.length}개 앱 반영해서 저장했어요`);
    }
    if (r.new_app_ids.length) {
      justAddedIds = new Set([...justAddedIds, ...r.new_app_ids]);
      treeFilter = "all";
      selId = r.new_app_ids[r.new_app_ids.length - 1];
      verQuery = ""; verFilter = "전체";
    }
    normalizeZipRows(); // v65: 옛/최신 zip 분리 표시
    const hadZip = ensureOmaZipApp(); // v63: OMA-Zip 기록 고정
    normalizeZipRows();
    // v67: 감지된 zip 버전으로 최신 기록+히스토리를 강제 맞춘다.
    const synced = syncAllLatestToDetected();
    if (synced.length) log(`[버전업] 감지된 zip 버전으로 맞췄어요: ${synced.join(", ")}`);
    if (hadZip || synced.length || dataChanged) await save();
    scanDone = true; // v49: 이제부터 트리는 진짜 zip 감지된 배포용만
    render();
    if (r.new_app_ids.length) {
      const el = document.querySelector(`.tree-item[data-id="${CSS.escape(selId)}"]`);
      if (el) el.scrollIntoView({ block: "nearest" });
    }
    scanning = false;
    // Auto-save off: studio json still needs the save button (filename
    // recognition above already applied). Oldest zip first.
    if (!autoSave && !internalRescan) {
      const texts = [...inputs].reverse()
        .flatMap(z => z.studio_texts).filter(Boolean);
      if (texts.length) await applyStudioImport([...new Set(texts)], false);
    }
    // v45: Bufflo가 설정에서 켰을 때만, 스캔 뒤 구버전을 백업으로
    // 이동한다 (이동만, 최신 유지, 덮어쓰기 없음). 기본은 꺼짐.
    let movedOld = 0;
    if (!internalRescan && data.settings.auto_move_old_versions) {
      try {
        const results = await invoke("cleanup_move",
          { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps });
        movedOld = results.filter(x => x.ok).length;
        if (results.length)
          log(`[구버전 자동 이동] 이동 ${movedOld}개 · 실패/건너뜀 ${results.length - movedOld}개 (설정에서 켜져 있어요)`);
        for (const x of results)
          log(x.ok ? `  이동: ${x.name} → ${x.to}` : `  건너뜀: ${x.name} (${x.reason})`);
        if (movedOld) cleanupResults = results;
      } catch (e) { log(`[실패] 구버전 자동 이동: ${e}`); }
    }
    // A newly added/upgraded app changes zip matching/blocked state:
    // rescan once so the list shows the right app and buttons.
    if ((dataChanged || movedOld) && !internalRescan) await scan(false, true);
  } catch (e) {
    log(`[실패] zip 스캔: ${e} (이전 감지 결과는 그대로 둬요)`);
    render();
  }
  finally { scanning = false; }
}

function bindTab(a) {
  const on = (id, fn) => { const el = $(id); if (el) el.onclick = fn; };
  on("#batch-preview", async () => {
    batchPreview = await batchMakePreview();
    log(`[일괄] 미리보기: 실행할 앱 ${batchPreview.filter(r=>r.steps.some(x=>x.run)).length}개`);
    renderTab();
  });
  on("#batch-run", () => batchRunAll());
  on("#batch-cancel", () => { if (batchState) { batchState.cancel = true;
    log("[일괄] 취소 예약했어요. 현재 앱이 끝나면 멈춰요."); renderTab(); } });
  document.querySelectorAll("[data-pipe]").forEach(b => b.onclick = async () => {
    const act = b.dataset.pipe, urls = pipeUrls(a), st = pipeFor(a);
    if (["push","git-prep","beta","server-beta","server-main","main"].includes(act)) {
      const z0 = pipeLatestZip(a);
      if (z0 && z0.bundle_inner) { try { await zipFilePath(z0); } catch (e) { log(`[실패] ${e}`); return; } }
    }
    const s = data.settings;
    if (act === "check") runPipeJob(a,"checked","pipeline_check",
      [a.name, urls.beta, urls.main, s.forgejo_url||"", pipeSource(a)]);
    else if (act === "git-prep") {
      const z = pipeLatestZip(a);
      if (!z) log(noLatestZipMsg(a) + " 소스 폴더가 이미 있으면 그대로 준비해요.");
      if (!confirm(`${a.name} 소스 git 준비를 할까요?\n폴더가 비어 있으면 최신 zip을 풀고, git init·remote 등록까지만 해요. 커밋/push는 안 해요.\n${pipeSource(a)}\n→ ${pipeForgejoUrl(a)}`)) return;
      runPipeJob(a,"checked","forgejo_prepare",[pipeSource(a),pipeForgejoUrl(a),z?z.path:"",(s.forgejo_owner||"").trim()]);
    } else if (act === "push") {
      const z = pipeLatestZip(a);
      if (!z) log(noLatestZipMsg(a) + " 소스 폴더가 이미 있으면 그대로 push해요.");
      if (!confirm(`${a.name} ${a.latest} 소스를 Forgejo에 push할까요?\ngit 저장소가 아니어도 준비(init·remote, 폴더 비면 최신 zip 풀기)부터 자동으로 하고, 변경 파일이 있으면 커밋한 뒤 push해요.\n${pipeSource(a)}\n→ ${pipeForgejoUrl(a)}`)) return;
      runPipeJob(a,"pushed","forgejo_push",[pipeSource(a),pipeForgejoUrl(a),a.latest||"",z?z.path:"",(s.forgejo_owner||"").trim()]);
    } else if (act === "beta") {
      if (isWebDeploy(a)) {
        const z = pipeLatestZip(a);
        if (!z) { log(noLatestZipMsg(a)); return; }
        if (!confirm(`서버 베타에 배포할까요?\nPC에서 NFS 큐로 ${z.name}을(를) 서버에 보내 서버가 deploy.sh beta를 실행해요. PC에서는 실행 안 해요.`)) return;
        runPipeJob(a,"beta","server_deploy_nfs",[z.path,s.forgejo_nfs_path||"",a.id,a.latest||"","beta",a.name]);
      } else {
        const z = pipeLatestZip(a);
        if (!z) { log(noLatestZipMsg(a)); return; }
        const m = (z.methods||[]).find(x=>x.group==="BuildTest" && x.confirm!=="main")
          || (z.methods||[]).find(x=>x.confirm!=="main");
        if (!m) { log("실행 방법을 못 찾았어요."); return; }
        runPipeJob(a,"beta","run_method",[z.path,s.build_dir,m.id,a.id,a.latest||"",a.name]);
      }
    } else if (act === "server-beta" || act === "server-main") {
      const z = pipeLatestZip(a);
      if (!z) { log(noLatestZipMsg(a)); return; }
      const mode = act === "server-main" ? "main" : "beta";
      if (mode === "main" && betaEnabled() && !st.beta_ok) { log("베타 확인 후에만 메인으로 갈 수 있어요."); return; }
      if (!confirm(`${a.name} ${a.latest}를 서버에서 빌드할까요?\nNFS 큐로 zip을 보내고, 서버가 Ubuntu .deb만 빌드해 가져와요(AppImage 포장 없음). SSH 키·비밀번호·토큰은 안 써요.\n서버에서 감시 스크립트가 돌고 있어야 해요.`)) return;
      runPipeJob(a, mode, "server_build", [z.path, s.build_dir, s.forgejo_nfs_path||"", a.id, a.latest||"", mode]);
    } else if (act === "open-beta") runJob("open_url",[urls.beta]);
    else if (act === "beta-ok") { await pipeSave(a,{beta_ok:true});
      log(`${a.name} ${a.latest} 베타 확인 기록했어요. 이제 메인 버튼이 열려요.`); }
    else if (act === "main") {
      if (betaEnabled() && !st.beta_ok) { log("베타 확인 후에만 메인으로 갈 수 있어요."); return; }
      if (isWebDeploy(a)) {
        const z = pipeLatestZip(a);
        if (!z) { log(noLatestZipMsg(a)); return; }
        if (!confirm(`서버 메인에 배포할까요?\n${betaEnabled() ? `베타 확인: ${st.at||""}\n` : "베타 없이 메인부터 바로 배포해요.\n"}PC에서 NFS 큐로 ${z.name}을(를) 서버에 보내 서버가 deploy.sh main을 실행해요. PC에서는 실행 안 해요.`)) return;
        runPipeJob(a,"main","server_deploy_nfs",[z.path,s.forgejo_nfs_path||"",a.id,a.latest||"","main",a.name]);
      } else {
        const z = pipeLatestZip(a);
        if (!z) { log(noLatestZipMsg(a)); return; }
        if (!confirm(`${a.name} ${a.latest} 메인 설치를 실행할까요?\nUbuntu .deb만 빠르게 빌드해 ~/.local에 설치해요. AppImage는 안 만들어요.`)) return;
        runPipeJob(a,"main","build_zip",[z.path,s.build_dir,a.id,a.latest||"",a.name]);
      }
    } else if (act === "open-main") runJob("open_url",[urls.main]);
    else if (act === "reset") {
      if (!confirm(`${a.name} ${a.latest} 이 버전 단계 기록만 초기화할까요? 지난 버전 빌드 이력과 배포된 서버는 안 바뀌어요.`)) return;
      const all = pipeState();
      all[`${a.id}@${a.latest}`] = { version: a.latest || "", reset: true,
        at: new Date().toLocaleString("ko-KR",{hour12:false}) };
      data.settings.pipeline_state = JSON.stringify(all);
      await save(); renderTab();
    }
  });
  on("#pipe-cancel", async () => {
    for (const jobId of [...pipeRunning.keys()].filter(id => pipeRunning.get(id)?.appId === a.id)) {
      try { await invoke("cancel_job", { jobId }); } catch (e) { log(`[실패] ${e}`); }
    }
  });

  on("#save-design", async () => {
    a.design = $("#f-design").value;
    a.features = $("#f-feats").value.split("\n").map(s=>s.trim()).filter(Boolean);
    a.memo = $("#f-memo").value;
    a.links = $("#f-links").value.split("\n").map(s=>s.trim()).filter(Boolean);
    a.github = $("#f-github").value.trim(); a.site = $("#f-site").value.trim();
    await save(); log(`${a.name} 설계 저장했어요`); render();
  });
  on("#del-app", async () => {
    if (data.apps.length <= 1) { log("마지막 앱은 지울 수 없어요"); return; }
    if (!confirm(`${a.name}을(를) 목록에서 지울까요? 파일은 안 지워져요.`)) return;
    data.apps = data.apps.filter(x => x.id !== a.id);
    selId = data.apps[0]?.id; await save(); render();
  });
  on("#nv-add", async () => {
    const v = $("#nv-ver").value.trim();
    if (!/^v\d+$/.test(v)) { log("새 버전은 v28 같은 형식으로 적어주세요"); return; }
    if (a.versions.some(x => x.version === v)) { log(`${v}는 이미 기록돼 있어요`); return; }
    if (latestNum(a) !== null && Number(v.slice(1)) <= latestNum(a)) {
      log(`새 버전은 지금 최신 ${a.latest}보다 커야 해요`); return;
    }
    a.versions.forEach(x => { x.blocked = true;
      if (x.status === "최신") x.status = a.kind === "web" ? "배포 금지" : "빌드 금지"; });
    a.versions.unshift({ version: v, date: new Date().toLocaleDateString("sv-SE"),
      note: $("#nv-note").value.trim(), blocked: false, status: "최신", memo: "" });
    a.latest = v;
    if (deliveryNum(a.versionup_version) !== null &&
        deliveryNum(a.versionup_version) <= Number(v.slice(1))) a.versionup_version = "";
    await save(); log(`${a.name} ${v} 기록했어요. 옛 버전은 빌드 금지로 표시했어요`); render();
  });
  on("#sync-latest", async () => {
    ensureOmaZipApp(); normalizeZipRows();
    const v = syncLatestToDetected(a);
    await save();
    log(v ? `${appLabel(a)} 최신 버전을 감지된 zip ${v}로 맞췄어요. 게시된 버전은 게시가 끝나야 올라가요.`
          : `${appLabel(a)} 이미 감지된 zip 버전과 같아요 (${a.latest||"미확인"}).`);
    render();
  });
  on("#scan-ver", () => scan(true));
  on("#ver-fetch", () => runJob("versions_fetch", [data.settings.versions_server]));
  const vq = $("#ver-q");
  if (vq) vq.oninput = () => { verQuery = vq.value;
    const pos = vq.selectionStart; renderTab();
    const nq = $("#ver-q"); nq.focus(); nq.setSelectionRange(pos, pos); };
  document.querySelectorAll("[data-vfilter]").forEach(b => b.onclick = () => {
    verFilter = b.dataset.vfilter; renderTab(); });
  document.querySelectorAll("[data-vmemo]").forEach(b => b.onclick = async () => {
    const v = a.versions.find(x => x.version === b.dataset.vmemo);
    const m = prompt(`${v.version} 메모`, v.memo || "");
    if (m === null) return;
    v.memo = m; await save(); log(`${a.name} ${v.version} 메모 저장했어요`); renderTab();
  });
  on("#scan2", () => scan(true)); // 다시 스캔: 캐시 무시하고 전부 다시 검사
on("#fresh-preview", async () => {
    if (!invoke) { log("(샘플 화면) 새로 시작 미리보기는 실제 앱에서 돼요"); return; }
    try {
      freshPreview = await invoke("fresh_start_preview",
        { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps });
      freshResult = null;
      log(`[새로 시작] 미리보기: 유지 ${freshPreview.plan.keep.length}개 · 이동 ${freshPreview.plan.move_items.length}개 (${fmtBytes(freshPreview.plan.move_bytes)}) · 옛 앱 ${freshPreview.old_apps.length}개 비우기`);
      renderTab();
    } catch (e) { log(`[실패] 새로 시작 미리보기: ${e}`); }
  });
  on("#fresh-run", async () => {
    if (!invoke || !freshPreview) return;
    const n = freshPreview.plan.move_items.length;
    if (!confirm(`새로 시작할까요?\n옛 zip ${n}개를 ${freshPreview.plan.backup_rel}/ 으로 이동하고(삭제 아님),\nstudio.db 백업 후 앱/단계/게시 기록을 비워요. 설정은 유지해요.`)) return;
    try {
      log(`[새로 시작] 실행 중: 옛 zip ${n}개 이동 + studio.db 백업 + 목록 비우기`);
      freshResult = await invoke("fresh_start_run", { dir: data.settings.zip_dir, internalDir: internalZipDir() });
      data = freshResult.data;
      selId = null; zips = []; scanFailures = []; lastScanStats = null; scanDone = false;
      cleanupPreview = null; restorePreview = null; freshPreview = null;
      const ok = freshResult.moved.filter(r => r.ok).length;
      log(`[새로 시작] 완료: 이동 ${ok}개 · backup ${freshResult.backup_dir} · DB 백업 ${freshResult.db_backup || "없음"}`);
      render();
      await scan(true); // 새 이름 zip만 다시 인식
      selId = data.apps[0]?.id || null;
      render();
    } catch (e) { log(`[실패] 새로 시작: ${e}`); }
  });
  on("#cleanup-preview", async () => {
    if (!invoke) { log("(샘플 화면) 옛 버전 정리 미리보기는 실제 앱에서 돼요"); return; }
    try {
      cleanupPreview = await invoke("cleanup_preview",
        { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps });
      cleanupResults = null;
      log(`[옛 버전 정리] 미리보기: 최신 유지 ${cleanupPreview.keep.length}개 · 이동 ${cleanupPreview.move_items.length}개 (${fmtBytes(cleanupPreview.move_bytes)}) · 제외 ${cleanupPreview.skipped.length}개`);
      renderTab();
    } catch (e) { log(`[실패] 옛 버전 정리 미리보기: ${e}`); }
  });
  on("#cleanup-move", async () => {
    if (!invoke || !cleanupPreview) return;
    const n = cleanupPreview.move_items.length;
    if (!confirm(`옛 버전 zip ${n}개를 zip폴더/backup/앱이름/ 으로 이동할까요?\n최신 zip은 그대로 남고, 삭제는 하지 않아요.`)) return;
    try {
      cleanupResults = await invoke("cleanup_move",
        { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps });
      const ok = cleanupResults.filter(r => r.ok).length;
      log(`[옛 버전 정리] 이동 완료 ${ok}개 · 실패/건너뜀 ${cleanupResults.length - ok}개`);
      for (const r of cleanupResults) log(r.ok ? `  이동: ${r.name} → ${r.to}` : `  건너뜀: ${r.name} (${r.reason})`);
      cleanupPreview = null;
      renderTab();
      await scan(true); // 정리 후 다시 스캔해서 개수 표시 갱신
    } catch (e) { log(`[실패] 옛 버전 이동: ${e}`); }
  });
  on("#cleanup-move-now", async () => {
    if (!invoke) { log("(샘플 화면) 구버전 이동은 실제 앱에서 돼요"); return; }
    if (!confirm("구버전 zip을 각 폴더의 backup/앱이름/ 으로 이동할까요?\n앱마다 최신 zip은 그대로 남고, 삭제는 하지 않아요. 같은 이름이 백업에 있으면 -2를 붙여 덮어쓰지 않아요.")) return;
    try {
      cleanupResults = await invoke("cleanup_move",
        { dir: data.settings.zip_dir, internalDir: internalZipDir(), apps: data.apps });
      const ok = cleanupResults.filter(r => r.ok).length;
      log(`[옛 버전 정리] 이동 완료 ${ok}개 · 실패/건너뜀 ${cleanupResults.length - ok}개`);
      for (const r of cleanupResults) log(r.ok ? `  이동: ${r.name} → ${r.to}` : `  건너뜀: ${r.name} (${r.reason})`);
      cleanupPreview = null;
      renderTab();
      await scan(true);
    } catch (e) { log(`[실패] 구버전 이동: ${e}`); }
  });
  on("#restore-preview", async () => {
    if (!invoke) { log("(샘플 화면) 복원 미리보기는 실제 앱에서 돼요"); return; }
    try {
      restorePreview = await invoke("cleanup_restore_preview",
        { dir: data.settings.zip_dir, internalDir: internalZipDir() });
      restoreResults = null;
      log(`[복원] 미리보기: 백업 zip ${restorePreview.length}개 · 이름 겹침 ${restorePreview.filter(x => x.conflict).length}개`);
      renderTab();
    } catch (e) { log(`[실패] 복원 미리보기: ${e}`); }
  });
  on("#cleanup-restore", async () => {
    if (!invoke || !restorePreview) return;
    const n = restorePreview.filter(x => !x.conflict).length;
    if (!confirm(`백업 zip ${n}개를 원래 zip 폴더로 복원할까요?\n같은 이름이 이미 있으면 건너뛰고 덮어쓰지 않아요.`)) return;
    try {
      restoreResults = await invoke("cleanup_restore",
        { dir: data.settings.zip_dir, internalDir: internalZipDir() });
      const ok = restoreResults.filter(r => r.ok).length;
      log(`[복원] 완료 ${ok}개 · 건너뜀 ${restoreResults.length - ok}개`);
      restorePreview = null;
      renderTab();
      await scan(true);
    } catch (e) { log(`[실패] 복원: ${e}`); }
  });
  const fbFormat = $("#folder-backup-format");
  if (fbFormat) fbFormat.onchange = () => {
    folderBackupFormat = fbFormat.value; folderBackupPreview = null; renderTab();
  };
  on("#folder-backup-preview", async () => {
    if (!invoke) { log("(샘플 화면) 폴더 통째 백업 미리보기는 실제 앱에서 돼요"); return; }
    try {
      folderBackupPreview = await invoke("folder_backup_preview", {
        dir: data.settings.zip_dir,
        destParent: data.settings.folder_backup_dir || "",
        format: folderBackupFormat });
      const p = folderBackupPreview;
      log(`[폴더 통째 백업] 미리보기: 파일 ${p.file_count}개 · ${fmtBytes(p.total_bytes)} → ${p.dest} · 여유 ${fmtBytes(p.free_bytes)}`);
      renderTab();
    } catch (e) { log(`[실패] 폴더 통째 백업 미리보기: ${e}`); }
  });
  on("#folder-backup-run", () => {
    if (!invoke || !folderBackupPreview) return;
    const p = folderBackupPreview;
    if (!confirm(`zip 폴더 통째로 백업할까요?\n파일 ${p.file_count}개 · ${fmtBytes(p.total_bytes)}\n→ ${p.dest}\n원본은 삭제하지 않아요.`)) return;
    folderBackupPreview = null;
    runJob("folder_backup",
      [data.settings.zip_dir, data.settings.folder_backup_dir || "",
       folderBackupFormat, p.dest_name],
      "folder-backup");
    renderTab();
  });
  on("#toggle-zips", () => { showAllZips = !showAllZips; renderTab(); });
  const shownZips = shownZipList(a);
  document.querySelectorAll("[data-method-sel]").forEach(sel => {
    sel.onchange = async () => {
      const z = shownZips[Number(sel.dataset.methodSel)];
      const za = data.apps.find(x => x.id === z.app_id) || a;
      za.last_run_method = sel.value;
      await save();
      const m = (z.methods || []).find(x => x.id === sel.value);
      const desc = document.querySelector(`[data-method-desc="${sel.dataset.methodSel}"]`);
      if (desc && m) desc.textContent = m.description;
      log(`${za.name} 실행 방법을 "${m ? m.label : sel.value}"로 저장했어요`);
    };
  });
  document.querySelectorAll("[data-method-run]").forEach(b => b.onclick = async () => {
    const i = Number(b.dataset.methodRun);
    const z = shownZips[i];
    if (z && z.bundle_inner) { try { await zipFilePath(z); } catch (e) { log(`[실패] ${e}`); return; } }
    const sel = document.querySelector(`[data-method-sel="${i}"]`);
    const m = (z.methods || []).find(x => x.id === (sel && sel.value)) || (z.methods || [])[0];
    if (!m || z.blocked) return;
    const isDeploy = m.group === "배포" || (z.web && m.group === "BuildTest");
    if (isDeploy) {
      const mode = m.confirm === "main" ? "main" : "beta";
      if (!confirm(`서버 ${mode === "main" ? "메인" : "베타"}에 배포할까요?\n${mode === "main" && betaEnabled() ? "베타에서 먼저 확인했나요?\n" : ""}PC에서 NFS 큐로 ${z.name}을(를) 서버에 보내 서버가 deploy.sh ${mode}를 실행해요. PC에서는 실행 안 해요.`)) return;
      const za2 = data.apps.find(x => x.id === z.app_id) || a;
      runJob("server_deploy_nfs", [z.path, data.settings.forgejo_nfs_path||"", z.app_id||za2.id, za2.latest||"", mode, za2.name], `deploy:${z.path}:${mode}`, {appId:za2.id, appName:za2.name, step:mode});
      return;
    }
    const za3 = data.apps.find(x=>x.id===z.app_id)||a;
    runJob("run_method", [z.path, data.settings.build_dir, m.id, za3.id, za3.latest||"", za3.name], `run:${z.path}:${m.id}`, {appId:za3.id, appName:za3.name, step:"beta"});
  });
  on("#job-cancel", async () => {
    if (!invoke || !activeJobs.size) { log("취소할 작업이 없어요"); return; }
    // 실행 중인 작업을 전부 취소해요. 안 멈추면 한 번 더 누르면 강제 종료예요.
    for (const jobId of [...activeJobs.keys()]) {
      try { await invoke("cancel_job", { jobId }); }
      catch (e) { log(`[실패] ${e}`); }
    }
    log("[취소] 실행 중인 작업에 종료를 보냈어요. 안 멈추면 취소 버튼을 한 번 더 눌러주세요.");
  });
  document.querySelectorAll("[data-backup]").forEach(b => b.onclick = () =>
    runJob("rclone_backup", [b.dataset.backup, data.settings.rclone_remote, backupFolder()]));
  on("#build-appimage-final", async () => {
    const z = pipeLatestZip(a);
    if (z && z.bundle_inner) { try { await zipFilePath(z); } catch (e) { log(`[실패] ${e}`); return; } }
    if (!z) { log(noLatestZipMsg(a)); return; }
    if (!confirm(`${a.name} ${a.latest} AppImage를 빌드할까요?\n최종 배포 때만 만드는 거예요. 메인은 .deb 빠른 빌드라 AppImage를 안 만들어요.\n빌드 후 2번 버튼으로 같은 Releases에 붙이세요.`)) return;
    runJob("build_appimage", [z.path, data.settings.build_dir],
      `appimage:${z.path}`, {appId:a.id, appName:a.name, step:"appimage"});
  });
  on("#build-then-publish", async () => {
    if (!githubUploadEnabled()) { log("[게시] GitHub 업로드가 꺼져 있어요. 설정에서 켜주세요."); return; }
    const z = pipeLatestZip(a);
    if (!z) { log(noLatestZipMsg(a)); return; }
    if ($("#pub-dry")?.checked) { log("미리보기만 체크돼 있어요. 실제로 하려면 체크를 풀어주세요."); return; }
    if (!confirm(`${appLabel(a)} ${effLatest(a)}를 메인 빌드 (.deb) 후 게시할까요?\n순서: 메인 빌드 (.deb만) → GitHub 게시\n이미 빌드된 .deb가 있으면 재빌드하지 않아요.`)) return;
    for (const key of ["main", "publish"]) {
      log(`[빌드 후 게시] ${appLabel(a)} ${key} 시작`);
      const r = await batchStep(a, key);
      log(`[빌드 후 게시] ${appLabel(a)} ${key} ${r.ok ? "완료" : "실패: " + r.reason}`);
      if (!r.ok) { renderTab(); return; }
    }
    log(`[빌드 후 게시] ${appLabel(a)} 끝.`);
    renderTab();
  });
  document.querySelectorAll("[data-gh-publish]").forEach(btn => btn.onclick = async () => {
    if (!githubUploadEnabled()) { log("[게시] GitHub 업로드가 꺼져 있어요. 설정에서 켜주세요."); return; }
    const artifactKind = btn.dataset.ghPublish; const artifactLabel = artifactKind === "ubuntu" ? "Ubuntu .deb" : "AppImage";
    const z = pipeLatestZip(a);
    if (!z) { log(noLatestZipMsg(a)); return; }
    if (z.bundle_inner) { try { await zipFilePath(z); } catch (e) { log(`[실패] ${e}`); return; } }
    const dry = $("#pub-dry").checked;
    const org = data.settings.github_org || "";
    const steps = [$("#pub-gh").checked?"GitHub 소스 push":null,
      $("#pub-rel").checked?`Releases ${artifactLabel} 첨부`:null,
].filter(Boolean);
    if (!steps.length) { log("게시할 단계를 하나 이상 체크해주세요."); return; }
    if (!confirm(`${a.name} ${a.latest}를 게시할까요?${dry?" (미리보기만, 실제로 안 올려요)":""}\n` +
      `조직: ${org}\n순서: ${steps.join(" → ")}\n` +
      `빌드는 하지 않아요. ${artifactLabel} 파일이 없으면 멈춰요. 버전이 맞는 파일은 zip보다 오래돼도 게시돼요.\n${artifactKind==="ubuntu"?"Ubuntu를 먼저 올리고 AppImage는 나중에 같은 Releases에 붙여요.":"같은 Releases에 AppImage를 붙여요."}`)) return;
    const jobId = `github_publish-${Date.now()}-${++jobSeq}`;
    publishJobApp[jobId] = { appId:a.id, version:a.latest||"", dry, ok:false, detail:"", artifactKind };
    activeJobs.set(jobId, `github-publish:${a.id}`);
    if (!dry) await publishSave(a, { state:"publishing", detail:`${artifactLabel} 게시 시작` });
    try {
      await invoke("run_job", { job:"github_publish", jobId, args:[
        a.id, a.name, a.kind, a.latest||"", z.path, data.settings.build_dir,
        data.settings.source_root||"~/src", org,
        (a.design||"").split("\n")[0]||"",
        $("#pub-gh").checked?"1":"0", $("#pub-rel").checked?"1":"0",
        "0", dry?"1":"0", artifactKind] });
    } catch (e) {
      activeJobs.delete(jobId); activeJobMeta.delete(jobId); delete publishJobApp[jobId];
      if (!dry) await publishSave(a, { state:"failed", detail:String(e) });
      log(`[실패] ${e}`); renderTab();
    }
  });
  on("#job-cancel2", async () => {
    if (!invoke || !activeJobs.size) { log("취소할 작업이 없어요"); return; }
    for (const jobId of [...activeJobs.keys()]) {
      try { await invoke("cancel_job", { jobId }); }
      catch (e) { log(`[실패] ${e}`); }
    }
    log("[취소] 실행 중인 작업에 종료를 보냈어요. 안 멈추면 취소 버튼을 한 번 더 눌러주세요.");
  });
  on("#bk-list", () => runJob("rclone_list", [data.settings.rclone_remote, backupFolder()]));
  const bkAll = (dry) => {
    const s = data.settings;
    if (!dry && !confirm(`한번에 전부 구글 백업할까요?\n대상: 배포용 zip(${s.zip_dir}) · 내부용 zip(${internalZipDir()}) · 소스(${s.source_root || "~/src"}) · Studio DB\n목적지: ${s.rclone_remote}:/${backupFolder()}/ 아래 zip·zip-internal·src·studio 폴더 각각\n삭제 없이 복사만 해요. 진행률은 아래 알림창에 나와요.`)) return;
    runJob("rclone_backup_all",
      [s.rclone_remote, backupFolder(), s.zip_dir, internalZipDir(),
       s.source_root || "~/src", dry ? "1" : "0"],
      "rclone-backup-all");
  };
  on("#bk-all-preview", () => bkAll(true));
  on("#bk-all", () => bkAll(false));
  on("#bk-restore", () => {
    const f = $("#bk-file").value.trim(); if (!f) return;
    runJob("rclone_restore", [data.settings.rclone_remote, backupFolder(), f, data.settings.zip_dir]);
  });
}


function renderSettings() {
  const s = data.settings;
  $("#tab-body").innerHTML = `<div class="card"><h3>설정</h3>
    <label>배포용 zip 폴더 (OMA-)</label><input type="text" id="s-zip" value="${esc(s.zip_dir)}">
    <label>내부용 zip 폴더 (Bufflo, 비우면 배포용 폴더 안 internal/)</label>
    <input type="text" id="s-internal-zip" value="${esc(s.internal_zip_dir || "")}" placeholder="비워두면 ${esc(s.zip_dir.replace(/\/$/,""))}/internal">
    <label><input type="checkbox" id="s-auto-move-old" ${s.auto_move_old_versions ? "checked" : ""}>
    새 버전이 들어오면 구버전 zip을 backup/앱이름/ 으로 자동 이동 (스캔할 때마다, 이동만·최신 유지·덮어쓰기 없음. 끄면 감지만 해요)</label>
    <label><input type="checkbox" id="s-beta-build" ${s.beta_build_enabled ? "checked" : ""}>
    베타 빌드·배포 단계 사용 (기본 꺼짐 — 끄면 일괄·단계 모두 베타 없이 실제 메인 빌드(.deb만)부터 바로 해요.
    켜면 베타 → 베타 확인 → 메인 순서이고 메인은 베타 확인 후에만 열려요)</label>
    <label><input type="checkbox" id="s-file-router" ${s.file_router_enabled ? "checked" : ""}>
    파일 자동 이동 (기본 꺼짐 — 켜면 Studio 실행 중에만 감시 폴더를 보고, oma-/oma로 시작하는 파일은 oma 폴더로,
    bufflo-/bufflo·buildstudio로 시작하는 파일은 bufflo 폴더로 바로 이동해요. 다운로드 중 파일은 완료될 때까지 기다리고,
    같은 이름이 있으면 덮어쓰지 않고 (1)을 붙여요. 끄면 즉시 중지해요)</label>
    <label>파일 자동 이동 감시 폴더</label>
    <input type="text" id="s-file-router-watch" value="${esc(s.file_router_watch_dir || "~/다운로드")}">
    <label>oma 파일 이동 폴더</label>
    <input type="text" id="s-file-router-oma" value="${esc(s.file_router_oma_dir || "~/다운로드/oma")}">
    <label>bufflo 파일 이동 폴더</label>
    <input type="text" id="s-file-router-bufflo" value="${esc(s.file_router_bufflo_dir || "~/다운로드/bufflo")}">
    <label>빌드 폴더</label><input type="text" id="s-build" value="${esc(s.build_dir)}">
    <h4>자동인식</h4>
    <label><input type="checkbox" id="s-auto-recognition" ${s.auto_recognition_enabled === false ? "" : "checked"}>
    자동인식 사용 (시작할 때와 빌드 탭을 처음 열 때 zip·studio json을 감지해요. 끄면 다시 스캔 버튼을 눌러야 인식해요. 자동 빌드·자동 실행은 없어요)</label>
    <h4>Google 업로드</h4>
    <label><input type="checkbox" id="s-google-upload" ${s.google_upload_enabled ? "checked" : ""}>
    Google 업로드 사용 (rclone으로 구글 드라이브에 백업해요. 기본 꺼짐, 버튼을 눌러야 실행돼요)</label>
    <label>rclone remote 이름</label><input type="text" id="s-remote" value="${esc(s.rclone_remote||"")}" placeholder="예: gdrive">
    <label>구글 백업 폴더 (안에 zip·zip-internal·src·studio 폴더를 각각 만들어요)</label><input type="text" id="s-folder" value="${esc(backupFolder())}" placeholder="예: oma-build-studio">
    <h4>Forgejo</h4>
    <label><input type="checkbox" id="s-forgejo-enabled" ${s.forgejo_enabled ? "checked" : ""}>
    Forgejo 사용 (기본 꺼짐 — 켜면 단계·일괄에 Forgejo push가 들어가요)</label>
    <label>Forgejo 주소</label><input type="text" id="s-forgejo-url" value="${esc(s.forgejo_url||"")}" placeholder="예: http://localhost:3000">
    <label>Forgejo 공유 저장소 폴더 (PC에서 보이는 공유 경로)</label><input type="text" id="s-forgejo-nfs-path" value="${esc(s.forgejo_nfs_path||"")}" placeholder="예: ~/forgejo-repos">
    <label>Forgejo 계정 (저장소 소유자)</label><input type="text" id="s-forgejo-owner" value="${esc(s.forgejo_owner||"")}" placeholder="Forgejo 사용자 이름">
    <h4>GitHub 업로드</h4>
    <label><input type="checkbox" id="s-github-upload" ${s.github_upload_enabled ? "checked" : ""}>
    GitHub 업로드 사용 (기본 꺼짐 — 켜면 GitHub 게시·Releases·캡처 README 업로드가 켜져요. 버튼을 눌러야 실행되고 자동 게시는 없어요)</label>
    <label>GitHub 조직 (비우면 개인 계정, gh 로그인 사용·토큰 저장 안 함)</label><input type="text" id="s-github-org" value="${esc(s.github_org||"")}" placeholder="비워두면 개인 계정">
    <label>개발 소스 루트 (앱 폴더가 아래에 있음)</label><input type="text" id="s-source-root" value="${esc(s.source_root||"~/src")}">
    <p class="muted">단계 배포는 빌드 탭에서 ${s.beta_build_enabled ? "확인→push→베타→베타 확인→메인" : "확인→push→메인 빌드(.deb만)"} 순서로 클릭할 때만 실행돼요.</p>
    <label>zip 폴더 통째 백업 위치 (비우면 zip 폴더 옆에 zip-백업-날짜 폴더로)</label>
    <input type="text" id="s-folder-backup" value="${esc(s.folder_backup_dir || "")}" placeholder="비워두면 zip 폴더 옆">
    <label><input type="checkbox" id="s-studio-json" ${s.studio_json_auto_save === false ? "" : "checked"}>
    zip 안 studio json 인식해서 자동 저장 (끄면 인식만 하고 저장 버튼을 눌러야 저장돼요. 내 수정·메모는 보존해요)</label>
    <label><input type="checkbox" id="s-auto" disabled> 자동 백업 (아직 동작 안 해요. 백업은 파일마다 버튼으로 해요)</label>
    <p><button class="primary" id="s-save">저장</button></p>
    <p class="muted">데이터: SQLite DB · 내보내기/가져오기는 JSON</p></div>`;
  $("#s-save").onclick = async () => {
    const next = { zip_dir: $("#s-zip").value.trim(), build_dir: $("#s-build").value.trim(),
      versions_server: "", rclone_remote: $("#s-remote").value.trim(),
      backup_folder: $("#s-folder").value.trim(), auto_backup: false,
      onemoreapp_url: "",
      onemoreapp_path: "",
      studio_json_auto_save: $("#s-studio-json").checked,
      folder_backup_dir: $("#s-folder-backup").value.trim(),
      server_host: "",
      server_user: "",
      forgejo_url: $("#s-forgejo-url").value.trim(),
      forgejo_owner: $("#s-forgejo-owner").value.trim(),
      forgejo_nfs_path: $("#s-forgejo-nfs-path").value.trim(),
      source_root: $("#s-source-root").value.trim(),
      server_source_root: "",
      github_org: $("#s-github-org").value.trim(),
      internal_zip_dir: $("#s-internal-zip").value.trim(),
      auto_move_old_versions: $("#s-auto-move-old").checked,
      beta_build_enabled: $("#s-beta-build").checked,
      file_router_enabled: $("#s-file-router").checked,
      file_router_watch_dir: $("#s-file-router-watch").value.trim(),
      file_router_oma_dir: $("#s-file-router-oma").value.trim(),
      file_router_bufflo_dir: $("#s-file-router-bufflo").value.trim(),
      auto_recognition_enabled: $("#s-auto-recognition").checked,
      forgejo_enabled: $("#s-forgejo-enabled").checked,
      google_upload_enabled: $("#s-google-upload").checked,
      github_upload_enabled: $("#s-github-upload").checked };
    if (!next.zip_dir || !next.build_dir || next.build_dir === "/") {
      log("[실패] 설정을 확인해주세요. zip 폴더와 빌드 폴더는 비울 수 없어요.");
      return;
    }
    if (next.google_upload_enabled && (!next.rclone_remote || !next.backup_folder)) {
      log("[실패] Google 업로드를 켜려면 rclone remote와 구글 백업 폴더를 넣어야 해요.");
      return;
    }
    if (next.forgejo_enabled && (!/^https?:\/\//.test(next.forgejo_url) || !next.forgejo_nfs_path)) {
      log("[실패] Forgejo를 켜려면 Forgejo 주소(http:// 또는 https://)와 공유 저장소 폴더를 넣어야 해요.");
      return;
    }
    if (next.file_router_enabled &&
        (!next.file_router_watch_dir || !next.file_router_oma_dir || !next.file_router_bufflo_dir)) {
      log("[실패] 파일 자동 이동을 켜려면 감시 폴더와 oma/bufflo 이동 폴더를 모두 넣어야 해요.");
      return;
    }
    Object.assign(s, next);
    await save(); log("설정 저장했어요"); renderTab();
  };
}

function render() { renderAlarm(); renderTree(); renderHead(); renderTab(); }

// v95: 자기 등록. OMA Build Studio가 자기 자신을 112번 앱으로 등록한다.
// 기록이 없으면 만들고, 옛 이름(BuffloStudio/studio)이면 이름·접두사·
// 최신 버전을 지금 버전으로 맞춘다. 빌드/게시는 자동 실행하지 않고
// 업로드 탭 버튼으로 Bufflo가 누른다.
const SELF_VERSION = "v3";
function ensureSelfApp() {
  if (!data || !Array.isArray(data.apps)) return null;
  let a = data.apps.find(x => appNo(x) === 112)
    || data.apps.find(x => ["studio","buildstudio","bufflostudio"].includes(histNorm(x.id))
      || ["buildstudio","bufflostudio"].includes(histNorm(x.zip_prefix)));
  let changed = false;
  if (!a) {
    a = { id:"studio", name:"OMA Build Studio", kind:"desktop", latest:SELF_VERSION,
      zip_prefix:"buildstudio", design:"왼쪽 앱 트리, 오른쪽 관리, 아래 알림창.",
      features:["앱 관리","버전관리","빌드","업로드","구글 백업","자기 등록"],
      memo:"이 프로그램", links:[], github:"", site:"", last_run_method:"",
      alarm_seen_version:"", detected_version:"", versionup_version:"",
      new_app_seen:true, source:"internal", app_no:112, versions:[] };
    data.apps.push(a); changed = true;
  }
  const set = (k,v) => { if (a[k] !== v) { a[k] = v; changed = true; } };
  set("app_no", 112); set("name", "OMA Build Studio"); set("kind", "desktop");
  set("zip_prefix", "buildstudio");
  if (!a.source) set("source", "internal");
  if ((latestNum(a) || 0) < 95) set("latest", SELF_VERSION);
  a.versions = a.versions || [];
  if (!a.versions.some(v => v.version === SELF_VERSION)) {
    a.versions.unshift({ version:SELF_VERSION, date:new Date().toLocaleDateString("sv-SE"),
      note:"자기 등록: 112번 앱으로 등록, 빌드·게시 준비 가능.", blocked:false, status:"최신", memo:"" });
    changed = true;
  }
  for (const v of a.versions) {
    if (v.version === SELF_VERSION && (v.blocked || v.status !== "최신")) { v.blocked=false; v.status="최신"; changed=true; }
    else if (v.version !== SELF_VERSION && v.status === "최신" && (deliveryNum(v.version)||0) < 95) { v.status="이전 버전"; changed=true; }
  }
  return { app:a, changed };
}
async function init() {
  if (invoke) {
    try {
      data = await invoke("load_data");
      tools = await invoke("tool_check");
    } catch (e) {
      loadFailed = true;
      data = demoData();
      tools = { rclone:false, gh:false, cargo:false, unzip:false };
      setTimeout(() => log(`[실패] 실제 데이터를 못 읽었어요: ${e} 샘플 화면이라 저장은 막아뒀어요.`), 0);
    }
  } else data = demoData();
  if (!invoke) { tools = { rclone:true, gh:true, cargo:true, unzip:true };
    const demoMethods = (web) => web ? [
      {id:"d1",group:"BuildTest",label:"BuildTest 방식 — 베타 배포",description:"zip을 풀고 deploy.sh beta 실행. 베타(폰)에서 먼저 확인하는 순서예요.",command:"",workdir:"",confirm:""},
      {id:"d2",group:"배포",label:"베타 배포 (./deploy.sh beta)",description:"폰 베타 포트에 배포해요.",command:"",workdir:"musenews",confirm:""},
      {id:"d3",group:"배포",label:"메인 배포 (./deploy.sh)",description:"폰 메인 포트에 배포해요. 베타 확인 후에만요.",command:"",workdir:"musenews",confirm:"main"},
      {id:"d4",group:"Cargo",label:"cargo build --release  (musenews)",description:"릴리스 빌드예요. 결과는 target/release 안에 생겨요.",command:"cargo build --release",workdir:"musenews",confirm:""},
      {id:"d5",group:"README",label:"README: ./deploy.sh beta",description:"README에 적힌 빌드/실행 명령을 그대로 실행해요.",command:"./deploy.sh beta",workdir:"musenews",confirm:""},
    ] : [
      {id:"e0",group:"설치",label:".deb 빌드·설치 (Ubuntu 빠른 빌드)",description:"Ubuntu .deb만 빠르게 만들어 ~/.local에 설치해요(sudo 없음, 메뉴 등록 포함). 내부 프로그램 기본 방법이에요.",command:"",workdir:"",confirm:""},
      {id:"e1",group:"BuildTest",label:"BuildTest 방식 — 빌드 후 실행 테스트",description:"감지→Ubuntu 빠른 빌드(.deb만)→.deb 안 실행 파일 테스트. AppImage는 최종 때만.",command:"",workdir:"",confirm:""},
      {id:"e2",group:"스크립트",label:"./build-appimage.sh",description:"최종 배포용 AppImage를 빌드해요. 베타·메인은 .deb 빠른 빌드.",command:"",workdir:"buffloexplorer",confirm:""},
      {id:"e3",group:"스크립트",label:"./build-appimage.sh --install-deps --install",description:"의존성을 설치하고 AppImage를 빌드·설치해요. 처음 빌드할 때 써요.",command:"",workdir:"buffloexplorer",confirm:""},
      {id:"e4",group:"스크립트",label:"./build-fast.sh",description:"빠른 빌드 스크립트예요.",command:"",workdir:"buffloexplorer",confirm:""},
      {id:"e5",group:"Cargo",label:"cargo build --release  (buffloexplorer/src-tauri)",description:"릴리스 빌드예요. 결과는 target/release 안에 생겨요.",command:"cargo build --release",workdir:"buffloexplorer/src-tauri",confirm:""},
      {id:"e6",group:"Cargo",label:"cargo test  (buffloexplorer/crates/explorer-core)",description:"테스트만 돌려요. 결과는 알림창 로그로 나와요.",command:"cargo test",workdir:"buffloexplorer/crates/explorer-core",confirm:""},
      {id:"e7",group:"README",label:"README: ./build-appimage.sh --install",description:"README에 적힌 빌드/실행 명령을 그대로 실행해요.",command:"",workdir:"buffloexplorer",confirm:""},
    ];
    zips = [
      {name:"buffloexplorer-261223-v28.zip",path:"~/bufflo/zip/buffloexplorer-261223-v28.zip",size:360000,modified_ms:Date.parse("2026-12-23T09:00:00"),app_id:"explorer",blocked:false,web:false,has_deploy:false,new_version:"v28",upgraded_version:"v28",methods:demoMethods(false)},
      {name:"buffloexplorer-261222-v27.zip",path:"~/bufflo/zip/buffloexplorer-261222-v27.zip",size:354374,modified_ms:Date.parse("2026-12-22T16:09:00"),app_id:"explorer",blocked:false,web:false,has_deploy:false,new_version:"",upgraded_version:"",methods:demoMethods(false)},
      {name:"musenews-261222-v16.zip",path:"~/bufflo/zip/musenews-261222-v16.zip",size:34475,modified_ms:Date.parse("2026-12-22T16:11:00"),app_id:"musenews",blocked:false,web:true,has_deploy:true,new_version:"",upgraded_version:"",methods:demoMethods(true)},
      {name:"omaview-261222-v1.zip",path:"~/bufflo/zip/omaview-261222-v1.zip",size:134650,modified_ms:Date.parse("2026-12-22T20:07:00"),app_id:"omaview",blocked:false,web:false,has_deploy:false,new_version:"",upgraded_version:"",studio_json_name:"omaview/omaview-studio.json",methods:demoMethods(false)},
      {name:"omacapture-261222-v1.zip",path:"~/bufflo/zip/omacapture-261222-v1.zip",size:108173,modified_ms:Date.parse("2026-12-22T20:11:00"),app_id:"omacapture",blocked:false,web:false,has_deploy:false,new_version:"",upgraded_version:"",studio_json_name:"omacapture/omacapture-studio.json",methods:demoMethods(false)},
      {name:"musenews-261222-v15.zip",path:"~/bufflo/zip/musenews-261222-v15.zip",size:34000,modified_ms:Date.parse("2026-12-22T04:46:00"),app_id:"musenews",blocked:true,web:true,has_deploy:true,new_version:"",upgraded_version:"",methods:demoMethods(true)},
      {name:"buffloexplorer-261221-v26.zip",path:"~/bufflo/zip/buffloexplorer-261221-v26.zip",size:340000,modified_ms:Date.parse("2026-12-21T15:00:00"),app_id:"explorer",blocked:true,web:false,has_deploy:false,new_version:"",upgraded_version:"",methods:demoMethods(false)},
      {name:"bufflostudio-261222-v10.zip",path:"~/bufflo/zip/bufflostudio-261222-v10.zip",size:120000,modified_ms:Date.parse("2026-12-22T23:30:00"),app_id:"studio",blocked:false,web:false,has_deploy:false,new_version:"",upgraded_version:"",studio_json_name:"bufflostudio/bufflostudio-studio.json",methods:demoMethods(false)},
      {name:"mystery.zip",path:"~/bufflo/zip/mystery.zip",size:12345,modified_ms:Date.parse("2026-12-22T10:00:00"),app_id:"",blocked:false,web:false,has_deploy:false,new_version:"",upgraded_version:"",failure_reason:"파일명 패턴 불일치 (예: 이름-YYMMDD-v10.zip)이고 studio json도 없어요",methods:[]},
    ];
    lastScanStats = { scanned: 9, recognized: 8, new_apps: 2, upgraded_apps: 1, failed: 1 };
    scanFailures = [{ name: "mystery.zip",
      reason: "파일명 패턴 불일치 (예: 이름-YYMMDD-v10.zip)이고 zip 안에 studio json도 없어요" }];
    cleanupPreview = {
      keep: [
        { name: "buffloexplorer-261223-v28.zip", app_name: "BuffloExplorer", version_label: "v28", size: 360000, dest_rel: "" },
        { name: "musenews-261222-v16.zip", app_name: "musenews", version_label: "v16", size: 34475, dest_rel: "" },
      ],
      move_items: [
        { name: "buffloexplorer-261222-v27.zip", app_name: "BuffloExplorer", version_label: "v27", size: 354374, dest_rel: "backup/BuffloExplorer/buffloexplorer-261222-v27.zip" },
        { name: "buffloexplorer-261221-v26.zip", app_name: "BuffloExplorer", version_label: "v26", size: 340000, dest_rel: "backup/BuffloExplorer/buffloexplorer-261221-v26.zip" },
        { name: "musenews-261222-v15.zip", app_name: "musenews", version_label: "v15", size: 34000, dest_rel: "backup/musenews/musenews-261222-v15.zip" },
      ],
      skipped: [{ name: "mystery.zip", reason: "파일명에서 버전을 못 읽어 정리 대상에서 뺐어요" }],
      keep_bytes: 394475, move_bytes: 728374,
    };
    folderBackupPreview = { source: "~/bufflo/zip",
      dest: "~/bufflo/zip-백업-261222-2330", dest_name: "zip-백업-261222-2330",
      format: "folder", file_count: 9, total_bytes: 1500000, free_bytes: 80000000000, enough: true };
    const ex = data.apps.find(x => x.id === "explorer");
    if (ex) { ex.latest = "v28"; ex.detected_version = "v28"; ex.versionup_version = "v28"; }
    justAddedIds = new Set(["omaview", "omacapture"]);
    for (const id of justAddedIds) {
      const a = data.apps.find(x => x.id === id);
      if (a) a.new_app_seen = false;
    }
  }
  const selfReg = ensureSelfApp();
  if (selfReg && selfReg.changed && invoke && !loadFailed) await save();
  const wantApp = new URLSearchParams(location.search).get("app");
  selId = data.apps.some(a => a.id === wantApp) ? wantApp : data.apps[0]?.id;
  const themeSel = $("#theme");
  themeSel.innerHTML = THEMES.map(([v,l]) => `<option value="${v}">${l}</option>`).join("");
  themeSel.value = data.settings.theme || "cafe";
  document.body.dataset.theme = themeSel.value;
  themeSel.onchange = async () => {
    document.body.dataset.theme = themeSel.value;
    data.settings.theme = themeSel.value; await save();
  };
  $("#lang").value = data.settings.lang || "ko";
  $("#lang").onchange = async e => { data.settings.lang = e.target.value; await save();
    log(e.target.value === "ko" ? "한국어로 저장했어요" : "Saved language: English (labels stay Korean in v2)"); };
  $("#tool-status").textContent =
    `rclone ${tools.rclone?"✓":"✗"} · gh ${tools.gh?"✓":"✗"} · cargo ${tools.cargo?"✓":"✗"}`;
  document.querySelectorAll("#tabs button").forEach(b =>
    b.onclick = () => { tab = b.dataset.tab; renderTab(); });
  document.querySelectorAll("#menu button").forEach(b => b.onclick = async () => {
    const act = b.dataset.act;
    if (act === "scan") { tab = "build"; renderTab(); scan(true); }
    if (act === "settings") renderSettings();
    if (act === "self-register") {
      const r = ensureSelfApp();
      if (!r) { log("[자기 등록] 앱 목록을 못 읽었어요"); return; }
      if (r.changed) await save();
      selId = r.app.id; tab = "upload";
      log(`[자기 등록] 112 OMA Build Studio ${r.app.latest} 등록됐어요. buildstudio zip을 내부용 폴더에 넣고 다시 스캔하면 빌드·게시 준비가 돼요. 게시는 업로드 탭에서 직접 눌러요.`);
      render(); scan(true);
    }
    if (act === "add-app") {
      const name = prompt("앱 이름"); if (!name) return;
      const id = name.toLowerCase().replace(/[^a-z0-9]+/g, "");
      if (!id) { log("앱 이름에 영문/숫자가 있어야 목록 id를 만들 수 있어요"); return; }
      if (data.apps.some(x => x.id === id)) { log("같은 이름의 앱이 이미 있어요"); return; }
      data.apps.push({ id, name, kind:"desktop", latest:"", zip_prefix:id, design:"",
        features:[], memo:"", links:[], github:"", site:"", versions:[],
        alarm_seen_version:"",detected_version:"",versionup_version:"",new_app_seen:true });
      selId = id; tab = "design"; await save(); render();
    }
  });
  $("#term-clear").onclick = () => { logQueue = []; $("#term-body").textContent = ""; };
  $("#term-toggle").onclick = e => {
    $("#term").classList.toggle("closed");
    e.target.textContent = $("#term").classList.contains("closed") ? "펼치기" : "접기";
  };
  if (listen) {
    // v56 파일 자동 이동 로그 (설정에서 켠 경우에만 백엔드가 보낸다)
    listen("file-router-log", e => log(String(e.payload ?? "")));
    listen("job-done", async e => {
      const payload = e.payload && typeof e.payload === "object" ? e.payload : {jobId:String(e.payload)};
      const id = String(payload.jobId || "");
      const key = activeJobs.get(id);
      activeJobs.delete(id); activeJobMeta.delete(id); pipeRunning.delete(id);
      const pj = pipeJobStep[id]; delete pipeJobStep[id];
      const pub = publishJobApp[id]; delete publishJobApp[id];
      if (pub && !pub.dry) {
        const pa = data.apps.find(x => x.id === pub.appId);
        if (pa) {
          const prev = publishCurrent(pa) || {};
          const keepInbox = !!(pub.inbox_path || prev.inbox_path);
          const finalState = pub.state === "failed" && keepInbox ? "partial"
            : (pub.state || (pub.ok ? "success" : "failed"));
          const finalDetail = (pub.detail || prev.detail || "") +
            (keepInbox && !(pub.detail || "").includes("대기함 완료") ? " · 대기함 완료(이전)" : "");
          await publishSave(pa, { state: finalState,
            detail: finalDetail,
            github_url: pub.github_url || prev.github_url || "",
            release_url: pub.release_url || prev.release_url || "",
            inbox_path: pub.inbox_path || prev.inbox_path || "",
            github_reason: pub.github_reason || "",
            release_reason: pub.release_reason || "",
            artifact_kind: pub.artifactKind || prev.artifact_kind || "" });
          log(`[게시] ${pa.name} ${pub.version} 결과 기록했어요.`);
          renderTab();
        }
      }
      if (pj) {
        if (typeof payload.ok === "boolean") pj.ok = payload.ok;
        const pa = data.apps.find(x => x.id === pj.appId);
        if (pa && pj.ok) {
          const patch = {}; patch[pj.step] = true;
          if (pj.step === "beta") patch.beta_ok = false;
          await pipeSave(pa, patch);
          log(`[단계] ${pa.name} ${pj.step} 완료로 기록했어요. 다음 단계는 직접 클릭하세요.`);
        } else if (pa) {
          log(`[단계] ${pa.name} ${pj.step} 실패라 완료로 기록하지 않았어요.`);
          renderTab();
        }
      }
      if (key === "folder-backup") scan(true); // 백업 후 다시 스캔해서 개수 확인
      if (jobWaiters[id]) { const w = jobWaiters[id]; delete jobWaiters[id];
        w({ ok: typeof payload.ok === "boolean" ? payload.ok : !!(pj && pj.ok) || !!(pub && pub.ok),
            reason: payload.reason || "" }); }
    });
    listen("job-log", e => {
      const payload = e.payload && typeof e.payload === "object" ? e.payload : {jobId:"", line:String(e.payload)};
      const raw = String(payload.line ?? "");
      log(raw);
      const onlyId = String(payload.jobId || "");
      if (onlyId && pipeJobStep[onlyId]) {
        if (raw.startsWith("[완료]")) pipeJobStep[onlyId].ok = true;
        if (raw.startsWith("[실패]")) pipeJobStep[onlyId].ok = false;
      }
      for (const id of Object.keys(publishJobApp).filter(id => !onlyId || id === onlyId)) {
        if (raw.startsWith("[완료]")) publishJobApp[id].ok = true;
        if (raw.startsWith("[실패]")) publishJobApp[id].ok = false;
        const m = raw.match(/@@PUBLISH@@\s*(\{.*\})/);
        if (m) { try { const ev = JSON.parse(m[1]);
          Object.assign(publishJobApp[id], { state:ev.state, detail:ev.detail,
            github_url:ev.github_url, release_url:ev.release_url, inbox_path:ev.inbox_path,
            github_reason:ev.github_reason || "", release_reason:ev.release_reason || "" });
        } catch {} }
      }
      // BuffloVersions 가져오기에서 새 버전이 보이면 상단 알람에도 올려요.
      // 값이 실제로 커질 때만 다시 그려서 긴 로그에서 화면이 멈추지 않아요.
      const line = String(e.payload);
      if (line.length > 2000) return;
      let changed = false;
      for (const a of data.apps) {
        const ln = latestNum(a);
        if (ln === null) continue;
        if (!line.includes(a.id) && !line.includes(a.name)) continue;
        for (const m of line.matchAll(/v(\d+)\b/g)) {
          const n = Number(m[1]);
          const prev = serverAlarms[a.id] ? Number(serverAlarms[a.id].slice(1)) : 0;
          if (n > ln && n > prev) { serverAlarms[a.id] = "v" + n; changed = true; }
        }
      }
      if (changed) { renderAlarm(); renderTree(); }
    });
  }
  render();
  if (new URLSearchParams(location.search).get("expand")) {
    const sel = document.querySelector("[data-method-sel]");
    if (sel) sel.size = 9;
  }
  log(`OMA Build Studio v3 · 앱 ${data.apps.length}개 · 이전 버전 히스토리 ${data.apps.reduce((n,a)=>n+(a.versions?.length||0),0)}건 · 감지만 하고 자동 실행 안 해요`);
  if (!invoke) {
    log("[스캔] 스캔한 zip 9개 · 인식 8개 · 새앱 2개 · 버전업 1개 · 실패 1개 (자동 빌드 안 함)");
    log("[알람] 새앱 2개 · 새버전 1개 — 상단 알람을 펼치면 목록에서 한 번에 확인할 수 있어요");
    log("[인식 실패] 1개 — 파일별 이유는 빌드 탭 인식 실패 목록에서 보세요");
    log("(샘플 화면이에요. 실제 데이터는 앱을 실행하면 기록 기준으로 채워져요)");
  } else {
    // 자동인식이 켜진 경우에만 시작할 때 감지해요. 빌드/배포/이동은 버튼으로만.
    if (autoRecognitionEnabled()) scan(false);
    else log("[자동인식] 꺼져 있어요. 다시 스캔 버튼을 눌러야 zip을 인식해요.");
  }
}
init();
