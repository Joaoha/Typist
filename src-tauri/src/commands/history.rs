use crate::actions::{process_transcription_output_with, AppContext, OutputOptions};
use crate::managers::{
    history::{HistoryManager, PaginatedHistory},
    transcription::TranscriptionManager,
};
use crate::text_pipeline::style::AppCategory;
use std::sync::Arc;
use tauri::{AppHandle, State};

#[tauri::command]
#[specta::specta]
pub async fn get_history_entries(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    cursor: Option<i64>,
    limit: Option<usize>,
) -> Result<PaginatedHistory, String> {
    history_manager
        .get_history_entries(cursor, limit)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn toggle_history_entry_saved(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
) -> Result<(), String> {
    history_manager
        .toggle_saved_status(id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_audio_file_path(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    file_name: String,
) -> Result<String, String> {
    let path = history_manager
        .get_audio_file_path(&file_name)
        .map_err(|e| e.to_string())?;
    path.to_str()
        .ok_or_else(|| "Invalid file path".to_string())
        .map(|s| s.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn delete_history_entry(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
) -> Result<(), String> {
    history_manager
        .delete_entry(id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn retry_history_entry_transcription(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    transcription_manager: State<'_, Arc<TranscriptionManager>>,
    id: i64,
) -> Result<(), String> {
    let entry = history_manager
        .get_entry_by_id(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("History entry {} not found", id))?;

    let audio_path = history_manager
        .get_audio_file_path(&entry.file_name)
        .map_err(|e| e.to_string())?;
    let samples = crate::audio_toolkit::read_wav_samples(&audio_path)
        .map_err(|e| format!("Failed to load audio: {}", e))?;

    if samples.is_empty() {
        return Err("Recording has no audio samples".to_string());
    }

    transcription_manager.initiate_model_load();

    let tm = Arc::clone(&transcription_manager);
    // Corrections are counted on the thread that transcribes, so read the
    // count inside the same blocking task.
    let (transcription, correction_hits) = tauri::async_runtime::spawn_blocking(move || {
        crate::audio_toolkit::text::reset_correction_hits();
        let result = tm.transcribe(samples);
        (result, crate::audio_toolkit::text::take_correction_hits())
    })
    .await
    .map_err(|e| format!("Transcription task panicked: {}", e))?;
    let transcription = transcription.map_err(|e| e.to_string())?;

    if transcription.is_empty() {
        return Err("Recording contains no speech".to_string());
    }

    // Re-running post-processing goes through the same external-request gate
    // as live dictation (`process_transcription_output`), so a retry cannot
    // reach a provider while post-processing is off or blocked by policy.
    // A retry reuses the original dictation's app category (Typist itself is
    // in front now) and does not count dictionary uses a second time.
    let app_category = history_manager
        .get_app_category(id)
        .ok()
        .flatten()
        .unwrap_or(AppCategory::Other);
    let options = OutputOptions {
        count_dictionary_uses: false,
        app: AppContext::Known(app_category),
    };
    let processed = process_transcription_output_with(
        &app,
        &transcription,
        entry.post_process_requested,
        options,
    )
    .await;
    history_manager
        .update_transcription_with_stats(
            id,
            transcription,
            processed.post_processed_text,
            processed.post_process_prompt,
            Some(correction_hits),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn update_history_limit(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    limit: usize,
) -> Result<(), String> {
    if let Some(max) = crate::security::managed_policy::current().max_history_entries {
        if limit > max as usize {
            return Err(format!(
                "Your administrator limits history to {} entries",
                max
            ));
        }
    }
    let mut settings = crate::settings::get_settings(&app);
    settings.history_limit = limit;
    crate::settings::write_settings(&app, settings);

    history_manager
        .cleanup_old_entries()
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn update_recording_retention_period(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    period: String,
) -> Result<(), String> {
    use crate::settings::RecordingRetentionPeriod;

    let retention_period = match period.as_str() {
        "never" => RecordingRetentionPeriod::Never,
        "preserve_limit" => RecordingRetentionPeriod::PreserveLimit,
        "days3" => RecordingRetentionPeriod::Days3,
        "weeks2" => RecordingRetentionPeriod::Weeks2,
        "months3" => RecordingRetentionPeriod::Months3,
        _ => return Err(format!("Invalid retention period: {}", period)),
    };

    if crate::security::managed_policy::current()
        .recording_retention
        .is_some()
    {
        return Err("Recording retention is managed by your administrator".to_string());
    }

    let mut settings = crate::settings::get_settings(&app);
    settings.recording_retention_period = retention_period;
    crate::settings::write_settings(&app, settings);

    history_manager
        .cleanup_old_entries()
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn search_history_entries(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    query: String,
    cursor: Option<i64>,
    limit: Option<usize>,
) -> Result<PaginatedHistory, String> {
    history_manager
        .search_history_entries(&query, cursor, limit)
        .await
        .map_err(|e| e.to_string())
}

/// Usage statistics for the Insights view, computed locally from history.
/// `utc_offset_minutes` is the user's offset from UTC (e.g. 60 for UTC+1),
/// so days and hours are the user's local ones.
#[tauri::command]
#[specta::specta]
pub async fn get_insights(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    utc_offset_minutes: i32,
) -> Result<crate::insights::InsightsSummary, String> {
    let entries = match history_manager.stats_entries() {
        Ok(entries) => entries,
        Err(e) => return Err(e.to_string()),
    };
    Ok(crate::insights::compute_insights(
        &entries,
        chrono::Utc::now().timestamp(),
        crate::insights::offset_from_minutes(utc_offset_minutes),
    ))
}
