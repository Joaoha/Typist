import React, { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Star, X } from "lucide-react";
import { useSettings } from "@/hooks/useSettings";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { Dropdown } from "../../ui/Dropdown";
import { Input } from "../../ui/Input";
import { Button } from "../../ui/Button";

type SortMode = "starred" | "uses" | "alphabetical";

const sameWord = (a: string, b: string) =>
  a.trim().toLowerCase() === b.trim().toLowerCase();

export const DictionarySettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, refreshSettings } =
    useSettings();
  const [newWord, setNewWord] = useState("");
  const [sortMode, setSortMode] = useState<SortMode>("starred");

  // Use counts are written by the backend after each dictation.
  useEffect(() => {
    refreshSettings();
  }, [refreshSettings]);

  const customWords = (getSetting("custom_words") ?? []) as string[];
  const starredWords = (getSetting("starred_words") ?? []) as string[];
  const useCounts = getSetting("word_use_counts") ?? {};
  const autoAdd = getSetting("dictionary_auto_add") ?? false;

  const isStarred = (word: string) =>
    starredWords.some((s) => sameWord(s, word));
  const usesOf = (word: string) => useCounts[word] ?? 0;

  const sorted = useMemo(() => {
    const words = [...customWords];
    const byName = (a: string, b: string) =>
      a.localeCompare(b, undefined, { sensitivity: "base" });
    const byUses = (a: string, b: string) =>
      (useCounts[b] ?? 0) - (useCounts[a] ?? 0) || byName(a, b);
    if (sortMode === "alphabetical") return words.sort(byName);
    if (sortMode === "uses") return words.sort(byUses);
    return words.sort((a, b) => {
      const starA = starredWords.some((s) => sameWord(s, a)) ? 0 : 1;
      const starB = starredWords.some((s) => sameWord(s, b)) ? 0 : 1;
      return starA - starB || byUses(a, b);
    });
  }, [customWords, starredWords, useCounts, sortMode]);

  const handleAdd = () => {
    const word = newWord.trim().replace(/[<>"&]/g, "");
    if (!word || word.length > 50) return;
    if (customWords.some((w) => sameWord(w, word))) {
      toast.error(t("dictation.dictionary.duplicate", { word }));
      return;
    }
    updateSetting("custom_words", [...customWords, word]);
    setNewWord("");
  };

  const handleRemove = (word: string) => {
    updateSetting(
      "custom_words",
      customWords.filter((w) => w !== word),
    );
    if (isStarred(word)) {
      updateSetting(
        "starred_words",
        starredWords.filter((s) => !sameWord(s, word)),
      );
    }
  };

  const toggleStar = (word: string) => {
    updateSetting(
      "starred_words",
      isStarred(word)
        ? starredWords.filter((s) => !sameWord(s, word))
        : [...starredWords, word],
    );
  };

  const sortOptions = [
    { value: "starred", label: t("dictation.dictionary.sort.starred") },
    { value: "uses", label: t("dictation.dictionary.sort.uses") },
    {
      value: "alphabetical",
      label: t("dictation.dictionary.sort.alphabetical"),
    },
  ];

  const busy = isUpdating("custom_words") || isUpdating("starred_words");

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup
        title={t("dictation.dictionary.title")}
        description={t("dictation.dictionary.description")}
      >
        <div className="p-4 flex items-center gap-2">
          <Input
            type="text"
            className="flex-1"
            value={newWord}
            onChange={(e) => setNewWord(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                handleAdd();
              }
            }}
            placeholder={t("dictation.dictionary.addPlaceholder")}
            variant="compact"
            maxLength={50}
            disabled={busy}
          />
          <Button
            onClick={handleAdd}
            disabled={busy || !newWord.trim()}
            variant="primary"
            size="md"
          >
            {t("dictation.dictionary.add")}
          </Button>
        </div>
        <div className="px-4 py-2 flex items-center justify-between gap-3">
          <span className="text-sm font-medium">
            {t("dictation.dictionary.sortLabel")}
          </span>
          <Dropdown
            options={sortOptions}
            selectedValue={sortMode}
            onSelect={(value) => setSortMode(value as SortMode)}
          />
        </div>
        {sorted.length === 0 ? (
          <div className="px-4 py-3 text-sm text-text/60">
            {t("dictation.dictionary.empty")}
          </div>
        ) : (
          sorted.map((word) => {
            const starred = isStarred(word);
            return (
              <div
                key={word}
                className="px-4 py-2 flex items-center justify-between gap-3"
              >
                <div className="flex items-center gap-2 min-w-0">
                  <button
                    onClick={() => toggleStar(word)}
                    disabled={busy}
                    className={`p-1 rounded-md cursor-pointer transition-colors ${
                      starred
                        ? "text-logo-primary"
                        : "text-text/40 hover:text-logo-primary"
                    }`}
                    title={
                      starred
                        ? t("dictation.dictionary.unstar", { word })
                        : t("dictation.dictionary.star", { word })
                    }
                    aria-pressed={starred}
                  >
                    <Star
                      width={16}
                      height={16}
                      fill={starred ? "currentColor" : "none"}
                    />
                  </button>
                  <span className="text-sm font-medium truncate">{word}</span>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <span className="text-xs text-mid-gray">
                    {t("dictation.dictionary.uses", { count: usesOf(word) })}
                  </span>
                  <button
                    onClick={() => handleRemove(word)}
                    disabled={busy}
                    className="p-1 rounded-md text-text/40 hover:text-red-400 cursor-pointer transition-colors"
                    title={t("dictation.dictionary.remove", { word })}
                    aria-label={t("dictation.dictionary.remove", { word })}
                  >
                    <X width={16} height={16} />
                  </button>
                </div>
              </div>
            );
          })
        )}
      </SettingsGroup>

      <SettingsGroup>
        <ToggleSwitch
          checked={autoAdd}
          onChange={(enabled) => updateSetting("dictionary_auto_add", enabled)}
          isUpdating={isUpdating("dictionary_auto_add")}
          label={t("dictation.dictionary.autoAdd.label")}
          description={t("dictation.dictionary.autoAdd.description")}
          descriptionMode="inline"
          grouped
        />
      </SettingsGroup>
    </div>
  );
};
