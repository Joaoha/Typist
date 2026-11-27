// Commands for snippets, the dictionary, backtrack, cleanup levels and style.
// Plain comments rather than doc comments keep the generated bindings stable.

use crate::managers::history::{HistoryEntry, HistoryManager};
use crate::settings::{get_settings, write_settings};
use crate::text_pipeline::cleanup::CleanupLevel;
use crate::text_pipeline::dictionary::suggest_new_terms;
use crate::text_pipeline::snippets::Snippet;
use crate::text_pipeline::style::{AppCategoryRule, StyleTones};
use serde::Serialize;
use specta::Type;
use std::sync::Arc;
use tauri::{AppHandle, State};

const MAX_SNIPPETS: usize = 500;
const MAX_CUE_CHARS: usize = 200;
const MAX_EXPANSION_CHARS: usize = 20_000;
const MAX_RULES: usize = 200;
const MAX_EDIT_CHARS: usize = 100_000;

// Result of editing a history transcript: the updated entry plus dictionary
// terms learned from the edit, either added already or offered to the user.
#[derive(Serialize, Debug, Clone, Type)]
pub struct HistoryEditResult {
    pub entry: HistoryEntry,
    pub suggested_words: Vec<String>,
    pub added_words: Vec<String>,
}

fn clean_snippets(snippets: Vec<Snippet>) -> Result<Vec<Snippet>, String> {
    if snippets.len() > MAX_SNIPPETS {
        return Err(format!("At most {} snippets are supported", MAX_SNIPPETS));
    }
    let mut out = Vec::with_capacity(snippets.len());
    for snippet in snippets {
        let cue = snippet.cue.trim().to_string();
        if cue.is_empty() {
            continue;
        }
        if cue.chars().count() > MAX_CUE_CHARS {
            return Err(format!(
                "Snippet cues are limited to {} characters",
                MAX_CUE_CHARS
            ));
        }
        if snippet.expansion.chars().count() > MAX_EXPANSION_CHARS {
            return Err(format!(
                "Snippet text is limited to {} characters",
                MAX_EXPANSION_CHARS
            ));
        }
        out.push(Snippet {
            id: snippet.id,
            cue,
            expansion: snippet.expansion,
            embedded: snippet.embedded,
        });
    }
    Ok(out)
}

#[tauri::command]
#[specta::specta]
pub fn update_snippets(app: AppHandle, snippets: Vec<Snippet>) -> Result<(), String> {
    let snippets = clean_snippets(snippets)?;
    let mut settings = get_settings(&app);
    settings.snippets = snippets;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn update_starred_words(app: AppHandle, words: Vec<String>) -> Result<(), String> {
    let mut settings = get_settings(&app);
    let mut starred: Vec<String> = Vec::new();
    for word in words {
        let word = word.trim().to_string();
        if !word.is_empty() && !starred.iter().any(|w| w.eq_ignore_ascii_case(&word)) {
            starred.push(word);
        }
    }
    settings.starred_words = starred;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_dictionary_auto_add_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut settings = get_settings(&app);
    settings.dictionary_auto_add = enabled;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_backtrack_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut settings = get_settings(&app);
    settings.backtrack_enabled = enabled;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_level_setting(app: AppHandle, level: CleanupLevel) -> Result<(), String> {
    let mut settings = get_settings(&app);
    settings.cleanup_level = level;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn update_style_tones(app: AppHandle, tones: StyleTones) -> Result<(), String> {
    let mut settings = get_settings(&app);
    settings.style_tones = tones;
    write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn update_app_category_rules(
    app: AppHandle,
    rules: Vec<AppCategoryRule>,
) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(format!("At most {} app rules are supported", MAX_RULES));
    }
    let rules: Vec<AppCategoryRule> = rules
        .into_iter()
        .map(|r| AppCategoryRule {
            pattern: r.pattern.trim().to_string(),
            category: r.category,
        })
        .filter(|r| !r.pattern.is_empty())
        .collect();
    let mut settings = get_settings(&app);
    settings.app_category_rules = rules;
    write_settings(&app, settings);
    Ok(())
}

// Save the user's correction of a history transcript, then diff it against
// the previous text to learn new proper nouns for the dictionary: added
// straight away when auto-add is on, otherwise returned as suggestions.
#[tauri::command]
#[specta::specta]
pub async fn edit_history_entry_text(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
    text: String,
) -> Result<HistoryEditResult, String> {
    if text.chars().count() > MAX_EDIT_CHARS {
        return Err(format!(
            "Transcripts are limited to {} characters",
            MAX_EDIT_CHARS
        ));
    }
    let previous = history_manager
        .get_entry_by_id(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("History entry {} not found", id))?;
    let before = previous
        .post_processed_text
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| previous.transcription_text.clone());

    let entry = history_manager
        .update_edited_text(id, text.clone())
        .map_err(|e| e.to_string())?;

    let mut settings = get_settings(&app);
    let learned = suggest_new_terms(&before, &text, &settings.custom_words);
    if settings.dictionary_auto_add && !learned.is_empty() {
        settings.custom_words.extend(learned.iter().cloned());
        write_settings(&app, settings);
        return Ok(HistoryEditResult {
            entry,
            suggested_words: Vec::new(),
            added_words: learned,
        });
    }
    Ok(HistoryEditResult {
        entry,
        suggested_words: learned,
        added_words: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(cue: &str, expansion: &str) -> Snippet {
        Snippet {
            id: "id".to_string(),
            cue: cue.to_string(),
            expansion: expansion.to_string(),
            embedded: false,
        }
    }

    #[test]
    fn snippets_are_trimmed_and_blank_cues_dropped() {
        let out = clean_snippets(vec![snippet("  hi there ", "x"), snippet("  ", "y")]).unwrap();
        assert_eq!(out, vec![snippet("hi there", "x")]);
    }

    #[test]
    fn oversized_snippets_are_rejected() {
        let long_cue = "a".repeat(MAX_CUE_CHARS + 1);
        assert!(clean_snippets(vec![snippet(&long_cue, "x")]).is_err());
        let long_text = "a".repeat(MAX_EXPANSION_CHARS + 1);
        assert!(clean_snippets(vec![snippet("cue", &long_text)]).is_err());
    }
}
