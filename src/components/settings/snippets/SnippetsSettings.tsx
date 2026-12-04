import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { Page } from "../../shell/Page";
import { toast } from "sonner";
import { Pencil, Trash2 } from "lucide-react";
import type { Snippet } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { Input } from "../../ui/Input";
import { Textarea } from "../../ui/Textarea";
import { Button } from "../../ui/Button";

// Same normalisation the Rust matcher uses: case and punctuation ignored.
const normaliseCue = (cue: string) =>
  cue
    .toLowerCase()
    .replace(/['’]/g, "")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();

const newId = () =>
  typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random().toString(36).slice(2)}`;

export const SnippetsSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const snippets = (getSetting("snippets") ?? []) as Snippet[];
  const [editingId, setEditingId] = useState<string | null>(null);
  const [cue, setCue] = useState("");
  const [expansion, setExpansion] = useState("");
  const [embedded, setEmbedded] = useState(false);
  const busy = isUpdating("snippets");

  const resetForm = () => {
    setEditingId(null);
    setCue("");
    setExpansion("");
    setEmbedded(false);
  };

  const handleSave = () => {
    const trimmedCue = cue.trim();
    if (!trimmedCue || !expansion.trim()) return;
    const key = normaliseCue(trimmedCue);
    if (
      snippets.some((s) => s.id !== editingId && normaliseCue(s.cue) === key)
    ) {
      toast.error(t("dictation.snippets.duplicate", { cue: trimmedCue }));
      return;
    }
    // Embedded matching needs a cue of two or more words.
    const canEmbed = key.includes(" ");
    const fields = {
      cue: trimmedCue,
      expansion,
      embedded: embedded && canEmbed,
    };
    const next: Snippet[] = editingId
      ? snippets.map((s) => (s.id === editingId ? { ...s, ...fields } : s))
      : [...snippets, { id: newId(), ...fields }];
    updateSetting("snippets", next);
    resetForm();
  };

  const handleEdit = (snippet: Snippet) => {
    setEditingId(snippet.id);
    setCue(snippet.cue);
    setExpansion(snippet.expansion);
    setEmbedded(snippet.embedded ?? false);
  };

  const handleDelete = (id: string) => {
    updateSetting(
      "snippets",
      snippets.filter((s) => s.id !== id),
    );
    if (editingId === id) resetForm();
  };

  const singleWordCue = cue.trim() !== "" && !normaliseCue(cue).includes(" ");

  return (
    <Page title={t("sidebar.snippets")}>
      <div className="flex flex-col gap-9">
        <SettingsGroup description={t("dictation.snippets.description")}>
          <div className="p-4 flex flex-col gap-3">
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">
                {t("dictation.snippets.cueLabel")}
              </span>
              <Input
                type="text"
                value={cue}
                onChange={(e) => setCue(e.target.value)}
                placeholder={t("dictation.snippets.cuePlaceholder")}
                variant="compact"
                maxLength={200}
                disabled={busy}
              />
            </label>
            <label
              className={`flex items-center gap-2 text-sm ${singleWordCue ? "opacity-50" : "cursor-pointer"}`}
            >
              <input
                type="checkbox"
                checked={embedded && !singleWordCue}
                onChange={(e) => setEmbedded(e.target.checked)}
                disabled={busy || singleWordCue}
              />
              <span>{t("dictation.snippets.embeddedLabel")}</span>
            </label>
            <p className="text-xs text-mid-gray">
              {singleWordCue
                ? t("dictation.snippets.embeddedHint")
                : t("dictation.snippets.embeddedDescription")}
            </p>
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">
                {t("dictation.snippets.expansionLabel")}
              </span>
              <Textarea
                value={expansion}
                onChange={(e) => setExpansion(e.target.value)}
                placeholder={t("dictation.snippets.expansionPlaceholder")}
                variant="compact"
                maxLength={20000}
                disabled={busy}
              />
            </label>
            <p className="text-xs text-mid-gray">
              {t("dictation.snippets.formattingHint")}
            </p>
            <div className="flex gap-2">
              <Button
                onClick={handleSave}
                disabled={busy || !cue.trim() || !expansion.trim()}
                variant="primary"
                size="md"
              >
                {editingId
                  ? t("dictation.snippets.save")
                  : t("dictation.snippets.add")}
              </Button>
              {editingId && (
                <Button onClick={resetForm} variant="secondary" size="md">
                  {t("dictation.snippets.cancel")}
                </Button>
              )}
            </div>
          </div>
          {snippets.length === 0 ? (
            <div className="px-4 py-3 text-sm text-text/60">
              {t("dictation.snippets.empty")}
            </div>
          ) : (
            snippets.map((snippet) => (
              <div
                key={snippet.id}
                className="px-4 py-3 flex items-start justify-between gap-3"
              >
                <div className="min-w-0 flex flex-col gap-1">
                  <p className="text-sm font-semibold break-words">
                    {snippet.cue}
                  </p>
                  <p className="text-xs text-text/70 whitespace-pre-wrap break-words line-clamp-3">
                    {snippet.expansion}
                  </p>
                </div>
                <div className="flex shrink-0 gap-1">
                  <Button
                    onClick={() => handleEdit(snippet)}
                    variant="ghost"
                    size="sm"
                    title={t("dictation.snippets.edit")}
                    aria-label={t("dictation.snippets.edit")}
                    disabled={busy}
                  >
                    <Pencil className="w-4 h-4" />
                  </Button>
                  <Button
                    onClick={() => handleDelete(snippet.id)}
                    variant="danger-ghost"
                    size="sm"
                    title={t("dictation.snippets.delete")}
                    aria-label={t("dictation.snippets.delete")}
                    disabled={busy}
                  >
                    <Trash2 className="w-4 h-4" />
                  </Button>
                </div>
              </div>
            ))
          )}
        </SettingsGroup>
      </div>
    </Page>
  );
};
