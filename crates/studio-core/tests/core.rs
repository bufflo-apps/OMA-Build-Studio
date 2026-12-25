use studio_core::*;

#[test]
fn seed_has_apps_and_studio() {
    let d = seed_data();
    assert!(d.apps.len() >= 25);
    assert!(d.apps.iter().any(|a| a.id == "studio"));
    assert!(d.apps.iter().any(|a| a.kind == "web"));
    assert!(!d.settings.auto_backup);
}

#[test]
fn version_sort_desc() {
    let mut vs = vec![
        VersionEntry {
            version: "v9".into(),
            ..Default::default()
        },
        VersionEntry {
            version: "v27".into(),
            ..Default::default()
        },
        VersionEntry {
            version: "v10".into(),
            ..Default::default()
        },
    ];
    sort_versions_desc(&mut vs);
    assert_eq!(vs[0].version, "v27");
    assert_eq!(vs[2].version, "v9");
}

#[test]
fn zip_parse_and_blocked() {
    assert_eq!(
        parse_zip_name("buffloexplorer-261222-v27.zip"),
        Some(("buffloexplorer".to_string(), 27))
    );
    let d = seed_data();
    let ex = d.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert!(zip_blocked(ex, "buffloexplorer-261222-v26.zip"));
    assert!(!zip_blocked(ex, "buffloexplorer-261222-v27.zip"));
    assert!(is_web_zip("musenews-261222-v16.zip"));
    assert!(!is_web_zip("buffloexplorer-261222-v27.zip"));
    assert_eq!(
        app_for_zip(&d.apps, "buffloall-261222-v11.zip").unwrap().id,
        "all"
    );
}

#[test]
fn history_seed_counts_and_latest_on_top() {
    let d = seed_data();
    assert_eq!(d.apps.len(), 30);
    let total: usize = d.apps.iter().map(|a| a.versions.len()).sum();
    assert!(total >= 300, "history entries: {total}");
    for a in &d.apps {
        assert!(!a.versions.is_empty(), "{} has no history", a.id);
        assert_eq!(a.versions[0].status, "최신", "{} top not latest", a.id);
        assert_eq!(a.versions[0].version, a.latest, "{} latest mismatch", a.id);
        assert!(!a.versions[0].blocked);
    }
    let ex = d.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert!(ex.versions.len() >= 15);
    let sw = d.apps.iter().find(|a| a.id == "buffsw").unwrap();
    assert!(sw
        .versions
        .iter()
        .any(|v| v.version == "v58~v64" && v.status == "폐기"));
    let ad = d.apps.iter().find(|a| a.id == "admin").unwrap();
    assert!(ad.versions.iter().any(|v| v.status == "거부됨"));
    assert_eq!(ad.versions[0].version, "v5");
}

#[test]
fn merge_keeps_user_edits_and_memo() {
    // Simulate v1 data.json: one app, single latest entry, user edits.
    let mut old = seed_data();
    old.history_merged = false;
    old.apps.retain(|a| a.id == "explorer");
    let a = &mut old.apps[0];
    a.design = "내가 고친 설계".into();
    a.versions = vec![
        VersionEntry {
            version: "v27".into(),
            date: "".into(),
            note: "옛 메모".into(),
            blocked: false,
            status: "".into(),
            memo: "내 메모 보존".into(),
        },
        VersionEntry {
            version: "v99".into(),
            date: "2026-12-22".into(),
            note: "손으로 기록".into(),
            blocked: false,
            status: "최신".into(),
            memo: "".into(),
        },
    ];
    a.latest = "v99".into();
    let merged = merge_with_seed(old);
    assert_eq!(merged.apps.len(), 30, "first merge adds missing apps");
    let ex = merged.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert_eq!(ex.design, "내가 고친 설계");
    assert_eq!(ex.latest, "v99", "newer hand-recorded latest stays");
    assert_eq!(ex.versions[0].version, "v99");
    let v27 = ex.versions.iter().find(|v| v.version == "v27").unwrap();
    assert_eq!(v27.memo, "내 메모 보존");
    assert!(
        v27.note.contains("압축"),
        "note updated from record: {}",
        v27.note
    );
    assert!(
        ex.versions.len() >= 15,
        "history filled: {}",
        ex.versions.len()
    );
    // Second merge must not resurrect a deleted app.
    let mut again = merged.clone();
    again.apps.retain(|a| a.id != "dock");
    let again = merge_with_seed(again);
    assert!(!again.apps.iter().any(|a| a.id == "dock"));
    assert_eq!(again.apps.len(), 29);
}

#[test]
fn detect_methods_from_zip_contents() {
    let entries: Vec<String> = [
        "app/build-appimage.sh",
        "app/build-fast.sh",
        "app/install-appimage.sh",
        "app/src-tauri/Cargo.toml",
        "app/crates/core/Cargo.toml",
        "app/README.md",
        "app/BuffloApp.AppImage",
        "app/mybin",
        "app/package.json",
        "app/Makefile",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let readme = "## 빌드\n```bash\n./build-appimage.sh --install-deps --install\ncargo tauri build\n```\n설명 문장 ./not-a-command 아님\n";
    let methods = detect_run_methods(
        &entries,
        &["app/mybin".into()],
        false,
        readme,
        "app",
        r#"{"scripts":{"dev":"vite","build":"vite build"}}"#,
        "app",
        "all: build\nbuild:\n\tcargo build\ninstall:\n\tcp x y\n",
        "app",
    );
    let labels: Vec<&str> = methods.iter().map(|m| m.label.as_str()).collect();
    assert!(labels.iter().any(|l| l.contains("BuildTest")), "{labels:?}");
    // v54: .deb 빌드·설치 방법이 데스크탑 앱에 항상 나와요 (내부 기본).
    let deb = methods.iter().find(|m| m.label.starts_with(".deb 빌드·설치")).unwrap();
    assert!(deb.command.contains("cargo tauri build --bundles deb"), "{}", deb.command);
    assert!(deb.command.contains(".local/opt"), "{}", deb.command);
    // v36: beta BuildTest is Ubuntu .deb only, never AppImage packaging.
    let bt = methods.iter().find(|m| m.group == "BuildTest").unwrap();
    assert!(bt.command.contains("cargo tauri build --bundles deb"), "{}", bt.command);
    assert!(!bt.command.contains("build-appimage.sh --install"), "{}", bt.command);
    assert!(labels.contains(&"./build-appimage.sh"));
    assert!(labels.contains(&"./build-fast.sh"));
    assert!(labels.contains(&"./build-appimage.sh --install-deps --install"));
    assert!(labels
        .iter()
        .any(|l| l.starts_with("cargo build --release")));
    assert!(labels.iter().any(|l| l.starts_with("cargo test")));
    assert!(labels.contains(&"npm run dev"));
    assert!(labels.contains(&"make install"));
    assert!(labels.iter().any(|l| l.contains("AppImage 실행")));
    assert!(labels.iter().any(|l| l.contains("바이너리 실행: mybin")));
    assert!(labels.contains(&"README: cargo tauri build"));
    // No duplicates, every method explains itself.
    let mut ids: Vec<&str> = methods.iter().map(|m| m.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), methods.len());
    assert!(methods.iter().all(|m| !m.description.is_empty()));
}

#[test]
fn detect_web_deploy_methods() {
    let entries: Vec<String> = [
        "musenews/deploy.sh",
        "musenews/Cargo.toml",
        "musenews/README.md",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let methods = detect_run_methods(
        &entries,
        &[],
        true,
        "./deploy.sh beta\n",
        "musenews",
        "",
        "",
        "",
        "",
    );
    let labels: Vec<&str> = methods.iter().map(|m| m.label.as_str()).collect();
    assert!(labels.iter().any(|l| l.contains("BuildTest")), "{labels:?}");
    assert!(labels.iter().any(|l| l.contains("베타 배포")));
    let main = methods
        .iter()
        .find(|m| m.label.contains("메인 배포"))
        .unwrap();
    assert_eq!(main.confirm, "main");
    assert_eq!(main.workdir, "musenews");
}

#[test]
fn zipinfo_and_new_version() {
    let (name, exec) = parse_zipinfo_line(
        "-rwxrwx---  3.0 unx        18 tx       18 stor 26-Dec-22 07:32 app/run.sh",
    )
    .unwrap();
    assert_eq!(name, "app/run.sh");
    assert!(exec);
    assert!(parse_zipinfo_line("Archive: x.zip").is_none());

    let d = seed_data();
    let ex = d.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert_eq!(
        zip_new_version(ex, "buffloexplorer-261223-v28.zip").as_deref(),
        Some("v28")
    );
    // Old / discarded / current zips are never a new version.
    assert_eq!(zip_new_version(ex, "buffloexplorer-261222-v27.zip"), None);
    assert_eq!(zip_new_version(ex, "buffloexplorer-261222-v23.zip"), None);
    // Dismissed alarm stays quiet until an even newer zip.
    let mut seen = ex.clone();
    seen.alarm_seen_version = "v28".into();
    assert_eq!(
        zip_new_version(&seen, "buffloexplorer-261223-v28.zip"),
        None
    );
    assert_eq!(
        zip_new_version(&seen, "buffloexplorer-261224-v29.zip").as_deref(),
        Some("v29")
    );
}

#[test]
fn discarded_higher_versions_blocked_and_not_new() {
    let d = seed_data();
    let sw = d.apps.iter().find(|a| a.id == "buffsw").unwrap();
    // v58~v64 are discarded even though they are above latest v57.
    for n in [58, 60, 64] {
        let zip = format!("buffsw-web-261221-v{n}.zip");
        assert!(zip_blocked(sw, &zip), "{zip} must be blocked");
        assert_eq!(zip_new_version(sw, &zip), None);
        assert_eq!(zip_upgraded_version(sw, &zip), None);
    }
    assert!(!zip_blocked(sw, "buffsw-web-261221-v57.zip"));
    assert_eq!(
        zip_upgraded_version(sw, "buffsw-web-261223-v65.zip").as_deref(),
        Some("v65")
    );
    let ad = d.apps.iter().find(|a| a.id == "admin").unwrap();
    assert!(zip_blocked(ad, "buffloadmin-261221-v53.zip"));
    assert_eq!(zip_new_version(ad, "buffloadmin-261221-v54.zip"), None);
}

#[test]
fn settings_partial_json_uses_defaults() {
    let s: Settings = serde_json::from_str(r#"{"zip_dir":"/tmp/z"}"#).unwrap();
    assert_eq!(s.zip_dir, "/tmp/z");
    assert!(s.build_dir.ends_with("/bin/build"), "{}", s.build_dir);
    assert_eq!(s.rclone_remote, "");
    assert!(s.auto_recognition_enabled);
    assert!(!s.forgejo_enabled);
    assert!(!s.google_upload_enabled);
    assert!(!s.github_upload_enabled);
    assert!(!s.auto_backup);
}

#[test]
fn readme_main_deploy_needs_confirm_and_script_names_quoted() {
    let entries: Vec<String> = ["app/deploy.sh", "app/my script.sh"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let methods = detect_run_methods(
        &entries,
        &[],
        true,
        "./deploy.sh\n./deploy.sh beta\n",
        "app",
        "",
        "",
        "",
        "",
    );
    let readme_main = methods
        .iter()
        .find(|m| m.label == "README: ./deploy.sh")
        .unwrap();
    assert_eq!(readme_main.confirm, "main");
    let script = methods
        .iter()
        .find(|m| m.label.contains("my script.sh"))
        .unwrap();
    assert!(
        script.command.contains("'./my script.sh'"),
        "{}",
        script.command
    );
}

#[test]
fn studio_v13_latest_and_history_count() {
    let d = seed_data();
    assert_eq!(d.apps.len(), 30);
    let total: usize = d.apps.iter().map(|a| a.versions.len()).sum();
    assert_eq!(total, 324);
    let st = d.apps.iter().find(|a| a.id == "studio").unwrap();
    assert_eq!(st.latest, "v13");
    assert_eq!(st.versions[0].version, "v13");
    assert_eq!(st.versions[0].status, "최신");
    assert!(zip_blocked(st, "bufflostudio-261223-v12.zip"));
    assert!(!zip_blocked(st, "bufflostudio-261223-v13.zip"));
    assert!(st.new_app_seen);
    assert!(!d.settings.alarm_expanded);
}

#[test]
fn onemoreapp_endpoint_and_payload() {
    assert_eq!(
        onemoreapp_endpoint("http://127.0.0.1:18330/", "/api/studio/import").unwrap(),
        "http://127.0.0.1:18330/api/studio/import"
    );
    assert!(onemoreapp_endpoint("127.0.0.1:18330", "/api/studio/import").is_err());
    assert!(onemoreapp_endpoint("http://x", "api/studio/import").is_err());
    assert!(onemoreapp_endpoint("http://x", "/api/../etc").is_err());
    let d = seed_data();
    let (json, apps, versions) = onemoreapp_payload(&d, "").unwrap();
    assert_eq!(apps, 30);
    assert_eq!(versions, 324);
    assert!(json.contains("\"BuffloStudio\""));
    let (json, apps, versions) = onemoreapp_payload(&d, "studio").unwrap();
    assert_eq!(apps, 1);
    assert_eq!(versions, 13);
    assert!(json.contains("\"bufflostudio\""));
    assert!(onemoreapp_payload(&d, "없는앱").is_err());
    // v60: OMA 공백 이름과 옛 latest를 보내는 복사본에서 정규화한다.
    let mut d2 = seed_data();
    d2.apps[0].name = "OMA Zip".into();
    d2.apps[0].latest = "v9".into();
    d2.apps[0].versions.push(VersionEntry {
        version: "v30".into(), status: "최신".into(), ..Default::default()
    });
    let (json, _, _) = onemoreapp_payload(&d2, &d2.apps[0].id.clone()).unwrap();
    assert!(json.contains("\"OMA-Zip\""));
    assert!(json.contains("\"latest\":\"v30\""));
    // Old data.json without the new settings fields still parses.
    let old: StudioData = serde_json::from_str("{\"apps\":[]}").unwrap();
    assert_eq!(old.settings.onemoreapp_path, "");
    assert_eq!(old.settings.onemoreapp_url, "");
    // v6: studio json auto-save defaults on for old data.json too.
    assert!(old.settings.studio_json_auto_save);
    // v13 pipeline defaults for old data.json / studio.db settings.
    assert_eq!(old.settings.server_host, "");
    assert_eq!(old.settings.forgejo_url, "");
    assert_eq!(old.settings.pipeline_state, "{}");
}

// ---------- v6: zip 안 studio json 자동 인식 ----------

const OMAVIEW_JSON: &str = r#"{"apps":[{"id":"omaview","name":"OMA View","kind":"desktop",
"latest":"v1","zip_prefix":"omaview","design":"ACDSee-style image viewer",
"features":["Folder tree + thumbnail grid"],"memo":"v1 first delivery","links":[],
"github":"","site":"","versions":[{"version":"v1","date":"2026-12-22",
"note":"First version","blocked":false,"status":"최신","memo":""}],
"last_run_method":"","alarm_seen_version":""}]}"#;

#[test]
fn studio_json_entry_names() {
    assert!(is_studio_json_entry("omaview/omaview-studio.json"));
    assert!(is_studio_json_entry("studio.json"));
    assert!(is_studio_json_entry("app/studio.json"));
    assert!(!is_studio_json_entry("package.json"));
    assert!(!is_studio_json_entry("app/data.json"));
    assert!(!is_studio_json_entry("omaview-studio.json.bak"));
}

#[test]
fn studio_json_adds_new_app_and_is_idempotent() {
    let mut d = seed_data();
    let before = d.apps.len();
    let (reports, errors) = merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(reports.len(), 1);
    assert!(reports[0].added_app && reports[0].changed);
    assert_eq!(reports[0].app_name, "OMA View");
    assert_eq!(reports[0].versions_total, 1);
    assert_eq!(reports[0].versions_added, 1);
    assert_eq!(d.apps.len(), before + 1);
    let a = d.apps.iter().find(|a| a.id == "omaview").unwrap();
    assert_eq!(a.latest, "v1");
    assert_eq!(a.versions[0].status, "최신");
    assert!(!zip_blocked(a, "omaview-261222-v1.zip"));

    // Re-scanning the same zip must change nothing (no re-save/re-log).
    let snapshot = d.apps.clone();
    let (reports, _) = merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    assert!(!reports[0].added_app);
    assert!(!reports[0].changed);
    assert_eq!(reports[0].versions_added, 0);
    assert_eq!(reports[0].versions_updated, 0);
    assert_eq!(d.apps, snapshot);
}

#[test]
fn studio_json_merge_keeps_user_edits_and_memo() {
    let mut d = seed_data();
    merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    // Bufflo edits the app and writes a version memo.
    {
        let a = d.apps.iter_mut().find(|a| a.id == "omaview").unwrap();
        a.design = "내가 고친 설계".into();
        a.memo = "내 메모".into();
        a.versions[0].memo = "v1 메모".into();
        a.last_run_method = "m123".into();
        a.alarm_seen_version = "v1".into();
    }
    // v2 zip json: updated design/memo, v1 note corrected, v2 added.
    let v2 = OMAVIEW_JSON
        .replace(r#""latest":"v1""#, r#""latest":"v2""#)
        .replace("ACDSee-style image viewer", "바뀐 설계")
        .replace("First version", "First version (수정)")
        .replace(
            r#""last_run_method":"""#,
            r#""last_run_method":"다른값""#,
        )
        .replace(
            r#""versions":[{"version":"v1""#,
            r#""versions":[{"version":"v2","date":"2026-12-23","note":"Second","blocked":false,"status":"최신","memo":""},{"version":"v1""#,
        );
    let (reports, errors) = merge_studio_json_texts(&mut d.apps, &[v2]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(reports[0].versions_added, 1);
    assert_eq!(reports[0].versions_updated, 1);
    assert!(reports[0].changed);
    let a = d.apps.iter().find(|a| a.id == "omaview").unwrap();
    assert_eq!(a.design, "내가 고친 설계", "user edit preserved");
    assert_eq!(a.memo, "내 메모");
    assert_eq!(a.last_run_method, "m123", "local UI state preserved");
    assert_eq!(a.alarm_seen_version, "v1");
    assert_eq!(a.latest, "v2");
    assert_eq!(a.versions.len(), 2);
    assert_eq!(a.versions[0].version, "v2");
    assert_eq!(a.versions[0].status, "최신");
    let v1 = a.versions.iter().find(|v| v.version == "v1").unwrap();
    assert_eq!(
        v1.note, "First version (수정)",
        "duplicate takes newest info"
    );
    assert_eq!(v1.memo, "v1 메모", "version memo preserved");
    assert_eq!(v1.status, "빌드 금지", "stale latest demoted");
    assert!(v1.blocked);
}

#[test]
fn studio_json_old_zip_does_not_downgrade() {
    let mut d = seed_data();
    merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    {
        let a = d.apps.iter_mut().find(|a| a.id == "omaview").unwrap();
        a.latest = "v3".into();
        a.versions[0].note = "새 기록".into();
        a.versions[0].status = "빌드 금지".into();
        a.versions[0].blocked = true;
        a.versions.push(VersionEntry {
            version: "v3".into(),
            status: "최신".into(),
            ..Default::default()
        });
        sort_versions_desc(&mut a.versions);
    }
    // The old v1 zip is scanned again: latest and records must not rewind.
    let (reports, _) = merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    // v70: the only allowed change is the one-time name unification
    // to the number-table name (OMA View -> OMA-View); records/latest
    // must not rewind, and a third scan changes nothing.
    let _ = &reports;
    let (reports2, _) = merge_studio_json_texts(&mut d.apps, &[OMAVIEW_JSON.to_string()]);
    assert!(
        !reports2[0].changed,
        "old json changed something: {reports2:?}"
    );
    let a = d.apps.iter().find(|a| a.id == "omaview").unwrap();
    assert_eq!(a.latest, "v3");
    let v1 = a.versions.iter().find(|v| v.version == "v1").unwrap();
    assert_eq!(v1.note, "새 기록");
}

#[test]
fn studio_json_broken_and_single_app() {
    let mut d = seed_data();
    let (reports, errors) = merge_studio_json_texts(
        &mut d.apps,
        &["{깨진 json".to_string(), OMAVIEW_JSON.to_string()],
    );
    assert_eq!(errors.len(), 1);
    assert_eq!(reports.len(), 1, "broken json does not stop the others");
    // Single app object (no apps wrapper) also parses.
    let one = r#"{"id":"omacapture","name":"OMA Capture","kind":"desktop","latest":"v1",
      "zip_prefix":"omacapture","versions":[{"version":"v1","status":"최신"}]}"#;
    let (reports, errors) = merge_studio_json_texts(&mut d.apps, &[one.to_string()]);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(reports[0].added_app);
    assert!(d.apps.iter().any(|a| a.id == "omacapture"));
}

// ---------- v10: recognition, cleanup plan, folder backup ----------

fn scan_input(name: &str) -> ZipScanInput {
    ZipScanInput {
        name: name.into(),
        path: format!("~/bufflo/zip/{name}"),
        size: 1000,
        modified_ms: 1,
        ..Default::default()
    }
}

#[test]
fn v10_filename_shapes() {
    for (name, base, ver) in [
        ("buffloexplorer-261222-v27.zip", "buffloexplorer", 27),
        ("buffloexplorer-20261222-v27.zip", "buffloexplorer", 27),
        ("BuffloExplorer-261222-V27.ZIP", "BuffloExplorer", 27),
        ("bufflo-explorer_v27.zip", "bufflo-explorer", 27),
        ("buffloexplorer.v27.zip", "buffloexplorer", 27),
        ("BuffloExplorerV27.zip", "BuffloExplorer", 27),
        ("buffloexplorer-261222-v0.27.0.zip", "buffloexplorer", 27),
        ("buffloexplorer-v27-final.zip", "buffloexplorer", 27),
        ("buffloexplorer-261222-27.zip", "buffloexplorer", 27),
        ("buffloexplorer_27.zip", "buffloexplorer", 27),
        ("oma-view-261222-v1.zip", "oma-view", 1),
        ("buffsw-261222-v57.zip", "buffsw", 57),
        // v12 repeated downloads: same app/version, not a failure.
        ("buffloall-261222-v7(2).zip", "buffloall", 7),
        ("bufflobookmark-261220-v8(1).zip", "bufflobookmark", 8),
        ("buffloall-261222-v7 (2).zip", "buffloall", 7),
        ("buffloall-261222-v7(12).ZIP", "buffloall", 7),
    ] {
        let p = parse_zip_filename(name).unwrap_or_else(|| panic!("parse {name}"));
        assert_eq!((p.base.as_str(), p.version), (base, ver), "{name}");
        assert_eq!(p.version_label, format!("v{ver}"));
    }
    for bad in [
        "readme.zip",
        "backup.zip",
        "app-261222.zip",
        "app-v0.zip",
        "app-v7(copy).zip",
        "noext",
    ] {
        assert!(parse_zip_filename(bad).is_none(), "{bad} must not parse");
    }
    // Studio json entry name variants.
    assert!(is_studio_json_entry("app/BuffloExplorer-Studio.JSON"));
    assert!(is_studio_json_entry("app/buffloexplorer_studio.json"));
}

#[test]
fn v10_name_normalization_matching() {
    let d = seed_data();
    // The v9 hole: seed prefix "buffsw-web" vs real file "buffsw-...".
    assert_eq!(
        app_for_zip(&d.apps, "buffsw-261222-v57.zip").unwrap().id,
        "buffsw"
    );
    assert_eq!(
        app_for_zip(&d.apps, "Bufflo-Explorer_261222_V27.ZIP")
            .unwrap()
            .id,
        "explorer"
    );
    assert_eq!(
        app_for_zip(&d.apps, "explorer-261222-v27.zip").unwrap().id,
        "explorer"
    );
    assert_eq!(
        app_for_zip(&d.apps, "download-manager-261222-v7.zip")
            .unwrap()
            .id,
        "dlmgr"
    );
    // Music vs Music Docker must not cross-match.
    assert_eq!(
        app_for_zip(&d.apps, "bufflomusic-261222-v40.zip")
            .unwrap()
            .id,
        "music"
    );
    assert_eq!(
        app_for_zip(&d.apps, "bufflomusic-docker-261222-v7.zip")
            .unwrap()
            .id,
        "music-docker"
    );
    assert!(app_for_zip(&d.apps, "brandnewapp-261222-v1.zip").is_none());
}

#[test]
fn v10_version_compare_numeric() {
    use std::cmp::Ordering::*;
    assert_eq!(compare_versions("v10", "v9"), Greater);
    assert_eq!(compare_versions("v9", "v10"), Less);
    assert_eq!(compare_versions("0.10.0", "v9"), Greater);
    assert_eq!(compare_versions("v0.10.0", "0.9.0"), Greater);
    assert_eq!(delivery_version("0.28.0"), Some(28));
    // Semver latest: older zip blocked, newer zip is a version-up.
    let mut d = seed_data();
    let a = d.apps.iter_mut().find(|a| a.id == "zip").unwrap();
    a.latest = "0.28.0".into();
    assert!(zip_blocked(a, "bufflozip-261222-v27.zip"));
    assert_eq!(
        zip_upgraded_version(a, "bufflozip-261222-v29.zip").as_deref(),
        Some("v29")
    );
}

#[test]
fn v10_recognize_new_app_without_studio_json() {
    let mut d = seed_data();
    let inputs = vec![
        scan_input("onemoreapp-261222-v1.zip"),
        scan_input("oma-view-261222-v2.zip"),
        scan_input("mystery.zip"),
    ];
    let r = recognize_scan(&mut d.apps, &inputs, true);
    assert_eq!(r.scanned, 3);
    assert_eq!(r.recognized, 2);
    assert_eq!(r.new_apps, 2, "{r:?}");
    assert_eq!(r.failed, 1);
    assert!(r.failures[0].reason.contains("파일명 패턴 불일치"));
    assert!(r.changed);
    let oma = d.apps.iter().find(|a| a.id == "onemoreapp").unwrap();
    assert_eq!(oma.latest, "v1");
    assert_eq!(oma.kind, "web");
    // Idempotent: same folder scanned again changes nothing.
    let snapshot = d.apps.clone();
    let r2 = recognize_scan(&mut d.apps, &inputs, true);
    assert_eq!(r2.new_apps, 0);
    assert!(!r2.changed);
    assert_eq!(d.apps, snapshot);
}

#[test]
fn v10_recognize_versionup_survives_latest_move() {
    let mut d = seed_data();
    // Explorer recorded latest is the history top; feed the next version
    // with a name variant and no studio json.
    let cur = d
        .apps
        .iter()
        .find(|a| a.id == "explorer")
        .unwrap()
        .latest
        .clone();
    let next = delivery_version(&cur).unwrap() + 1;
    let name = format!("Bufflo-Explorer_261223_V{next}.ZIP");
    let r = recognize_scan(&mut d.apps, &[scan_input(&name)], true);
    assert_eq!(r.upgraded_apps, 1, "{r:?}");
    let a = d.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert_eq!(a.latest, format!("v{next}"));
    assert_eq!(a.versionup_version, format!("v{next}"));
    assert_eq!(a.detected_version, format!("v{next}"));
    // Alarm/list still see it after latest moved (the v9 bug).
    assert_eq!(
        zip_new_version(a, &name).as_deref(),
        Some(format!("v{next}").as_str())
    );
    assert_eq!(
        zip_upgraded_version(a, &name).as_deref(),
        Some(format!("v{next}").as_str())
    );
    // Discarded higher versions never become a version-up (buffsw v64).
    let r = recognize_scan(&mut d.apps, &[scan_input("buffsw-261223-v64.zip")], true);
    assert_eq!(r.upgraded_apps, 0);
    let sw = d.apps.iter().find(|a| a.id == "buffsw").unwrap();
    assert_ne!(sw.latest, "v64");
}

#[test]
fn v10_recognize_studio_json_variants_and_failures() {
    let mut d = seed_data();
    // Studio json with variant id/name connects to the existing app,
    // and a broken json is a listed failure, not silence.
    let json = r#"{"apps":[{"id":"Bufflo-Explorer","name":"Bufflo Explorer","kind":"desktop",
      "latest":"v99","zip_prefix":"bufflo_explorer",
      "versions":[{"version":"v99","status":"최신","note":"새 버전"}]}]}"#;
    let mut good = scan_input("buffloexplorer-261223-v99.zip");
    good.studio_texts = vec![json.into()];
    let mut broken = scan_input("bufflozip-261223-v29.zip");
    broken.studio_texts = vec!["{깨진".into()];
    let mut damaged = scan_input("bufflotree-261223-v13.zip");
    damaged.inspect_error = "unzip 종료 코드 Some(9)".into();
    let before = d.apps.len();
    let r = recognize_scan(&mut d.apps, &[good, broken, damaged], true);
    assert_eq!(d.apps.len(), before, "no duplicate app: {r:?}");
    let ex = d.apps.iter().find(|a| a.id == "explorer").unwrap();
    assert_eq!(ex.latest, "v99");
    assert_eq!(ex.versionup_version, "v99");
    assert!(r
        .failures
        .iter()
        .any(|f| f.reason.contains("studio json 파싱 실패")));
    assert!(r.failures.iter().any(|f| f.reason.contains("zip 손상")));
    // Filename recognition still worked for the damaged zip's app.
    assert!(r.recognized_zips.iter().any(|z| z.app_id == "tree"));
}

#[test]
fn v10_cache_invalidation_and_backup_dirs() {
    let key = zip_cache_key("/z/app-v1.zip", 100, 42);
    assert!(zip_cache_fresh(&key, "/z/app-v1.zip", 100, 42));
    assert!(
        !zip_cache_fresh(&key, "/z/app-v1.zip", 101, 42),
        "size changed"
    );
    assert!(
        !zip_cache_fresh(&key, "/z/app-v1.zip", 100, 43),
        "mtime changed"
    );
    assert!(!zip_cache_fresh(&key, "/z/app-v2.zip", 100, 42), "new file");
    for dir in ["backup", "backups", "zip-백업-261222-2330", "backup-old"] {
        assert!(is_backup_dir_name(dir), "{dir}");
    }
    for dir in ["buffloexplorer", "src", "zip"] {
        assert!(!is_backup_dir_name(dir), "{dir}");
    }
}

#[test]
fn v10_cleanup_plan_keeps_latest_only() {
    let d = seed_data();
    let mut zips = vec![
        scan_input("buffloexplorer-261220-v25.zip"),
        scan_input("buffloexplorer-261222-v27.zip"),
        scan_input("Bufflo-Explorer_261221_V26.ZIP"),
        scan_input("bufflozip-261222-v28.zip"),
        scan_input("bufflozip-261220-v27.zip"),
        scan_input("mystery.zip"),
        scan_input("unknownapp-261222-v1.zip"),
    ];
    for (i, z) in zips.iter_mut().enumerate() {
        z.modified_ms = 100 + i as u64;
        z.size = 10;
    }
    let plan = plan_old_zip_cleanup(&d.apps, &zips);
    let keep: Vec<&str> = plan.keep.iter().map(|k| k.name.as_str()).collect();
    assert!(keep.contains(&"buffloexplorer-261222-v27.zip"), "{keep:?}");
    assert!(keep.contains(&"bufflozip-261222-v28.zip"));
    let mv: Vec<&str> = plan.move_items.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(mv.len(), 3, "{mv:?}");
    assert!(
        !mv.contains(&"buffloexplorer-261222-v27.zip"),
        "latest never moves"
    );
    assert!(plan
        .move_items
        .iter()
        .all(|m| m.dest_rel.starts_with("backup/")));
    assert_eq!(plan.move_bytes, 30);
    assert_eq!(plan.skipped.len(), 2, "unparseable + unknown skipped");
    // Same-version duplicates: newest file stays, the other moves.
    let mut dup = vec![
        scan_input("bufflozip-261222-v28.zip"),
        scan_input("bufflozip-261221-v28.zip"),
    ];
    dup[0].modified_ms = 200;
    dup[1].modified_ms = 100;
    let plan = plan_old_zip_cleanup(&d.apps, &dup);
    assert_eq!(plan.keep.len(), 1);
    assert_eq!(plan.keep[0].name, "bufflozip-261222-v28.zip");
    assert_eq!(plan.move_items.len(), 1);
    // Destination naming never overwrites.
    assert_eq!(
        unique_dest_name("app-v1.zip", &["app-v1.zip".into(), "app-v1-2.zip".into()]),
        "app-v1-3.zip"
    );
    assert_eq!(unique_dest_name("app-v1.zip", &[]), "app-v1.zip");
}

#[test]
fn v10_folder_backup_helpers() {
    assert_eq!(
        folder_backup_name("zip", "261222-2330", "folder"),
        "zip-백업-261222-2330"
    );
    assert_eq!(
        folder_backup_name("zip", "261222-2330", "zip"),
        "zip-백업-261222-2330.zip"
    );
    assert_eq!(
        folder_backup_name("zip", "261222-2330", "tar"),
        "zip-백업-261222-2330.tar.gz"
    );
    let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 1000000 400000 600000 40% /home\n";
    assert_eq!(parse_df_available_kb(df), Some(600000));
    assert_eq!(parse_df_available_kb(""), None);
}

#[test]
fn sqlite_roundtrip_and_json_export_import() {
    let dir = std::env::temp_dir().join(format!("studio-db-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("studio.db");
    let mut data = seed_data();
    data.apps[0].memo = "앱 메모".into();
    data.apps[0].versions[0].memo = "버전 메모".into();
    data.settings.zip_dir = "/tmp/zips".into();
    data.settings.alarm_expanded = true;
    data.apps[1].new_app_seen = false;
    db::save_db(&db, &data).unwrap();
    assert!(db::db_has_data(&db));
    let loaded = db::load_db(&db).unwrap();
    assert_eq!(loaded.apps.len(), data.apps.len());
    assert_eq!(loaded.apps[0].id, data.apps[0].id);
    assert_eq!(loaded.apps[0].memo, "앱 메모");
    assert_eq!(loaded.apps[0].versions[0].memo, "버전 메모");
    assert_eq!(loaded.apps[0].versions.len(), data.apps[0].versions.len());
    assert_eq!(loaded.settings.zip_dir, "/tmp/zips");
    assert!(loaded.settings.alarm_expanded);
    assert!(!loaded.apps[1].new_app_seen);
    assert_eq!(loaded.history_merged, data.history_merged);
    // Scan records survive a later save.
    db::record_scan(&db, "/tmp/zips/a-261223-v1.zip", "a", "v1", "인식", "");
    db::save_db(&db, &loaded).unwrap();
    assert_eq!(db::scan_record_count(&db), 1);
    // JSON export/import (old data.json shape) still works.
    let json = db::export_json(&loaded).unwrap();
    let imported = db::import_json(&json).unwrap();
    assert_eq!(imported.apps.len(), loaded.apps.len());
    assert_eq!(
        imported.apps[0].versions[0].version,
        loaded.apps[0].versions[0].version
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v12_duplicate_download_names_are_recognized_not_failures() {
    let mut d = seed_data();
    let inputs = vec![
        scan_input("buffloall-261222-v7(2).zip"),
        scan_input("bufflobookmark-261220-v8(1).zip"),
        scan_input("buffloall-261222-v7 (3).zip"),
    ];
    let r = recognize_scan(&mut d.apps, &inputs, true);
    assert_eq!(r.scanned, 3);
    assert_eq!(r.recognized, 3, "{r:?}");
    assert_eq!(r.failed, 0, "{r:?}");
    assert!(r.failures.is_empty());
    assert_eq!(
        r.recognized_zips
            .iter()
            .filter(|z| z.app_id == "all" && z.version_label == "v7")
            .count(),
        2
    );
    assert!(r
        .recognized_zips
        .iter()
        .any(|z| z.app_id == "bookmark" && z.version_label == "v8"));
}

#[test]
fn v36_stale_save_keeps_build_and_publish_history() {
    let dir = std::env::temp_dir().join(format!("studio-hist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("studio.db");
    let mut d = seed_data();
    d.settings.pipeline_state =
        r#"{"dlmgr@v8":{"version":"v8","checked":true,"beta":true,"main":true},"bufflosystem@v6":{"version":"v6","beta":true}}"#.into();
    d.settings.github_publish_state =
        r#"{"dlmgr@v8":{"version":"v8","state":"success"}}"#.into();
    db::save_db(&db, &d).unwrap();
    // A stale copy (scan snapshot / second window) that never saw the
    // history saves over it: history keys must survive.
    let mut stale = seed_data();
    stale.settings.pipeline_state = "{}".into();
    stale.settings.github_publish_state = "{}".into();
    db::save_db(&db, &stale).unwrap();
    let loaded = db::load_db(&db).unwrap();
    assert!(loaded.settings.pipeline_state.contains("dlmgr@v8"),
        "{}", loaded.settings.pipeline_state);
    assert!(loaded.settings.pipeline_state.contains("bufflosystem@v6"));
    assert!(loaded.settings.github_publish_state.contains("dlmgr@v8"));
    // An explicit reset tombstone still wins over the preserved copy.
    let mut reset = loaded.clone();
    reset.settings.pipeline_state =
        r#"{"dlmgr@v8":{"version":"v8","reset":true}}"#.into();
    db::save_db(&db, &reset).unwrap();
    let loaded = db::load_db(&db).unwrap();
    assert!(loaded.settings.pipeline_state.contains("\"reset\":true"),
        "{}", loaded.settings.pipeline_state);
    assert!(loaded.settings.pipeline_state.contains("bufflosystem@v6"));
}

#[test]
fn v41_bundle_and_studio_json_filename_independent() {
    let mut d = seed_data();
    // Bundle container + its inner app zips as separate inputs, exactly
    // as the UI sends them for 분리본-5개-261223.zip.
    let mut bundle = scan_input("분리본-5개-261223.zip");
    bundle.inner_zips = vec![
        "omatreesize-261223-v1.zip".into(),
        "omanetdrive-261223-v1.zip".into(),
        "omasysteminfo-261223-v1.zip".into(),
        "omaminiplayer-261223-v1.zip".into(),
        "omastickymemo-261223-v1.zip".into(),
    ];
    let mut mini = scan_input("omaminiplayer-261223-v1.zip");
    mini.studio_texts = vec![r#"{"apps":[{"id":"omaminiplayer","name":"OMA Mini Player","kind":"desktop","latest":"v1","zip_prefix":"omaminiplayer","versions":[{"version":"v1","status":"최신"}]}]}"#.into()];
    // Filename with no version at all, identified only by studio json.
    let mut odd = scan_input("다운로드한파일.zip");
    odd.studio_texts = vec![r#"{"apps":[{"id":"omaoddapp","name":"OMA Odd","kind":"desktop","latest":"v3","zip_prefix":"omaoddapp","versions":[{"version":"v3","status":"최신"}]}]}"#.into()];
    let inputs = vec![bundle, mini, odd,
        scan_input("omatreesize-261223-v1.zip"),
        scan_input("omanetdrive-261223-v1.zip"),
        scan_input("omasysteminfo-261223-v1.zip"),
        scan_input("omastickymemo-261223-v1.zip")];
    let r = recognize_scan(&mut d.apps, &inputs, true);
    assert_eq!(r.failed, 0, "{r:?}");
    assert_eq!(r.recognized, inputs.len(), "{r:?}");
    // Separated Mini Player is its own app at v1, not folded into the
    // old BuffloMiniPlayer seed (miniplayer v4) that blocked beta.
    let mp = d.apps.iter().find(|a| a.id == "omaminiplayer").unwrap();
    assert_eq!(mp.latest, "v1");
    assert!(!zip_blocked(mp, "omaminiplayer-261223-v1.zip"));
    assert!(d.apps.iter().any(|a| a.id == "omaoddapp" && a.latest == "v3"));
    for id in ["omatreesize","omanetdrive","omasysteminfo","omastickymemo"] {
        assert!(d.apps.iter().any(|a| a.id == id), "{id} missing");
    }
}

#[test]
fn v44_fresh_start_plan_keeps_new_oma_and_internal_latest() {
    let mk = |name: &str, size: u64| studio_core::ZipScanInput {
        name: name.into(), path: format!("/zip/{name}"), size,
        modified_ms: 1, ..Default::default()
    };
    let zips = vec![
        mk("omazip-261224-v30.zip", 10),
        mk("bufflozip-261223-v29.zip", 10),
        mk("1단계-6개-261224.zip", 10),
        mk("분리본-5개-261223.zip", 10),
        mk("bufflostudio-261224-v44.zip", 10),
        mk("bufflostudio-261223-v43.zip", 10),
        mk("buffsw-server-261223-v9.zip", 10),
        mk("buffsw-server-261223-v8.zip", 10),
        mk("buffloall-261222-v11.zip", 10),
        mk("mystery.zip", 10),
    ];
    let plan = studio_core::plan_fresh_start(&zips, "261224");
    let keep: Vec<&str> = plan.keep.iter().map(|k| k.name.as_str()).collect();
    let mv: Vec<&str> = plan.move_items.iter().map(|k| k.name.as_str()).collect();
    assert!(keep.contains(&"omazip-261224-v30.zip"));
    assert!(keep.contains(&"1단계-6개-261224.zip"));
    assert!(keep.contains(&"bufflostudio-261224-v44.zip"));
    assert!(keep.contains(&"buffsw-server-261223-v9.zip"));
    assert!(keep.contains(&"buffloall-261222-v11.zip"));
    assert!(mv.contains(&"bufflozip-261223-v29.zip"));
    assert!(mv.contains(&"분리본-5개-261223.zip"));
    assert!(mv.contains(&"bufflostudio-261223-v43.zip"));
    assert!(mv.contains(&"buffsw-server-261223-v8.zip"));
    assert!(mv.contains(&"mystery.zip"));
    assert_eq!(plan.backup_rel, "backup/261224-옛이름");
    assert!(plan.move_items.iter().all(|m| m.dest_rel.starts_with("backup/261224-옛이름/")));
}

#[test]
fn v45_app_group_and_settings_defaults() {
    assert_eq!(app_group("OMA-Zip", ""), "release");
    assert_eq!(app_group("BuffloStudio", ""), "internal");
    assert_eq!(app_group("BuffloZip", "release"), "release");
    assert_eq!(app_group("OMA-Zip", "internal"), "internal");
    let s = Settings::default();
    assert!(!s.auto_move_old_versions);
    // v52: beta off by default; old settings JSON without the field
    // also reads as off, explicit true turns it on.
    assert!(!s.beta_build_enabled);
    let old: Settings = serde_json::from_str(r#"{"zip_dir":"/tmp/z"}"#).unwrap();
    assert!(!old.beta_build_enabled);
    let on: Settings =
        serde_json::from_str(r#"{"zip_dir":"/tmp/z","beta_build_enabled":true}"#).unwrap();
    assert!(on.beta_build_enabled);
    assert!(s.internal_zip_dir.is_empty());
}

#[test]
fn v48_oma_rename_seed_and_detected_zip_merge_into_one() {
    // Bufflo 2026-12-24: seed "zip"/BuffloZip + detected
    // omazip-261224-v30.zip (studio json id bufflozip, prefix omazip)
    // split into omazip + OMA-Zip entries; push then found no zip.
    let mut d = seed_data();
    let before = d.apps.len();
    let json = r#"{"apps":[{"id":"bufflozip","name":"OMA-Zip","kind":"desktop",
      "latest":"v30","zip_prefix":"omazip",
      "versions":[{"version":"v30","status":"최신","note":"Renamed"}]}]}"#;
    let mut input = scan_input("omazip-261224-v30.zip");
    input.studio_texts = vec![json.into()];
    input.source = "release".into();
    let r = recognize_scan(&mut d.apps, &[input], true);
    assert_eq!(d.apps.len(), before, "no duplicate entry: {r:?}");
    let zips: Vec<_> = d.apps.iter().filter(|a| {
        normalize_name(&a.zip_prefix) == "omazip" || a.id == "omazip" || a.id == "zip"
    }).collect();
    assert_eq!(zips.len(), 1, "one canonical entry: {zips:?}");
    let a = zips[0];
    assert_eq!(a.id, "omazip");
    assert_eq!(a.name, "OMA-Zip");
    assert_eq!(a.zip_prefix, "omazip");
    assert_eq!(a.latest, "v30");
    assert!(a.versions.len() > 1, "seed history preserved");
    assert_eq!(
        app_for_zip(&d.apps, "omazip-261224-v30.zip").unwrap().id,
        "omazip"
    );
    // Idempotent rescan: still one entry, nothing changes.
    let snapshot = d.apps.clone();
    let mut again = scan_input("omazip-261224-v30.zip");
    again.studio_texts = vec![json.into()];
    again.source = "release".into();
    let r2 = recognize_scan(&mut d.apps, &[again], true);
    assert_eq!(d.apps.len(), before);
    assert!(!r2.changed, "{r2:?}");
    assert_eq!(d.apps, snapshot);
}

#[test]
fn v48_dedupe_saved_duplicates_but_keeps_miniplayer_separate() {
    // Entries already split in the DB by v47: filename app + json app.
    let mut apps = vec![
        AppEntry {
            id: "omatree".into(),
            name: "omatree".into(),
            kind: "desktop".into(),
            latest: "v14".into(),
            zip_prefix: "omatree".into(),
            detected_version: "v14".into(),
            versions: vec![VersionEntry {
                version: "v14".into(),
                status: "최신".into(),
                memo: "내 메모".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        AppEntry {
            id: "bufflotree".into(),
            name: "OMA-Tree".into(),
            kind: "desktop".into(),
            latest: "v14".into(),
            zip_prefix: "omatree".into(),
            versions: vec![
                VersionEntry {
                    version: "v14".into(),
                    status: "최신".into(),
                    ..Default::default()
                },
                VersionEntry {
                    version: "v13".into(),
                    status: "빌드 금지".into(),
                    blocked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        AppEntry {
            id: "miniplayer".into(),
            name: "BuffloMiniPlayer".into(),
            kind: "desktop".into(),
            latest: "v4".into(),
            zip_prefix: "bufflominiplayer".into(),
            ..Default::default()
        },
        AppEntry {
            id: "omaminiplayer".into(),
            name: "OMA Mini Player".into(),
            kind: "desktop".into(),
            latest: "v3".into(),
            zip_prefix: "omaminiplayer".into(),
            ..Default::default()
        },
    ];
    assert!(dedupe_apps(&mut apps));
    assert_eq!(apps.len(), 3, "tree merged, miniplayers separate: {apps:?}");
    let tree = apps.iter().find(|a| a.id == "omatree").unwrap();
    assert_eq!(tree.name, "OMA-Tree");
    assert_eq!(tree.latest, "v14");
    assert_eq!(tree.versions.len(), 2, "history union preserved");
    assert_eq!(
        tree.versions.iter().find(|v| v.version == "v14").unwrap().memo,
        "내 메모",
        "user memo preserved"
    );
    assert_eq!(
        app_for_zip(&apps, "omatree-261224-v14.zip").unwrap().id,
        "omatree"
    );
}

#[test]
fn v49_tree_shows_only_real_oma_and_internal() {
    // Bufflo 2026-12-24: 51 old "OMA 이름" entries floated in the
    // tree with no real zip. They stay in the DB (records kept)
    // but are hidden; only OMA- with a detected real zip shows.
    let mut names: Vec<String> = (0..51).map(|i| format!("OMA Old{i}")).collect();
    names.push("OMA-Zip".into());
    names.push("OMA-Sonic".into());
    names.push("BuffloStudio".into());
    names.push("treemap".into());
    let visible = |scanned: bool, real: &[&str]| -> Vec<&String> {
        names
            .iter()
            .filter(|n| {
                let release = app_group(n, "") == "release";
                tree_visible(n, release, scanned, real.contains(&n.as_str()))
            })
            .collect()
    };
    // After scan with real zips for Zip/Sonic only: 51 old hidden.
    let after = visible(true, &["OMA-Zip", "OMA-Sonic"]);
    assert_eq!(after.len(), 4, "2 real + 2 internal: {after:?}");
    assert!(!after.iter().any(|n| n.starts_with("OMA ")));
    // OMA- without a detected real zip hides after scan too.
    assert_eq!(visible(true, &[]).len(), 2);
    // Before the first scan OMA- names show (tree not empty),
    // old OMA-space entries are already hidden.
    let before = visible(false, &[]);
    assert_eq!(before.len(), 4);
    assert!(!before.iter().any(|n| n.starts_with("OMA ")));
}

#[test]
fn v49_fresh_start_keeps_only_real_261224() {
    let mk = |name: &str| studio_core::ZipScanInput {
        name: name.into(),
        path: format!("/zip/{name}"),
        size: 10,
        modified_ms: 1,
        ..Default::default()
    };
    let zips = vec![
        mk("omasonic-261224-v22.zip"), // real
        mk("omasonic-261224-v4.zip"),  // same-date old rewrite
        mk("omalms-261224-v6.zip"),    // real (merged v6)
        mk("omalms-261224-v4.zip"),    // same-date old rewrite
        mk("omamp3-261224-v6.zip"),    // real (merged v6)
        mk("omamp3-261224-v4.zip"),
        mk("omaminiplayer-261224-v3.zip"),
        mk("omaminiplayer-261224-v2.zip"),
        mk("omazip-261225-v31.zip"), // after rename day: stays
        mk("music-sonic기준-4개-261224.zip"),
        mk("music-분리-4개-261224.zip"), // not sonic-based: moves
        mk("omaview-261223-v4.zip"),
    ];
    let plan = studio_core::plan_fresh_start(&zips, "261224");
    let keep: Vec<&str> = plan.keep.iter().map(|k| k.name.as_str()).collect();
    let mv: Vec<&str> = plan.move_items.iter().map(|k| k.name.as_str()).collect();
    for real in [
        "omasonic-261224-v22.zip",
        "omalms-261224-v6.zip",
        "omamp3-261224-v6.zip",
        "omaminiplayer-261224-v3.zip",
        "omazip-261225-v31.zip",
        "music-sonic기준-4개-261224.zip",
    ] {
        assert!(keep.contains(&real), "{real} must stay: keep={keep:?}");
    }
    for old in [
        "omasonic-261224-v4.zip",
        "omalms-261224-v4.zip",
        "omamp3-261224-v4.zip",
        "omaminiplayer-261224-v2.zip",
        "music-분리-4개-261224.zip",
        "omaview-261223-v4.zip",
    ] {
        assert!(mv.contains(&old), "{old} must move: move={mv:?}");
    }
}

#[test]
fn zipinfo_question_mark_perm_and_mp3_v6_not_blocked() {
    // v53: python zipfile zip은 권한 첫 글자가 '?' (폴더 엔트리 없음).
    let (name, exec) = parse_zipinfo_line(
        "?rw-r--r--  2.0 unx    16791 b-     6873 defN 26-Dec-23 02:23 omabookmark/README.md",
    )
    .unwrap();
    assert_eq!(name, "omabookmark/README.md");
    assert!(!exec);
    let (name, exec) = parse_zipinfo_line(
        "?rwxr-xr-x  2.0 unx    11541 b-     4171 defN 26-Dec-23 02:20 omabookmark/build-appimage.sh",
    )
    .unwrap();
    assert_eq!(name, "omabookmark/build-appimage.sh");
    assert!(exec);
    // OMA-MP3 v6는 옛 v10 기록이 있어도 진짜 목록이라 막지 않아요.
    let mut mp3 = AppEntry {
        id: "omamp3".into(),
        name: "OMA-MP3".into(),
        latest: "v10".into(),
        zip_prefix: "omamp3".into(),
        ..Default::default()
    };
    mp3.versions.push(VersionEntry {
        version: "v6".into(),
        status: "빌드 금지".into(),
        blocked: true,
        ..Default::default()
    });
    assert!(!zip_blocked(&mp3, "omamp3-261224-v6.zip"));
    assert!(zip_blocked(&mp3, "omamp3-261224-v4.zip"));
}

#[test]
fn v65_old_and_new_zip_coexist_latest_wins() {
    // Bufflo 2026-12-24: "zip 29 이전버전있으면 안되나봐"
    // bufflozip-261223-v29.zip + omazip-261224-v30.zip 동시 존재.
    let mut d = seed_data();
    let before = d.apps.len();
    let json29 = r#"{"apps":[{"id":"bufflozip","name":"BuffloZip","kind":"desktop",
      "latest":"v29","zip_prefix":"bufflozip",
      "versions":[{"version":"v29","status":"최신","note":"old"}]}]}"#;
    let json30 = r#"{"apps":[{"id":"bufflozip","name":"OMA-Zip","kind":"desktop",
      "latest":"v30","zip_prefix":"omazip",
      "versions":[{"version":"v30","status":"최신","note":"renamed"}]}]}"#;
    let mut old = scan_input("bufflozip-261223-v29.zip");
    old.studio_texts = vec![json29.into()];
    old.source = "release".into();
    let mut new = scan_input("omazip-261224-v30.zip");
    new.studio_texts = vec![json30.into()];
    new.source = "release".into();
    // 순서가 뒤집혀 들어와도 결과는 같아야 한다.
    let r = recognize_scan(&mut d.apps, &[new, old], true);
    assert_eq!(d.apps.len(), before, "옛 zip이 별도 앱을 만들면 안 됨: {r:?}");
    let a = app_for_zip(&d.apps, "omazip-261224-v30.zip").unwrap();
    assert_eq!(a.name, "OMA-Zip");
    assert_eq!(a.latest, "v30", "최신이 일괄 대상 버전");
    // 옛 zip도 같은 앱으로 붙는다.
    assert_eq!(
        app_for_zip(&d.apps, "bufflozip-261223-v29.zip").unwrap().id,
        a.id
    );
    // 옛 버전은 차단 표시, 최신은 실행 가능.
    assert!(zip_blocked(a, "bufflozip-261223-v29.zip"));
    assert!(!zip_blocked(a, "omazip-261224-v30.zip"));
    // 정리 계획: v30 유지, v29만 backup 이동 대상.
    let plan = plan_old_zip_cleanup(
        &d.apps,
        &[
            scan_input("bufflozip-261223-v29.zip"),
            scan_input("omazip-261224-v30.zip"),
        ],
    );
    let keep: Vec<&str> = plan.keep.iter().map(|k| k.name.as_str()).collect();
    let mv: Vec<&str> = plan.move_items.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(keep, ["omazip-261224-v30.zip"], "{keep:?}");
    assert_eq!(mv, ["bufflozip-261223-v29.zip"], "{mv:?}");
    assert!(plan.move_items[0].dest_rel.starts_with("backup/OMA-Zip/"));
}

#[test]
fn v70_app_number_recognition() {
    // 번호표: OMA 45개 001~045 중복 없음, Docker는 따로 151~.
    let mut nos: Vec<u32> = studio_core::APP_NUMBERS.iter().map(|e| e.no).collect();
    nos.sort_unstable();
    nos.dedup();
    assert_eq!(nos.len(), studio_core::APP_NUMBERS.len());
    assert_eq!(studio_core::app_number_for_alias("bufflobookmark"), Some(1));
    assert_eq!(studio_core::app_number_for_alias("bufflobookmarkdocker"), Some(151));
    assert_eq!(studio_core::app_number_for_alias("omazip"), Some(45));
    assert_eq!(studio_core::app_number_for_alias("bufflominiplayer"), Some(110));
    assert_eq!(studio_core::app_number_for_alias("omaminiplayer"), Some(19));
    // v71: 승인 목록 이름 변형도 같은 번호 (OMACapture/OMACOMMFTP/OMAFastCopy/OMA-Commanderftp)
    for (raw, no) in [("OMACapture",3),("OMA-Capture",3),("OMACOMMFTP",5),
        ("OMA-Commanderftp",5),("OMA-CommanderFTP",5),("commanderftp",5),
        ("OMAFastCopy",15),("OMA-FastCopy",15),("OneMoreApp",205),
        ("onemoreapp",205),("bufflocommanderrclone",6),("omadownloadmgr",12)] {
        assert_eq!(studio_core::app_number_for_alias(raw), Some(no), "{raw}");
    }
    // 파일명 번호 토큰
    let p = studio_core::parse_zip_filename("omazip-no045-261224-v31.zip").unwrap();
    assert_eq!(p.app_no, 45);
    assert_eq!(p.version, 31);
    let p = studio_core::parse_zip_filename("001-omabookmark-261224-v11.zip").unwrap();
    assert_eq!(p.app_no, 1);
    // 옛 zip + Docker 동시 존재: 번호로 갈라진다 (인식 실패 없음)
    let mut apps = vec![
        AppEntry { id: "omabookmark".into(), name: "OMA-Bookmark".into(),
            kind: "desktop".into(), latest: "v10".into(),
            zip_prefix: "omabookmark".into(), new_app_seen: true,
            ..Default::default() },
        AppEntry { id: "bufflobookmarkdocker".into(),
            name: "BuffloBookmark Docker".into(), kind: "site".into(),
            latest: "v1".into(), zip_prefix: "bufflobookmarkdocker".into(),
            new_app_seen: true, ..Default::default() },
    ];
    let inputs = vec![
        scan_input("bufflobookmark-261223-v9.zip"),
        scan_input("omabookmark-no001-261224-v11.zip"),
    ];
    let out = studio_core::recognize_scan(&mut apps, &inputs, true);
    assert_eq!(out.failed, 0, "{:?}", out.failures);
    let bm = apps.iter().find(|a| a.app_no == 1).unwrap();
    assert_eq!(bm.latest, "v11");
    assert!(apps.iter().any(|a| a.app_no == 151));
    // studio json app_no가 이름보다 우선
    let mut apps2: Vec<AppEntry> = vec![];
    let json = r#"{"apps":[{"id":"whatever","name":"이름바뀜","kind":"desktop","latest":"v31","zip_prefix":"whatever","app_no":45}]}"#;
    let mut inp = scan_input("whatever-261224-v31.zip");
    inp.studio_texts = vec![json.into()];
    let out2 = studio_core::recognize_scan(&mut apps2, &[inp], true);
    assert_eq!(out2.failed, 0, "{:?}", out2.failures);
    assert_eq!(apps2.len(), 1);
    assert_eq!(apps2[0].app_no, 45);
    assert_eq!(apps2[0].name, "OMA-Zip");
}
