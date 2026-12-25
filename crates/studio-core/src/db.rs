//! v11: SQLite storage (studio.db). Replaces data.json as the source of
//! truth; JSON remains only for export/import and the OneMoreApp upload.
use crate::{AppEntry, Settings, StudioData, VersionEntry};
use rusqlite::{params, Connection};
use std::path::Path;

pub const SCHEMA_VERSION: i64 = 4; // v70: apps.app_no

fn open(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS apps(
           id TEXT PRIMARY KEY, position INTEGER NOT NULL, name TEXT NOT NULL,
           kind TEXT NOT NULL, latest TEXT NOT NULL DEFAULT '',
           zip_prefix TEXT NOT NULL DEFAULT '', design TEXT NOT NULL DEFAULT '',
           features_json TEXT NOT NULL DEFAULT '[]', memo TEXT NOT NULL DEFAULT '',
           links_json TEXT NOT NULL DEFAULT '[]', github TEXT NOT NULL DEFAULT '',
           site TEXT NOT NULL DEFAULT '', last_run_method TEXT NOT NULL DEFAULT '',
           alarm_seen_version TEXT NOT NULL DEFAULT '',
           detected_version TEXT NOT NULL DEFAULT '',
           versionup_version TEXT NOT NULL DEFAULT '',
           new_app_seen INTEGER NOT NULL DEFAULT 0,
           source TEXT NOT NULL DEFAULT '',
           app_no INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS versions(
           app_id TEXT NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
           position INTEGER NOT NULL, version TEXT NOT NULL,
           date TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '',
           blocked INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT '',
           memo TEXT NOT NULL DEFAULT '',
           PRIMARY KEY(app_id, position));
         CREATE TABLE IF NOT EXISTS memos(
           id INTEGER PRIMARY KEY AUTOINCREMENT, app_id TEXT NOT NULL,
           version TEXT NOT NULL DEFAULT '', body TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS scan_records(
           id INTEGER PRIMARY KEY AUTOINCREMENT, scanned_at INTEGER NOT NULL,
           zip_path TEXT NOT NULL, app_id TEXT NOT NULL DEFAULT '',
           version_label TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT '',
           reason TEXT NOT NULL DEFAULT '');",
    )
    .map_err(|e| e.to_string())?;
    // v12 migration for a studio.db created by v11: add the column if
    // the existing apps table does not have it yet.
    let has_new_app_seen = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(apps)")
            .map_err(|e| e.to_string())?;
        let cols = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?;
        let mut found = false;
        for c in cols {
            if c.map_err(|e| e.to_string())? == "new_app_seen" {
                found = true;
            }
        }
        found
    };
    if !has_new_app_seen {
        conn.execute(
            "ALTER TABLE apps ADD COLUMN new_app_seen INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| e.to_string())?;
        // Apps already in a v11 DB are known apps, not new alarms.
        conn.execute("UPDATE apps SET new_app_seen=1", [])
            .map_err(|e| e.to_string())?;
    }
    // v46 migration: v45 added AppEntry.source (release/internal folder)
    // but never stored it, so the tree grouping was lost on restart.
    let has_source = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(apps)")
            .map_err(|e| e.to_string())?;
        let cols = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?;
        let mut found = false;
        for c in cols {
            if c.map_err(|e| e.to_string())? == "source" {
                found = true;
            }
        }
        found
    };
    if !has_source {
        conn.execute(
            "ALTER TABLE apps ADD COLUMN source TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    // v70 migration: fixed app number column.
    let has_app_no = {
        let mut stmt = conn.prepare("PRAGMA table_info(apps)").map_err(|e| e.to_string())?;
        let cols = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?;
        let mut found = false;
        for c in cols { if c.map_err(|e| e.to_string())? == "app_no" { found = true; } }
        found
    };
    if !has_app_no {
        conn.execute("ALTER TABLE apps ADD COLUMN app_no INTEGER NOT NULL DEFAULT 0", [])
            .map_err(|e| e.to_string())?;
    }
    conn.execute(
        "INSERT INTO meta(key,value) VALUES('schema_version',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![SCHEMA_VERSION.to_string()],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn)
}

pub fn db_has_data(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let Ok(conn) = open(path) else { return false };
    conn.query_row("SELECT COUNT(*) FROM apps", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)
        .unwrap_or(false)
}

/// v36: build/publish history must survive a stale whole-data save
/// (scan snapshot taken before a step finished, or a second Studio
/// window saving its older copy). save_db replaces every table, so
/// before replacing, union the history maps already in the DB with
/// the incoming ones: keys only in the DB are kept, completed step
/// flags are never un-done by an older copy, and an explicit reset
/// tombstone from the UI still wins.
fn merge_history_map(existing: &str, incoming: &str) -> String {
    let parse = |t: &str| -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str::<serde_json::Value>(t)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    };
    let mut out = parse(existing);
    for (k, v) in parse(incoming) {
        let reset = v.get("reset").and_then(|x| x.as_bool()) == Some(true);
        match (out.get(&k).and_then(|x| x.as_object().cloned()),
               v.as_object().cloned()) {
            (Some(mut old), Some(new)) if !reset => {
                for (fk, fv) in new {
                    let done_flag = matches!(fk.as_str(),
                        "checked" | "pushed" | "beta" | "main");
                    if done_flag
                        && old.get(&fk).and_then(|x| x.as_bool()) == Some(true)
                        && fv.as_bool() == Some(false) {
                        continue;
                    }
                    old.insert(fk, fv);
                }
                out.insert(k, serde_json::Value::Object(old));
            }
            _ => { out.insert(k, v); }
        }
    }
    serde_json::to_string(&serde_json::Value::Object(out))
        .unwrap_or_else(|_| incoming.to_string())
}

pub fn save_db(path: &Path, data: &StudioData) -> Result<(), String> {
    // Preserve history keys a stale copy does not know about (v36).
    let mut data_owned;
    let data = if db_has_data(path) && !(data.settings.fresh_started && data.apps.is_empty()) {
        match load_db(path) {
            Ok(existing) => {
                data_owned = data.clone();
                data_owned.settings.pipeline_state = merge_history_map(
                    &existing.settings.pipeline_state,
                    &data.settings.pipeline_state);
                data_owned.settings.github_publish_state = merge_history_map(
                    &existing.settings.github_publish_state,
                    &data.settings.github_publish_state);
                &data_owned
            }
            Err(_) => data,
        }
    } else { data };
    let mut conn = open(path)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute_batch(
        "DELETE FROM memos; DELETE FROM versions; DELETE FROM apps; DELETE FROM settings;",
    )
    .map_err(|e| e.to_string())?;
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO apps(id,position,name,kind,latest,zip_prefix,design,features_json,memo,links_json,github,site,last_run_method,alarm_seen_version,detected_version,versionup_version,new_app_seen,source,app_no)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            )
            .map_err(|e| e.to_string())?;
        for (i, a) in data.apps.iter().enumerate() {
            stmt.execute(params![
                a.id,
                i as i64,
                a.name,
                a.kind,
                a.latest,
                a.zip_prefix,
                a.design,
                serde_json::to_string(&a.features).unwrap_or_else(|_| "[]".into()),
                a.memo,
                serde_json::to_string(&a.links).unwrap_or_else(|_| "[]".into()),
                a.github,
                a.site,
                a.last_run_method,
                a.alarm_seen_version,
                a.detected_version,
                a.versionup_version,
                a.new_app_seen as i64,
                a.source,
                a.app_no as i64
            ])
            .map_err(|e| e.to_string())?;
        }
    }
    {
        let mut stmt = tx
            .prepare("INSERT INTO versions(app_id,position,version,date,note,blocked,status,memo) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)")
            .map_err(|e| e.to_string())?;
        for a in &data.apps {
            for (i, v) in a.versions.iter().enumerate() {
                stmt.execute(params![
                    a.id,
                    i as i64,
                    v.version,
                    v.date,
                    v.note,
                    v.blocked as i64,
                    v.status,
                    v.memo
                ])
                .map_err(|e| e.to_string())?;
            }
        }
    }
    {
        let mut stmt = tx
            .prepare("INSERT INTO memos(app_id,version,body) VALUES(?1,?2,?3)")
            .map_err(|e| e.to_string())?;
        for a in &data.apps {
            if !a.memo.is_empty() {
                stmt.execute(params![a.id, "", a.memo])
                    .map_err(|e| e.to_string())?;
            }
            for v in &a.versions {
                if !v.memo.is_empty() {
                    stmt.execute(params![a.id, v.version, v.memo])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }
    let settings_json = serde_json::to_string(&data.settings).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO settings(key,value) VALUES('settings_json',?1)",
        params![settings_json],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO meta(key,value) VALUES('history_merged',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![if data.history_merged { "1" } else { "0" }],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

pub fn load_db(path: &Path) -> Result<StudioData, String> {
    let conn = open(path)?;
    let mut stmt = conn
        .prepare("SELECT id,name,kind,latest,zip_prefix,design,features_json,memo,links_json,github,site,last_run_method,alarm_seen_version,detected_version,versionup_version,new_app_seen,source,app_no FROM apps ORDER BY position")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(AppEntry {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                latest: r.get(3)?,
                zip_prefix: r.get(4)?,
                design: r.get(5)?,
                features: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                memo: r.get(7)?,
                links: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
                github: r.get(9)?,
                site: r.get(10)?,
                versions: Vec::new(),
                last_run_method: r.get(11)?,
                alarm_seen_version: r.get(12)?,
                detected_version: r.get(13)?,
                versionup_version: r.get(14)?,
                new_app_seen: r.get::<_, i64>(15)? != 0,
                source: r.get(16)?,
                app_no: r.get::<_, i64>(17).unwrap_or(0).max(0) as u32,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut apps = Vec::new();
    for row in rows {
        apps.push(row.map_err(|e| e.to_string())?);
    }
    drop(stmt);
    let mut stmt = conn
        .prepare("SELECT app_id,version,date,note,blocked,status,memo FROM versions ORDER BY app_id,position")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                VersionEntry {
                    version: r.get(1)?,
                    date: r.get(2)?,
                    note: r.get(3)?,
                    blocked: r.get::<_, i64>(4)? != 0,
                    status: r.get(5)?,
                    memo: r.get(6)?,
                },
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (app_id, v) = row.map_err(|e| e.to_string())?;
        if let Some(a) = apps.iter_mut().find(|a| a.id == app_id) {
            a.versions.push(v);
        }
    }
    drop(stmt);
    let settings: Settings = conn
        .query_row(
            "SELECT value FROM settings WHERE key='settings_json'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let history_merged = conn
        .query_row(
            "SELECT value FROM meta WHERE key='history_merged'",
            [],
            |r| r.get::<_, String>(0),
        )
        .map(|v| v == "1")
        .unwrap_or(false);
    Ok(StudioData {
        apps,
        settings,
        history_merged,
    })
}

/// Append one scan record (zip recognition result). Scan history is kept
/// across saves; save_db never touches this table.
pub fn record_scan(
    path: &Path,
    zip_path: &str,
    app_id: &str,
    version_label: &str,
    status: &str,
    reason: &str,
) {
    if let Ok(conn) = open(path) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let _ = conn.execute(
            "INSERT INTO scan_records(scanned_at,zip_path,app_id,version_label,status,reason) VALUES(?1,?2,?3,?4,?5,?6)",
            params![now, zip_path, app_id, version_label, status, reason],
        );
    }
}

pub fn scan_record_count(path: &Path) -> i64 {
    open(path)
        .and_then(|c| {
            c.query_row("SELECT COUNT(*) FROM scan_records", [], |r| r.get(0))
                .map_err(|e| e.to_string())
        })
        .unwrap_or(0)
}

/// JSON export (same shape as the old data.json / OneMoreApp upload).
pub fn export_json(data: &StudioData) -> Result<String, String> {
    serde_json::to_string_pretty(data).map_err(|e| e.to_string())
}
/// JSON import (old data.json shape).
pub fn import_json(text: &str) -> Result<StudioData, String> {
    let mut data: StudioData = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // Restoring an exported/old JSON list: those are known apps. New
    // apps recognized later are set unconfirmed by the merge/scan code.
    for a in &mut data.apps {
        a.new_app_seen = true;
    }
    Ok(data)
}
