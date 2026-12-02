use crate::insights::{StatsEntry, TextStats};
use crate::security::recording_paths::{is_app_generated_recording_name, recording_path};
use crate::settings::RecordingRetentionPeriod;
use crate::text_pipeline::style::AppCategory;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local, Utc};
use log::{debug, error, info, warn};
use rusqlite::{params, Connection, OptionalExtension};
use rusqlite_migration::{Migrations, M};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tauri_specta::Event;

/// Database migrations for transcription history.
/// Each migration is applied in order. The library tracks which migrations
/// have been applied using SQLite's user_version pragma.
///
/// Note: For users upgrading from tauri-plugin-sql, migrate_from_tauri_plugin_sql()
/// converts the old _sqlx_migrations table tracking to the user_version pragma,
/// ensuring migrations don't re-run on existing databases.
static MIGRATIONS: &[M] = &[
    M::up(
        "CREATE TABLE IF NOT EXISTS transcription_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_name TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            saved BOOLEAN NOT NULL DEFAULT 0,
            title TEXT NOT NULL,
            transcription_text TEXT NOT NULL
        );",
    ),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_processed_text TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_prompt TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_requested BOOLEAN NOT NULL DEFAULT 0;"),
    // Audio files whose history row is gone but whose deletion has not yet
    // succeeded (e.g. the file was locked). Retried by the retention worker.
    M::up(
        "CREATE TABLE IF NOT EXISTS pending_file_deletions (
            file_name TEXT PRIMARY KEY,
            attempts INTEGER NOT NULL DEFAULT 0,
            last_attempt INTEGER NOT NULL DEFAULT 0
        );",
    ),
    // Meeting mode: meetings and their transcribed segments.
    M::up(crate::managers::meeting::store::MEETINGS_MIGRATION),
    // Insights: recording length (for words per minute) and the app the
    // user was dictating into (for "top apps"). Both NULL on older rows.
    M::up("ALTER TABLE transcription_history ADD COLUMN duration_ms INTEGER;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN app_name TEXT;"),
    // Insights: per-dictation counts that outlive history retention.
    M::up(DICTATION_STATS_MIGRATION),
    // Dictation tools: the app category each dictation was made in, so a
    // retry reuses its style instead of Typist's own window. Only the
    // category is kept, never the app name or window title.
    M::up(
        "CREATE TABLE IF NOT EXISTS dictation_app_context (
            history_id INTEGER PRIMARY KEY,
            app_category TEXT NOT NULL
        );
        CREATE TRIGGER IF NOT EXISTS dictation_app_context_cleanup
        AFTER DELETE ON transcription_history
        BEGIN
            DELETE FROM dictation_app_context WHERE history_id = OLD.id;
        END;",
    ),
    // Meeting mode: screenshots and other files captured during a meeting.
    M::up(crate::managers::meeting::assets::MEETING_ASSETS_MIGRATION),
    // Meeting mode: notes the user types during or after a meeting.
    M::up(crate::managers::meeting::notes::MEETING_NOTES_MIGRATION),
    // Meeting mode: a title for each screenshot, and its annotations.
    M::up(crate::managers::meeting::assets::MEETING_ASSET_TITLE_MIGRATION),
    // Meeting mode: who spoke each segment (microphone or system audio).
    M::up(crate::managers::meeting::store::MEETING_SEGMENT_SPEAKER_MIGRATION),
    // Meeting mode: named speakers per meeting (segments point at one), and
    // the matched calendar event with its attendees.
    M::up(crate::managers::meeting::speakers::MEETING_SPEAKERS_MIGRATION),
    // Meeting mode: voices told apart on calls, and voices the user named
    // (remembered on this device only).
    M::up(crate::managers::meeting::voices::MEETING_VOICES_MIGRATION),
];

/// Per-dictation statistics (counts only, never text), keyed by the history
/// row they came from. Retention deletes transcripts and audio but leaves
/// these rows, so Insights covers every dictation ever made. Existing history
/// is seeded here; word counts need Rust tokenization, so seeded rows are
/// marked `pending` and completed by [`HistoryManager::complete_pending_stats`]
/// at startup, before retention can run.
const DICTATION_STATS_MIGRATION: &str = "CREATE TABLE IF NOT EXISTS dictation_stats (
        history_id INTEGER PRIMARY KEY,
        timestamp INTEGER NOT NULL,
        raw_words INTEGER NOT NULL DEFAULT 0,
        final_words INTEGER NOT NULL DEFAULT 0,
        cleaned_words INTEGER NOT NULL DEFAULT 0,
        duration_ms INTEGER,
        app_name TEXT,
        correction_hits INTEGER NOT NULL DEFAULT 0,
        pending BOOLEAN NOT NULL DEFAULT 0
    );
    INSERT OR IGNORE INTO dictation_stats (history_id, timestamp, duration_ms, app_name, pending)
        SELECT id, timestamp, duration_ms, app_name, 1 FROM transcription_history;";

/// How often the background worker re-applies retention.
const RETENTION_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60 * 60);
/// Unreferenced recordings younger than this are left alone: the WAV is
/// written before its history row, so a brand-new file may simply be mid-save.
const ORPHAN_GRACE_SECS: i64 = 30 * 60;

/// File deletion, injectable so tests can simulate locked/undeletable files.
pub trait FileRemover: Send + Sync {
    fn remove(&self, path: &Path) -> std::io::Result<()>;
}

pub struct FsRemover;

impl FileRemover for FsRemover {
    fn remove(&self, path: &Path) -> std::io::Result<()> {
        fs::remove_file(path)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RetentionReport {
    pub entries_removed: usize,
    pub files_deleted: usize,
    pub deletions_pending: usize,
    pub orphans_deleted: usize,
}

/// Cut-off timestamp for time-based retention, or `None` for other modes.
fn retention_cutoff(period: RecordingRetentionPeriod, now: i64) -> Option<i64> {
    const DAY: i64 = 24 * 60 * 60;
    match period {
        RecordingRetentionPeriod::Days3 => Some(now - 3 * DAY),
        RecordingRetentionPeriod::Weeks2 => Some(now - 14 * DAY),
        RecordingRetentionPeriod::Months3 => Some(now - 90 * DAY),
        RecordingRetentionPeriod::Never | RecordingRetentionPeriod::PreserveLimit => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct PaginatedHistory {
    pub entries: Vec<HistoryEntry>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(tag = "action")]
pub enum HistoryUpdatePayload {
    #[serde(rename = "added")]
    Added { entry: HistoryEntry },
    #[serde(rename = "updated")]
    Updated { entry: HistoryEntry },
    #[serde(rename = "deleted")]
    Deleted { id: i64 },
    #[serde(rename = "toggled")]
    Toggled { id: i64 },
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct HistoryEntry {
    pub id: i64,
    pub file_name: String,
    pub timestamp: i64,
    pub saved: bool,
    pub title: String,
    pub transcription_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    pub post_process_requested: bool,
    /// Length of the recording in milliseconds, if known.
    pub duration_ms: Option<i64>,
    /// Frontmost application when the dictation finished, if known.
    pub app_name: Option<String>,
}

/// Optional facts about a dictation captured alongside its text.
#[derive(Clone, Debug, Default)]
pub struct EntryMetadata {
    pub duration_ms: Option<i64>,
    pub app_name: Option<String>,
    /// User-taught phrase corrections applied to the transcription.
    pub correction_hits: u32,
}

pub struct HistoryManager {
    app_handle: AppHandle,
    recordings_dir: PathBuf,
    db_path: PathBuf,
}

impl HistoryManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        // Create recordings directory in app data dir
        let app_data_dir = crate::portable::app_data_dir(app_handle)?;
        let recordings_dir = app_data_dir.join("recordings");
        let db_path = app_data_dir.join("history.db");

        // Ensure recordings directory exists
        if !recordings_dir.exists() {
            fs::create_dir_all(&recordings_dir)?;
            debug!("Created recordings directory: {:?}", recordings_dir);
        }

        let manager = Self {
            app_handle: app_handle.clone(),
            recordings_dir,
            db_path,
        };

        // Initialize database and run migrations synchronously
        manager.init_database()?;
        if let Err(e) = manager.complete_pending_stats() {
            warn!("Could not complete dictation statistics: {}", e);
        }

        Ok(manager)
    }

    fn init_database(&self) -> Result<()> {
        info!("Initializing database at {:?}", self.db_path);

        let mut conn = Connection::open(&self.db_path)?;

        // Handle migration from tauri-plugin-sql to rusqlite_migration
        // tauri-plugin-sql used _sqlx_migrations table, rusqlite_migration uses user_version pragma
        self.migrate_from_tauri_plugin_sql(&conn)?;

        // Create migrations object and run to latest version
        let migrations = Migrations::new(MIGRATIONS.to_vec());

        // Validate migrations in debug builds
        #[cfg(debug_assertions)]
        migrations.validate().expect("Invalid migrations");

        // Get current version before migration
        let version_before: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        debug!("Database version before migration: {}", version_before);

        // Apply any pending migrations
        migrations.to_latest(&mut conn)?;

        // Get version after migration
        let version_after: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version_after > version_before {
            info!(
                "Database migrated from version {} to {}",
                version_before, version_after
            );
        } else {
            debug!("Database already at latest version {}", version_after);
        }

        Ok(())
    }

    /// Migrate from tauri-plugin-sql's migration tracking to rusqlite_migration's.
    /// tauri-plugin-sql used a _sqlx_migrations table, while rusqlite_migration uses
    /// SQLite's user_version pragma. This function checks if the old system was in use
    /// and sets the user_version accordingly so migrations don't re-run.
    fn migrate_from_tauri_plugin_sql(&self, conn: &Connection) -> Result<()> {
        // Check if the old _sqlx_migrations table exists
        let has_sqlx_migrations: bool = conn
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false);

        if !has_sqlx_migrations {
            return Ok(());
        }

        // Check current user_version
        let current_version: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if current_version > 0 {
            // Already migrated to rusqlite_migration system
            return Ok(());
        }

        // Get the highest version from the old migrations table
        let old_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if old_version > 0 {
            info!(
                "Migrating from tauri-plugin-sql (version {}) to rusqlite_migration",
                old_version
            );

            // Set user_version to match the old migration state
            conn.pragma_update(None, "user_version", old_version)?;

            // Optionally drop the old migrations table (keeping it doesn't hurt)
            // conn.execute("DROP TABLE IF EXISTS _sqlx_migrations", [])?;

            info!(
                "Migration tracking converted: user_version set to {}",
                old_version
            );
        }

        Ok(())
    }

    fn get_connection(&self) -> Result<Connection> {
        Ok(Connection::open(&self.db_path)?)
    }

    /// A connection to the history database, for other stores that keep
    /// their tables here (meeting mode).
    pub(crate) fn open_connection(&self) -> Result<Connection> {
        self.get_connection()
    }

    fn map_history_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
        Ok(HistoryEntry {
            id: row.get("id")?,
            file_name: row.get("file_name")?,
            timestamp: row.get("timestamp")?,
            saved: row.get("saved")?,
            title: row.get("title")?,
            transcription_text: row.get("transcription_text")?,
            post_processed_text: row.get("post_processed_text")?,
            post_process_prompt: row.get("post_process_prompt")?,
            post_process_requested: row.get("post_process_requested")?,
            duration_ms: row.get("duration_ms")?,
            app_name: row.get("app_name")?,
        })
    }

    pub fn recordings_dir(&self) -> &std::path::Path {
        &self.recordings_dir
    }

    /// Save a new history entry to the database.
    /// The WAV file should already have been written to the recordings directory.
    #[allow(dead_code)]
    pub fn save_entry(
        &self,
        file_name: String,
        transcription_text: String,
        post_process_requested: bool,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
    ) -> Result<HistoryEntry> {
        self.save_entry_with_metadata(
            file_name,
            transcription_text,
            post_process_requested,
            post_processed_text,
            post_process_prompt,
            EntryMetadata::default(),
        )
    }

    /// [`Self::save_entry`] plus the recording length and frontmost app.
    pub fn save_entry_with_metadata(
        &self,
        file_name: String,
        transcription_text: String,
        post_process_requested: bool,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        metadata: EntryMetadata,
    ) -> Result<HistoryEntry> {
        let timestamp = Utc::now().timestamp();
        let title = self.format_timestamp_title(timestamp);

        let mut conn = self.get_connection()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                duration_ms,
                app_name
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &file_name,
                timestamp,
                false,
                &title,
                &transcription_text,
                &post_processed_text,
                &post_process_prompt,
                post_process_requested,
                metadata.duration_ms,
                &metadata.app_name,
            ],
        )?;

        let id = tx.last_insert_rowid();
        let text = TextStats::from_texts(&transcription_text, post_processed_text.as_deref());
        Self::record_stats(&tx, id, timestamp, text, &metadata)?;
        tx.commit()?;

        let entry = HistoryEntry {
            id,
            file_name,
            timestamp,
            saved: false,
            title,
            transcription_text,
            post_processed_text,
            post_process_prompt,
            post_process_requested,
            duration_ms: metadata.duration_ms,
            app_name: metadata.app_name,
        };

        debug!("Saved history entry with id {}", entry.id);

        self.cleanup_old_entries()?;

        // Emit typed event for real-time frontend updates
        if let Err(e) = (HistoryUpdatePayload::Added {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(entry)
    }

    /// Update an existing history entry with new transcription results (used by retry).
    #[allow(dead_code)]
    pub fn update_transcription(
        &self,
        id: i64,
        transcription_text: String,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
    ) -> Result<HistoryEntry> {
        self.update_transcription_with_stats(
            id,
            transcription_text,
            post_processed_text,
            post_process_prompt,
            None,
        )
    }

    /// [`Self::update_transcription`], also refreshing the dictation's
    /// statistics. `correction_hits` of `None` keeps the stored count.
    pub fn update_transcription_with_stats(
        &self,
        id: i64,
        transcription_text: String,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        correction_hits: Option<u32>,
    ) -> Result<HistoryEntry> {
        let text = TextStats::from_texts(&transcription_text, post_processed_text.as_deref());
        let mut conn = self.get_connection()?;
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE transcription_history
             SET transcription_text = ?1,
                 post_processed_text = ?2,
                 post_process_prompt = ?3
             WHERE id = ?4",
            params![
                transcription_text,
                post_processed_text,
                post_process_prompt,
                id
            ],
        )?;

        if updated == 0 {
            return Err(anyhow!("History entry {} not found", id));
        }
        Self::update_stats(&tx, id, text, correction_hits)?;
        tx.commit()?;

        let entry = conn
            .query_row(
                "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
                 FROM transcription_history WHERE id = ?1",
                params![id],
                Self::map_history_entry,
            )?;

        debug!("Updated transcription for history entry {}", id);

        if let Err(e) = (HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(entry)
    }

    /// Apply the retention policy in force (user settings, capped by managed
    /// policy), retry pending deletions and reconcile orphaned recordings.
    pub fn cleanup_old_entries(&self) -> Result<()> {
        let (period, limit) = crate::settings::get_effective_retention(&self.app_handle);
        // An administrator's MaxHistoryEntries caps every retention mode, not
        // only "keep the most recent N".
        let cap = crate::security::managed_policy::current()
            .max_history_entries
            .map(|m| m as usize);
        let report =
            self.apply_retention(period, limit, cap, Utc::now().timestamp(), &FsRemover)?;
        if report != RetentionReport::default() {
            info!(
                "Retention: {} entries removed, {} files deleted, {} orphans deleted, {} deletions pending",
                report.entries_removed,
                report.files_deleted,
                report.orphans_deleted,
                report.deletions_pending
            );
        }
        Ok(())
    }

    /// Run retention now and then every [`RETENTION_INTERVAL`] for the life of
    /// the app, so expiry does not depend on the user recording or opening
    /// settings.
    pub fn start_retention_worker(self: &std::sync::Arc<Self>) {
        let manager = std::sync::Arc::clone(self);
        std::thread::Builder::new()
            .name("history-retention".into())
            .spawn(move || loop {
                if let Err(e) = manager.cleanup_old_entries() {
                    error!("Retention run failed: {}", e);
                }
                std::thread::sleep(RETENTION_INTERVAL);
            })
            .map(|_| ())
            .unwrap_or_else(|e| error!("Failed to start retention worker: {}", e));
    }

    pub(crate) fn apply_retention(
        &self,
        period: RecordingRetentionPeriod,
        limit: usize,
        cap: Option<usize>,
        now: i64,
        remover: &dyn FileRemover,
    ) -> Result<RetentionReport> {
        let mut conn = self.get_connection()?;
        Self::apply_retention_with(
            &mut conn,
            &self.recordings_dir,
            period,
            limit,
            cap,
            now,
            remover,
        )
    }

    pub(crate) fn apply_retention_with(
        conn: &mut Connection,
        recordings_dir: &Path,
        period: RecordingRetentionPeriod,
        limit: usize,
        cap: Option<usize>,
        now: i64,
        remover: &dyn FileRemover,
    ) -> Result<RetentionReport> {
        let mut report = RetentionReport::default();

        let mut expired = Self::select_expired(conn, period, limit, now)?;
        if let Some(cap) = cap {
            for row in
                Self::select_expired(conn, RecordingRetentionPeriod::PreserveLimit, cap, now)?
            {
                if !expired.iter().any(|(id, _)| *id == row.0) {
                    expired.push(row);
                }
            }
        }
        report.entries_removed = Self::remove_rows_and_queue_files(conn, &expired, true)?;

        let (deleted, pending) =
            Self::process_pending_deletions(conn, recordings_dir, now, remover)?;
        report.files_deleted = deleted;
        report.deletions_pending = pending;

        // With "keep forever" nothing is ever expired, so an unreferenced file
        // can only come from a crash or a lost database; keep it in that case.
        if period != RecordingRetentionPeriod::Never {
            report.orphans_deleted = Self::reconcile_orphans(conn, recordings_dir, now, remover)?;
        }
        Ok(report)
    }

    fn select_expired(
        conn: &Connection,
        period: RecordingRetentionPeriod,
        limit: usize,
        now: i64,
    ) -> Result<Vec<(i64, String)>> {
        let collect = |mut stmt: rusqlite::Statement<'_>,
                       p: &[&dyn rusqlite::ToSql]|
         -> Result<Vec<(i64, String)>> {
            let rows = stmt.query_map(p, |row| {
                Ok((row.get::<_, i64>("id")?, row.get::<_, String>("file_name")?))
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        };
        match period {
            RecordingRetentionPeriod::Never => Ok(Vec::new()),
            RecordingRetentionPeriod::PreserveLimit => {
                let stmt = conn.prepare(
                    "SELECT id, file_name FROM transcription_history WHERE saved = 0
                     ORDER BY timestamp DESC, id DESC LIMIT -1 OFFSET ?1",
                )?;
                collect(stmt, &[&(limit as i64)])
            }
            _ => {
                let cutoff = retention_cutoff(period, now).unwrap_or(i64::MIN);
                let stmt = conn.prepare(
                    "SELECT id, file_name FROM transcription_history WHERE saved = 0 AND timestamp < ?1",
                )?;
                collect(stmt, &[&cutoff])
            }
        }
    }

    /// Delete history rows and queue their audio files for deletion in one
    /// transaction, so a file is never forgotten even if deleting it fails.
    /// With `only_unsaved`, a row the user starred after it was selected is
    /// kept (retention races with the UI). Returns the rows actually deleted.
    fn remove_rows_and_queue_files(
        conn: &mut Connection,
        entries: &[(i64, String)],
        only_unsaved: bool,
    ) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }
        let tx = conn.transaction()?;
        let mut removed = 0;
        for (id, file_name) in entries {
            let deleted = if only_unsaved {
                tx.execute(
                    "DELETE FROM transcription_history WHERE id = ?1 AND saved = 0",
                    params![id],
                )?
            } else {
                tx.execute(
                    "DELETE FROM transcription_history WHERE id = ?1",
                    params![id],
                )?
            };
            if deleted > 0 {
                removed += 1;
                tx.execute(
                    "INSERT OR IGNORE INTO pending_file_deletions (file_name) VALUES (?1)",
                    params![file_name],
                )?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Try every queued deletion. Returns (deleted, still pending).
    fn process_pending_deletions(
        conn: &Connection,
        recordings_dir: &Path,
        now: i64,
        remover: &dyn FileRemover,
    ) -> Result<(usize, usize)> {
        let names: Vec<String> = {
            let mut stmt = conn.prepare("SELECT file_name FROM pending_file_deletions")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let (mut deleted, mut pending) = (0, 0);
        for name in names {
            // A file still referenced by a history row (e.g. re-imported) is
            // not deleted; just drop the queue entry.
            let referenced: bool = conn.query_row(
                "SELECT COUNT(*) > 0 FROM transcription_history WHERE file_name = ?1",
                params![name],
                |row| row.get(0),
            )?;
            let done = if referenced {
                true
            } else {
                match recording_path(recordings_dir, &name) {
                    // Never touch a path outside the recordings directory.
                    None => {
                        warn!("Dropping queued deletion with an invalid file name");
                        true
                    }
                    Some(path) => match remover.remove(&path) {
                        Ok(()) => {
                            deleted += 1;
                            true
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                        Err(e) => {
                            warn!(
                                "Could not delete a recording yet ({}); will retry",
                                e.kind()
                            );
                            false
                        }
                    },
                }
            };
            if done {
                conn.execute(
                    "DELETE FROM pending_file_deletions WHERE file_name = ?1",
                    params![name],
                )?;
            } else {
                pending += 1;
                conn.execute(
                    "UPDATE pending_file_deletions SET attempts = attempts + 1, last_attempt = ?2 WHERE file_name = ?1",
                    params![name, now],
                )?;
            }
        }
        Ok((deleted, pending))
    }

    /// Delete app-generated recordings that no history row references.
    /// Only direct, regular (non-symlink) children of the recordings
    /// directory whose names match the app's own pattern are considered.
    fn reconcile_orphans(
        conn: &Connection,
        recordings_dir: &Path,
        now: i64,
        remover: &dyn FileRemover,
    ) -> Result<usize> {
        let read_dir = match fs::read_dir(recordings_dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let mut deleted = 0;
        for item in read_dir.flatten() {
            let name = match item.file_name().into_string() {
                Ok(n) => n,
                Err(_) => continue,
            };
            if !is_app_generated_recording_name(&name) {
                continue;
            }
            let meta = match fs::symlink_metadata(item.path()) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(now);
            if now - modified < ORPHAN_GRACE_SECS {
                continue;
            }
            let referenced: bool = conn.query_row(
                "SELECT COUNT(*) > 0 FROM transcription_history WHERE file_name = ?1",
                params![name],
                |row| row.get(0),
            )?;
            if referenced {
                continue;
            }
            let Some(path) = recording_path(recordings_dir, &name) else {
                continue;
            };
            match remover.remove(&path) {
                Ok(()) => deleted += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    conn.execute(
                        "INSERT OR IGNORE INTO pending_file_deletions (file_name) VALUES (?1)",
                        params![name],
                    )?;
                }
            }
        }
        Ok(deleted)
    }

    pub async fn get_history_entries(
        &self,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        let conn = self.get_connection()?;
        let limit = limit.map(|l| l.min(100));

        let mut entries: Vec<HistoryEntry> = match (cursor, limit) {
            (Some(cursor_id), Some(lim)) => {
                let fetch_count = (lim + 1) as i64;
                let mut stmt = conn.prepare(
                    "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
                     FROM transcription_history
                     WHERE id < ?1
                     ORDER BY id DESC
                     LIMIT ?2",
                )?;
                let result = stmt
                    .query_map(params![cursor_id, fetch_count], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
            (None, Some(lim)) => {
                let fetch_count = (lim + 1) as i64;
                let mut stmt = conn.prepare(
                    "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
                     FROM transcription_history
                     ORDER BY id DESC
                     LIMIT ?1",
                )?;
                let result = stmt
                    .query_map(params![fetch_count], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
            (_, None) => {
                let mut stmt = conn.prepare(
                    "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
                     FROM transcription_history
                     ORDER BY id DESC",
                )?;
                let result = stmt
                    .query_map([], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
        };

        let has_more = limit.is_some_and(|lim| entries.len() > lim);
        if has_more {
            entries.pop();
        }

        Ok(PaginatedHistory { entries, has_more })
    }

    /// Entries whose raw or cleaned text (or app name) contains `query`,
    /// newest first, paginated like [`Self::get_history_entries`]. An empty
    /// query returns the unfiltered history.
    pub async fn search_history_entries(
        &self,
        query: &str,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        let query = query.trim();
        if query.is_empty() {
            return self.get_history_entries(cursor, limit).await;
        }
        let conn = self.get_connection()?;
        Self::search_history_entries_with_conn(&conn, query, cursor, limit)
    }

    fn search_history_entries_with_conn(
        conn: &Connection,
        query: &str,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        let limit = limit.unwrap_or(50).clamp(1, 100);
        let needle = query.to_lowercase();
        // Matching happens in Rust so case folding works beyond ASCII. History
        // is bounded by retention, and the scan stops once a page is full.
        let mut stmt = conn.prepare(
            "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
             FROM transcription_history
             WHERE (?1 IS NULL OR id < ?1)
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![cursor], Self::map_history_entry)?;
        let mut entries = Vec::new();
        for row in rows {
            let entry = row?;
            if entry_matches(&entry, &needle) {
                entries.push(entry);
                if entries.len() > limit {
                    break;
                }
            }
        }
        let has_more = entries.len() > limit;
        if has_more {
            entries.pop();
        }
        Ok(PaginatedHistory { entries, has_more })
    }

    /// Insert the statistics row for a newly saved dictation.
    fn record_stats(
        conn: &Connection,
        history_id: i64,
        timestamp: i64,
        text: TextStats,
        metadata: &EntryMetadata,
    ) -> Result<()> {
        conn.execute(
            "INSERT OR REPLACE INTO dictation_stats (
                history_id,
                timestamp,
                raw_words,
                final_words,
                cleaned_words,
                duration_ms,
                app_name,
                correction_hits,
                pending
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
            params![
                history_id,
                timestamp,
                text.raw_words as i64,
                text.final_words as i64,
                text.cleaned_words as i64,
                metadata.duration_ms,
                &metadata.app_name,
                i64::from(metadata.correction_hits),
            ],
        )?;
        Ok(())
    }

    /// Refresh a dictation's word counts after it was re-transcribed,
    /// creating its statistics row from the history row if it is missing.
    fn update_stats(
        conn: &Connection,
        history_id: i64,
        text: TextStats,
        correction_hits: Option<u32>,
    ) -> Result<()> {
        conn.execute(
            "INSERT INTO dictation_stats (
                history_id,
                timestamp,
                raw_words,
                final_words,
                cleaned_words,
                duration_ms,
                app_name,
                correction_hits,
                pending
            )
            SELECT id, timestamp, ?2, ?3, ?4, duration_ms, app_name, COALESCE(?5, 0), 0
            FROM transcription_history WHERE id = ?1
            ON CONFLICT(history_id) DO UPDATE SET
                raw_words = excluded.raw_words,
                final_words = excluded.final_words,
                cleaned_words = excluded.cleaned_words,
                correction_hits = COALESCE(?5, dictation_stats.correction_hits),
                pending = 0",
            params![
                history_id,
                text.raw_words as i64,
                text.final_words as i64,
                text.cleaned_words as i64,
                correction_hits.map(i64::from),
            ],
        )?;
        Ok(())
    }

    /// Fill in word counts (and recording length) for statistics rows seeded
    /// from history by the migration.
    pub fn complete_pending_stats(&self) -> Result<usize> {
        let conn = self.get_connection()?;
        Self::complete_pending_stats_with(&conn, &self.recordings_dir)
    }

    fn complete_pending_stats_with(conn: &Connection, recordings_dir: &Path) -> Result<usize> {
        let pending: Vec<PendingStatsRow> = {
            let mut stmt = conn.prepare(
                "SELECT s.history_id, h.transcription_text, h.post_processed_text, h.file_name, s.duration_ms
                 FROM dictation_stats s
                 LEFT JOIN transcription_history h ON h.id = s.history_id
                 WHERE s.pending = 1",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PendingStatsRow {
                    history_id: row.get(0)?,
                    raw: row.get(1)?,
                    processed: row.get(2)?,
                    file_name: row.get(3)?,
                    duration_ms: row.get(4)?,
                })
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };

        for row in &pending {
            let raw = row.raw.as_deref().unwrap_or("");
            let text = TextStats::from_texts(raw, row.processed.as_deref());
            let duration_ms = row.duration_ms.or_else(|| {
                let name = row.file_name.as_deref()?;
                wav_duration_ms(recordings_dir, name)
            });
            conn.execute(
                "UPDATE dictation_stats
                 SET raw_words = ?2, final_words = ?3, cleaned_words = ?4, duration_ms = ?5,
                     pending = 0
                 WHERE history_id = ?1",
                params![
                    row.history_id,
                    text.raw_words as i64,
                    text.final_words as i64,
                    text.cleaned_words as i64,
                    duration_ms,
                ],
            )?;
        }
        if !pending.is_empty() {
            info!("Computed statistics for {} past dictations", pending.len());
        }
        Ok(pending.len())
    }

    /// Statistics for every dictation ever recorded, oldest first, including
    /// those whose transcript has since been removed by retention.
    pub fn stats_entries(&self) -> Result<Vec<StatsEntry>> {
        let conn = self.get_connection()?;
        Self::stats_entries_with_conn(&conn)
    }

    fn stats_entries_with_conn(conn: &Connection) -> Result<Vec<StatsEntry>> {
        let mut stmt = conn.prepare(
            "SELECT timestamp, raw_words, final_words, cleaned_words, duration_ms, app_name, correction_hits
             FROM dictation_stats
             ORDER BY timestamp ASC, history_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(StatsEntry {
                timestamp: row.get(0)?,
                raw_words: count_from_sql(row.get(1)?),
                final_words: count_from_sql(row.get(2)?),
                cleaned_words: count_from_sql(row.get(3)?),
                duration_ms: row.get(4)?,
                app_name: row.get(5)?,
                correction_hits: count_from_sql(row.get(6)?),
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    #[cfg(test)]
    fn get_latest_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        let mut stmt = conn.prepare(
            "SELECT
                id,
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                duration_ms,
                app_name
             FROM transcription_history
             ORDER BY timestamp DESC
             LIMIT 1",
        )?;

        let entry = stmt.query_row([], Self::map_history_entry).optional()?;
        Ok(entry)
    }

    /// Get the latest entry with non-empty transcription text.
    pub fn get_latest_completed_entry(&self) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        Self::get_latest_completed_entry_with_conn(&conn)
    }

    fn get_latest_completed_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        let mut stmt = conn.prepare(
            "SELECT
                id,
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                duration_ms,
                app_name
             FROM transcription_history
             WHERE transcription_text != ''
             ORDER BY timestamp DESC
             LIMIT 1",
        )?;

        let entry = stmt.query_row([], Self::map_history_entry).optional()?;
        Ok(entry)
    }

    pub async fn toggle_saved_status(&self, id: i64) -> Result<()> {
        let conn = self.get_connection()?;

        // Get current saved status
        let current_saved: bool = conn.query_row(
            "SELECT saved FROM transcription_history WHERE id = ?1",
            params![id],
            |row| row.get("saved"),
        )?;

        let new_saved = !current_saved;

        conn.execute(
            "UPDATE transcription_history SET saved = ?1 WHERE id = ?2",
            params![new_saved, id],
        )?;

        debug!("Toggled saved status for entry {}: {}", id, new_saved);

        // Emit history updated event
        if let Err(e) = (HistoryUpdatePayload::Toggled { id }).emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(())
    }

    /// Path of a recording, or an error if the name is not a plain file name
    /// inside the recordings directory (prevents path traversal from a
    /// tampered database row or IPC argument).
    pub fn get_audio_file_path(&self, file_name: &str) -> Result<PathBuf> {
        recording_path(&self.recordings_dir, file_name)
            .ok_or_else(|| anyhow!("Invalid recording file name"))
    }

    pub async fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        let mut stmt = conn.prepare(
            "SELECT
                id,
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                duration_ms,
                app_name
             FROM transcription_history
             WHERE id = ?1",
        )?;

        let entry = stmt.query_row([id], Self::map_history_entry).optional()?;

        Ok(entry)
    }

    pub async fn delete_entry(&self, id: i64) -> Result<()> {
        let mut conn = self.get_connection()?;

        if let Some(entry) = self.get_entry_by_id(id).await? {
            // Row removal and file queueing are atomic; the file is then
            // deleted (or retried later by the retention worker).
            Self::remove_rows_and_queue_files(&mut conn, &[(id, entry.file_name)], false)?;
            Self::process_pending_deletions(
                &conn,
                &self.recordings_dir,
                Utc::now().timestamp(),
                &FsRemover,
            )?;
        }

        debug!("Deleted history entry with id: {}", id);

        // Emit history updated event
        if let Err(e) = (HistoryUpdatePayload::Deleted { id }).emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(())
    }

    fn format_timestamp_title(&self, timestamp: i64) -> String {
        if let Some(utc_datetime) = DateTime::from_timestamp(timestamp, 0) {
            // Convert UTC to local timezone
            let local_datetime = utc_datetime.with_timezone(&Local);
            local_datetime.format("%B %e, %Y - %l:%M%p").to_string()
        } else {
            format!("Recording {}", timestamp)
        }
    }
}

// Editing a transcript from history (dictionary auto-learn).
impl HistoryManager {
    /// Replace the text a history entry shows (its edited/cleaned text) with
    /// the user's correction. The original transcription is kept as heard.
    pub fn update_edited_text(&self, id: i64, text: String) -> Result<HistoryEntry> {
        let mut conn = self.get_connection()?;
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE transcription_history SET post_processed_text = ?1 WHERE id = ?2",
            params![text, id],
        )?;
        if updated == 0 {
            return Err(anyhow!("History entry {} not found", id));
        }

        let entry = tx.query_row(
            "SELECT id, file_name, timestamp, saved, title, transcription_text, post_processed_text, post_process_prompt, post_process_requested, duration_ms, app_name
             FROM transcription_history WHERE id = ?1",
            params![id],
            Self::map_history_entry,
        )?;
        // Keep Insights word counts in step with the corrected text.
        let stats = TextStats::from_texts(
            &entry.transcription_text,
            entry.post_processed_text.as_deref(),
        );
        Self::update_stats(&tx, id, stats, None)?;
        tx.commit()?;

        debug!("Updated edited text for history entry {}", id);

        if let Err(e) = (HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(entry)
    }

    /// Remember the app category a dictation was made in (for retries).
    pub fn set_app_category(&self, id: i64, category: AppCategory) -> Result<()> {
        let conn = self.get_connection()?;
        conn.execute(
            "INSERT OR REPLACE INTO dictation_app_context (history_id, app_category)
             VALUES (?1, ?2)",
            params![id, category.as_str()],
        )?;
        Ok(())
    }

    /// The app category recorded for a dictation, if any.
    pub fn get_app_category(&self, id: i64) -> Result<Option<AppCategory>> {
        let conn = self.get_connection()?;
        let value: Option<String> = conn
            .query_row(
                "SELECT app_category FROM dictation_app_context WHERE history_id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.as_deref().and_then(AppCategory::from_name))
    }
}

/// Length in milliseconds of `sample_count` samples of 16 kHz recorder audio.
pub fn samples_to_duration_ms(sample_count: usize) -> i64 {
    let rate = i64::from(crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE);
    (sample_count as i64).saturating_mul(1000) / rate
}

/// A `dictation_stats` row seeded by the migration, with its history text.
struct PendingStatsRow {
    history_id: i64,
    raw: Option<String>,
    processed: Option<String>,
    file_name: Option<String>,
    duration_ms: Option<i64>,
}

/// A non-negative count stored as an SQLite integer.
fn count_from_sql(value: i64) -> u64 {
    value.max(0) as u64
}

/// Length of a saved recording, read from its WAV header.
fn wav_duration_ms(recordings_dir: &Path, file_name: &str) -> Option<i64> {
    let path = recording_path(recordings_dir, file_name)?;
    let reader = hound::WavReader::open(path).ok()?;
    let rate = reader.spec().sample_rate;
    if rate == 0 {
        return None;
    }
    Some(i64::from(reader.duration()) * 1000 / i64::from(rate))
}

/// Whether an entry's raw or cleaned text, or app name, contains `needle`
/// (already lowercased). Unicode-aware, unlike SQLite's ASCII-only `LIKE`.
fn entry_matches(entry: &HistoryEntry, needle: &str) -> bool {
    let hit = |text: &str| text.to_lowercase().contains(needle);
    hit(&entry.transcription_text)
        || entry.post_processed_text.as_deref().is_some_and(hit)
        || entry.app_name.as_deref().is_some_and(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE transcription_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_name TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                saved BOOLEAN NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                transcription_text TEXT NOT NULL,
                post_processed_text TEXT,
                post_process_prompt TEXT,
                post_process_requested BOOLEAN NOT NULL DEFAULT 0,
                duration_ms INTEGER,
                app_name TEXT
            );",
        )
        .expect("create transcription_history table");
        conn
    }

    fn insert_entry(conn: &Connection, timestamp: i64, text: &str, post_processed: Option<&str>) {
        conn.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                format!("typist-{}.wav", timestamp),
                timestamp,
                false,
                format!("Recording {}", timestamp),
                text,
                post_processed,
                Option::<String>::None,
                false,
            ],
        )
        .expect("insert history entry");
    }

    #[test]
    fn get_latest_entry_returns_none_when_empty() {
        let conn = setup_conn();
        let entry = HistoryManager::get_latest_entry_with_conn(&conn).expect("fetch latest entry");
        assert!(entry.is_none());
    }

    #[test]
    fn get_latest_entry_returns_newest_entry() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "first", None);
        insert_entry(&conn, 200, "second", Some("processed"));

        let entry = HistoryManager::get_latest_entry_with_conn(&conn)
            .expect("fetch latest entry")
            .expect("entry exists");

        assert_eq!(entry.timestamp, 200);
        assert_eq!(entry.transcription_text, "second");
        assert_eq!(entry.post_processed_text.as_deref(), Some("processed"));
    }

    #[test]
    fn search_is_case_insensitive_beyond_ascii() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "Über die Straße", None);
        insert_entry(&conn, 200, "ПРИВЕТ world", None);
        assert_eq!(search(&conn, "über", None, None).entries.len(), 1);
        assert_eq!(search(&conn, "STRAßE", None, None).entries.len(), 1);
        assert_eq!(search(&conn, "привет", None, None).entries.len(), 1);
        assert!(search(&conn, "nowhere", None, None).entries.is_empty());
    }

    #[test]
    fn samples_convert_to_milliseconds() {
        assert_eq!(samples_to_duration_ms(16_000), 1_000);
        assert_eq!(samples_to_duration_ms(8_000), 500);
        assert_eq!(samples_to_duration_ms(0), 0);
    }

    fn search(
        conn: &Connection,
        q: &str,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> PaginatedHistory {
        HistoryManager::search_history_entries_with_conn(conn, q, cursor, limit).expect("search")
    }

    #[test]
    fn search_matches_raw_and_cleaned_text_and_paginates() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "buy milk", None);
        insert_entry(&conn, 200, "um the report", Some("The quarterly report."));
        insert_entry(&conn, 300, "report the bug", None);
        insert_entry(&conn, 400, "unrelated", None);
        insert_entry(&conn, 500, "100% done", None);

        let page = search(&conn, "REPORT", None, Some(1));
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].timestamp, 300);
        assert!(page.has_more);

        let next = search(&conn, "report", Some(page.entries[0].id), Some(10));
        assert_eq!(next.entries.len(), 1);
        assert_eq!(next.entries[0].timestamp, 200);
        assert!(!next.has_more);

        assert_eq!(search(&conn, "quarterly", None, None).entries.len(), 1);

        // Wildcards are literal: "0%" only matches the entry containing it.
        let literal = search(&conn, "0%", None, None);
        assert_eq!(literal.entries.len(), 1);
        assert_eq!(literal.entries[0].timestamp, 500);
        assert!(search(&conn, "_", None, None).entries.is_empty());
    }

    #[test]
    fn get_latest_completed_entry_skips_empty_entries() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "completed", None);
        insert_entry(&conn, 200, "", None);

        let entry = HistoryManager::get_latest_completed_entry_with_conn(&conn)
            .expect("fetch latest completed entry")
            .expect("completed entry exists");

        assert_eq!(entry.timestamp, 100);
        assert_eq!(entry.transcription_text, "completed");
    }

    // ---- Retention (temp directories only; never touches real user data) ----

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        recordings: PathBuf,
        conn: Connection,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        let recordings = root.join("recordings");
        fs::create_dir_all(&recordings).unwrap();
        let mut conn = Connection::open(root.join("history.db")).unwrap();
        Migrations::new(MIGRATIONS.to_vec())
            .to_latest(&mut conn)
            .unwrap();
        Fixture {
            _dir: dir,
            root,
            recordings,
            conn,
        }
    }

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn add(f: &Fixture, name: &str, ts: i64, saved: bool, with_file: bool) {
        f.conn
            .execute(
                "INSERT INTO transcription_history (file_name, timestamp, saved, title, transcription_text)
                 VALUES (?1, ?2, ?3, 't', 'x')",
                params![name, ts, saved],
            )
            .unwrap();
        if with_file {
            fs::write(f.recordings.join(name), b"RIFF").unwrap();
        }
    }

    fn set_mtime(path: &Path, ts: i64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(ts as u64))
            .unwrap();
    }

    fn make_old(path: &Path) {
        set_mtime(path, NOW - DAY);
    }

    fn rows(f: &Fixture) -> Vec<String> {
        let mut stmt = f
            .conn
            .prepare("SELECT file_name FROM transcription_history ORDER BY file_name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<Vec<String>, _>>()
            .unwrap()
    }

    fn pending(f: &Fixture) -> i64 {
        f.conn
            .query_row("SELECT COUNT(*) FROM pending_file_deletions", [], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn run(
        f: &mut Fixture,
        period: RecordingRetentionPeriod,
        limit: usize,
        remover: &dyn FileRemover,
    ) -> RetentionReport {
        let recordings = f.recordings.clone();
        HistoryManager::apply_retention_with(
            &mut f.conn,
            &recordings,
            period,
            limit,
            None,
            NOW,
            remover,
        )
        .unwrap()
    }

    /// Fails with PermissionDenied for names containing `locked`.
    struct LockedRemover;
    impl FileRemover for LockedRemover {
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            if path.to_string_lossy().contains("locked") {
                Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            } else {
                fs::remove_file(path)
            }
        }
    }

    #[test]
    fn preserve_limit_keeps_newest_unsaved_and_all_saved() {
        let mut f = fixture();
        for i in 1..=5 {
            add(&f, &format!("typist-{i}.wav"), NOW - i * 10, false, true);
        }
        add(&f, "typist-99.wav", NOW - 9_999, true, true);
        let r = run(
            &mut f,
            RecordingRetentionPeriod::PreserveLimit,
            2,
            &FsRemover,
        );
        assert_eq!(r.entries_removed, 3);
        assert_eq!(r.files_deleted, 3);
        assert_eq!(
            rows(&f),
            vec!["typist-1.wav", "typist-2.wav", "typist-99.wav"]
        );
        assert!(!f.recordings.join("typist-5.wav").exists());
        assert!(f.recordings.join("typist-99.wav").exists());

        // Retention changed to a tighter limit: more is removed on the next run.
        let r = run(
            &mut f,
            RecordingRetentionPeriod::PreserveLimit,
            1,
            &FsRemover,
        );
        assert_eq!(r.entries_removed, 1);
        assert_eq!(rows(&f), vec!["typist-1.wav", "typist-99.wav"]);
    }

    #[test]
    fn time_based_retention_removes_only_expired_unsaved() {
        let mut f = fixture();
        add(&f, "typist-1.wav", NOW - 4 * DAY, false, true);
        add(&f, "typist-2.wav", NOW - DAY, false, true);
        add(&f, "typist-3.wav", NOW - 30 * DAY, true, true);
        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert_eq!(r.entries_removed, 1);
        assert_eq!(rows(&f), vec!["typist-2.wav", "typist-3.wav"]);
        assert!(!f.recordings.join("typist-1.wav").exists());
    }

    #[test]
    fn failed_deletion_is_queued_and_retried() {
        let mut f = fixture();
        add(&f, "typist-locked-1.wav", NOW - 10 * DAY, false, true);
        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &LockedRemover);
        assert_eq!(r.entries_removed, 1);
        assert_eq!(r.deletions_pending, 1);
        assert!(
            rows(&f).is_empty(),
            "row removed even though the file is locked"
        );
        assert!(f.recordings.join("typist-locked-1.wav").exists());
        assert_eq!(pending(&f), 1);
        let attempts: i64 = f
            .conn
            .query_row("SELECT attempts FROM pending_file_deletions", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(attempts, 1);

        // Still locked: stays queued.
        run(&mut f, RecordingRetentionPeriod::Days3, 0, &LockedRemover);
        assert_eq!(pending(&f), 1);

        // Lock released: the retry deletes it and clears the queue.
        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert_eq!(r.files_deleted, 1);
        assert_eq!(pending(&f), 0);
        assert!(!f.recordings.join("typist-locked-1.wav").exists());
    }

    #[test]
    fn missing_file_is_not_an_error() {
        let mut f = fixture();
        add(&f, "typist-1.wav", NOW - 10 * DAY, false, false);
        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert_eq!(r.entries_removed, 1);
        assert_eq!(r.files_deleted, 0);
        assert_eq!(pending(&f), 0);
    }

    #[test]
    fn traversal_names_never_delete_outside_recordings() {
        let mut f = fixture();
        let outside = f.root.join("outside.wav");
        fs::write(&outside, b"keep").unwrap();
        let settings = f.root.join("settings_store.json");
        fs::write(&settings, b"{}").unwrap();
        add(&f, "../outside.wav", NOW - 10 * DAY, false, false);
        add(&f, "../settings_store.json", NOW - 10 * DAY, false, false);
        add(&f, &outside.to_string_lossy(), NOW - 10 * DAY, false, false);
        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert_eq!(r.entries_removed, 3);
        assert_eq!(r.files_deleted, 0);
        assert_eq!(pending(&f), 0);
        assert!(outside.exists());
        assert!(settings.exists());
    }

    #[test]
    fn orphans_are_reconciled_conservatively() {
        let mut f = fixture();
        // Old unreferenced app recording: deleted.
        fs::write(f.recordings.join("typist-100.wav"), b"x").unwrap();
        make_old(&f.recordings.join("typist-100.wav"));
        // Fresh unreferenced recording (may be mid-save): kept.
        fs::write(f.recordings.join("typist-101.wav"), b"x").unwrap();
        set_mtime(&f.recordings.join("typist-101.wav"), NOW - 60);
        // Referenced recording: kept.
        add(&f, "typist-102.wav", NOW, false, true);
        make_old(&f.recordings.join("typist-102.wav"));
        // Not an app-generated name: kept.
        fs::write(f.recordings.join("interview.wav"), b"x").unwrap();
        make_old(&f.recordings.join("interview.wav"));

        // "Keep forever": orphans are left alone.
        let r = run(&mut f, RecordingRetentionPeriod::Never, 0, &FsRemover);
        assert_eq!(r, RetentionReport::default());
        assert!(f.recordings.join("typist-100.wav").exists());

        let r = run(
            &mut f,
            RecordingRetentionPeriod::PreserveLimit,
            10,
            &FsRemover,
        );
        assert_eq!(r.orphans_deleted, 1);
        assert!(!f.recordings.join("typist-100.wav").exists());
        assert!(f.recordings.join("typist-101.wav").exists());
        assert!(f.recordings.join("typist-102.wav").exists());
        assert!(f.recordings.join("interview.wav").exists());
    }

    #[cfg(unix)]
    #[test]
    fn orphan_symlinks_are_not_followed() {
        let mut f = fixture();
        let target = f.root.join("precious.wav");
        fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, f.recordings.join("typist-7.wav")).unwrap();
        run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert!(target.exists());
    }

    #[test]
    fn never_retention_keeps_everything() {
        let mut f = fixture();
        add(&f, "typist-1.wav", NOW - 400 * DAY, false, true);
        let r = run(&mut f, RecordingRetentionPeriod::Never, 0, &FsRemover);
        assert_eq!(r, RetentionReport::default());
        assert_eq!(rows(&f), vec!["typist-1.wav"]);
    }

    #[test]
    fn policy_cap_applies_to_time_based_retention() {
        let mut f = fixture();
        for i in 1..=4 {
            add(&f, &format!("typist-{i}.wav"), NOW - i * 10, false, true);
        }
        add(&f, "typist-9.wav", NOW - 9_000, true, true);
        let recordings = f.recordings.clone();
        let r = HistoryManager::apply_retention_with(
            &mut f.conn,
            &recordings,
            RecordingRetentionPeriod::Days3,
            0,
            Some(2),
            NOW,
            &FsRemover,
        )
        .unwrap();
        // Nothing is older than 3 days, but the cap keeps only the newest 2
        // unsaved entries; the saved one is untouched.
        assert_eq!(r.entries_removed, 2);
        assert_eq!(
            rows(&f),
            vec!["typist-1.wav", "typist-2.wav", "typist-9.wav"]
        );
    }

    #[test]
    fn entry_starred_after_selection_is_not_deleted() {
        let mut f = fixture();
        add(&f, "typist-1.wav", NOW - 10 * DAY, false, true);
        let id: i64 = f
            .conn
            .query_row("SELECT id FROM transcription_history", [], |r| r.get(0))
            .unwrap();
        let selected = vec![(id, "typist-1.wav".to_string())];
        // The user stars it between selection and deletion.
        f.conn
            .execute("UPDATE transcription_history SET saved = 1", [])
            .unwrap();
        let removed =
            HistoryManager::remove_rows_and_queue_files(&mut f.conn, &selected, true).unwrap();
        assert_eq!(removed, 0);
        assert_eq!(rows(&f), vec!["typist-1.wav"]);
        assert_eq!(pending(&f), 0, "its file must not be queued for deletion");
    }

    // ---- Dictation statistics ----

    fn history_id(conn: &Connection, timestamp: i64) -> i64 {
        conn.query_row(
            "SELECT id FROM transcription_history WHERE timestamp = ?1",
            params![timestamp],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn migration_seeds_stats_from_existing_history() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = setup_conn();
        insert_entry(&conn, 100, "um hello world", Some("Hello, world."));
        insert_entry(&conn, 200, "", None);
        conn.execute_batch(DICTATION_STATS_MIGRATION)
            .expect("stats migration");

        let completed = HistoryManager::complete_pending_stats_with(&conn, dir.path()).unwrap();
        assert_eq!(completed, 2);
        // Nothing left to complete on the next start.
        assert_eq!(
            HistoryManager::complete_pending_stats_with(&conn, dir.path()).unwrap(),
            0
        );

        let stats = HistoryManager::stats_entries_with_conn(&conn).unwrap();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].timestamp, 100);
        assert_eq!(stats[0].raw_words, 3);
        assert_eq!(stats[0].final_words, 2);
        assert_eq!(stats[0].cleaned_words, 1);
        assert_eq!(stats[1].raw_words, 0);
    }

    #[test]
    fn retried_dictation_updates_its_stats() {
        let conn = setup_conn();
        conn.execute_batch(DICTATION_STATS_MIGRATION)
            .expect("stats migration");
        insert_entry(&conn, 100, "", None);
        let id = history_id(&conn, 100);

        // A retry of a row with no stats yet creates them.
        let text = TextStats::from_texts("one two three", None);
        HistoryManager::update_stats(&conn, id, text, Some(2)).unwrap();
        let stats = HistoryManager::stats_entries_with_conn(&conn).unwrap();
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].raw_words, 3);
        assert_eq!(stats[0].correction_hits, 2);

        // An unknown correction count keeps the stored one.
        let text = TextStats::from_texts("one two", None);
        HistoryManager::update_stats(&conn, id, text, None).unwrap();
        let stats = HistoryManager::stats_entries_with_conn(&conn).unwrap();
        assert_eq!(stats[0].raw_words, 2);
        assert_eq!(stats[0].correction_hits, 2);
    }

    #[test]
    fn stats_survive_retention() {
        let mut f = fixture();
        add(&f, "typist-1.wav", NOW - 10 * DAY, false, true);
        add(&f, "typist-2.wav", NOW - DAY, false, true);
        for ts in [NOW - 10 * DAY, NOW - DAY] {
            let id = history_id(&f.conn, ts);
            let metadata = EntryMetadata {
                duration_ms: Some(1_000),
                app_name: Some("Slack".to_string()),
                correction_hits: 1,
            };
            let text = TextStats::from_texts("x", None);
            HistoryManager::record_stats(&f.conn, id, ts, text, &metadata).unwrap();
        }

        let r = run(&mut f, RecordingRetentionPeriod::Days3, 0, &FsRemover);
        assert_eq!(r.entries_removed, 1);
        assert_eq!(rows(&f), vec!["typist-2.wav"]);

        // The transcript and audio are gone, the statistics are not.
        let stats = HistoryManager::stats_entries_with_conn(&f.conn).unwrap();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].timestamp, NOW - 10 * DAY);
        assert_eq!(stats[0].app_name.as_deref(), Some("Slack"));
        assert_eq!(stats[0].correction_hits, 1);
    }
}
