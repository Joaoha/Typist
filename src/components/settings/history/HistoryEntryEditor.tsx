import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { commands, type HistoryEntry } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { Textarea } from "../../ui/Textarea";
import { Button } from "../../ui/Button";

interface HistoryEntryEditorProps {
  entry: HistoryEntry;
  onClose: () => void;
}

// Edit a transcript in place. Saving diffs the edit against the previous text
// on the backend, which learns new names and terms for the dictionary:
// added automatically when auto-add is on, otherwise offered here.
export const HistoryEntryEditor: React.FC<HistoryEntryEditorProps> = ({
  entry,
  onClose,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, refreshSettings } = useSettings();
  const current =
    entry.post_processed_text?.trim() || entry.transcription_text.trim();
  const [draft, setDraft] = useState(current);
  const [saving, setSaving] = useState(false);
  const [suggestions, setSuggestions] = useState<string[]>([]);

  const handleSave = async () => {
    setSaving(true);
    try {
      const result = await commands.editHistoryEntryText(entry.id, draft);
      if (result.status !== "ok") {
        toast.error(t("dictation.historyEdit.saveError"), {
          description: result.error,
        });
        return;
      }
      const { added_words, suggested_words } = result.data;
      if (added_words.length > 0) {
        await refreshSettings();
        toast.success(
          t("dictation.historyEdit.added", { words: added_words.join(", ") }),
        );
      }
      if (suggested_words.length > 0) {
        setSuggestions(suggested_words);
      } else {
        onClose();
      }
    } catch (error) {
      console.error("Failed to save edited transcript:", error);
      toast.error(t("dictation.historyEdit.saveError"));
    } finally {
      setSaving(false);
    }
  };

  const addSuggestion = (word: string) => {
    const customWords = (getSetting("custom_words") ?? []) as string[];
    if (!customWords.some((w) => w.toLowerCase() === word.toLowerCase())) {
      updateSetting("custom_words", [...customWords, word]);
      toast.success(t("dictation.historyEdit.added", { words: word }));
    }
    const remaining = suggestions.filter((s) => s !== word);
    setSuggestions(remaining);
    if (remaining.length === 0) onClose();
  };

  if (suggestions.length > 0) {
    return (
      <div className="flex flex-col gap-2 rounded-lg border border-mid-gray/20 p-3">
        <p className="text-xs text-mid-gray">
          {t("dictation.historyEdit.suggestions")}
        </p>
        <div className="flex flex-wrap gap-1">
          {suggestions.map((word) => (
            <Button
              key={word}
              onClick={() => addSuggestion(word)}
              variant="secondary"
              size="sm"
            >
              {t("dictation.historyEdit.addWord", { word })}
            </Button>
          ))}
          <Button onClick={onClose} variant="ghost" size="sm">
            {t("dictation.historyEdit.dismiss")}
          </Button>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2 rounded-lg border border-mid-gray/20 p-3">
      <Textarea
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        variant="compact"
        disabled={saving}
        aria-label={t("dictation.historyEdit.edit")}
      />
      <div className="flex gap-2">
        <Button
          onClick={handleSave}
          disabled={saving || !draft.trim() || draft.trim() === current}
          variant="primary"
          size="md"
        >
          {t("dictation.historyEdit.save")}
        </Button>
        <Button
          onClick={onClose}
          disabled={saving}
          variant="secondary"
          size="md"
        >
          {t("dictation.historyEdit.cancel")}
        </Button>
      </div>
    </div>
  );
};
