import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { Page } from "../../shell/Page";
import { ArrowDown, ArrowUp, X } from "lucide-react";
import type {
  AppCategory,
  AppCategoryRule,
  CleanupLevel,
  StyleTone,
  StyleTones,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { SettingContainer } from "../../ui/SettingContainer";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { Dropdown } from "../../ui/Dropdown";
import { Input } from "../../ui/Input";
import { Button } from "../../ui/Button";
import { Alert } from "../../ui/Alert";

const CATEGORIES: { key: keyof StyleTones; category: AppCategory }[] = [
  { key: "personal", category: "personal" },
  { key: "work_chat", category: "work_chat" },
  { key: "email", category: "email" },
  { key: "other", category: "other" },
];

const CATEGORY_LABEL_KEYS: Record<AppCategory, string> = {
  personal: "dictation.style.tones.categories.personal",
  work_chat: "dictation.style.tones.categories.workChat",
  email: "dictation.style.tones.categories.email",
  other: "dictation.style.tones.categories.other",
};

const TONE_LABEL_KEYS: Record<StyleTone, string> = {
  neutral: "dictation.style.tones.options.neutral",
  formal: "dictation.style.tones.options.formal",
  casual: "dictation.style.tones.options.casual",
  very_casual: "dictation.style.tones.options.veryCasual",
};

const CLEANUP_LEVELS: CleanupLevel[] = ["none", "light", "medium", "high"];

const DEFAULT_TONES: StyleTones = {
  personal: "casual",
  work_chat: "casual",
  email: "formal",
  other: "neutral",
};

export const StyleSettings: React.FC = () => {
  const { t } = useTranslation();
  const { settings, getSetting, updateSetting, isUpdating, resetSetting } =
    useSettings();
  const [pattern, setPattern] = useState("");
  const [patternCategory, setPatternCategory] =
    useState<AppCategory>("work_chat");

  const backtrack = getSetting("backtrack_enabled") ?? false;
  const cleanupLevel = (getSetting("cleanup_level") ?? "none") as CleanupLevel;
  // Medium and High need post-processing; without it they run as Light.
  const llmLevelWithoutProvider =
    (cleanupLevel === "medium" || cleanupLevel === "high") &&
    !(getSetting("post_process_enabled") ?? false);
  const tones = (getSetting("style_tones") ?? DEFAULT_TONES) as StyleTones;
  const rules = (getSetting("app_category_rules") ?? []) as AppCategoryRule[];
  const rulesBusy = isUpdating("app_category_rules");

  const cleanupOptions = CLEANUP_LEVELS.map((level) => ({
    value: level,
    label: t(`dictation.style.cleanupLevel.options.${level}`),
  }));
  const toneOptions = (Object.keys(TONE_LABEL_KEYS) as StyleTone[]).map(
    (tone) => ({ value: tone, label: t(TONE_LABEL_KEYS[tone]) }),
  );
  const categoryOptions = CATEGORIES.map(({ category }) => ({
    value: category,
    label: t(CATEGORY_LABEL_KEYS[category]),
  }));

  const setTone = (key: keyof StyleTones, tone: StyleTone) =>
    updateSetting("style_tones", { ...tones, [key]: tone });

  const addRule = () => {
    const trimmed = pattern.trim();
    if (!trimmed) return;
    updateSetting("app_category_rules", [
      ...rules,
      { pattern: trimmed, category: patternCategory },
    ]);
    setPattern("");
  };

  const removeRule = (index: number) =>
    updateSetting(
      "app_category_rules",
      rules.filter((_, i) => i !== index),
    );

  const moveRule = (index: number, delta: number) => {
    const target = index + delta;
    if (target < 0 || target >= rules.length) return;
    const next = [...rules];
    [next[index], next[target]] = [next[target], next[index]];
    updateSetting("app_category_rules", next);
  };

  const setRuleCategory = (index: number, category: AppCategory) =>
    updateSetting(
      "app_category_rules",
      rules.map((r, i) => (i === index ? { ...r, category } : r)),
    );

  if (!settings) return null;

  return (
    <Page title={t("sidebar.style")}>
      <div className="flex flex-col gap-9">
        <SettingsGroup title={t("dictation.style.groups.cleanup")}>
          <ToggleSwitch
            checked={backtrack}
            onChange={(enabled) => updateSetting("backtrack_enabled", enabled)}
            isUpdating={isUpdating("backtrack_enabled")}
            label={t("dictation.style.backtrack.label")}
            description={t("dictation.style.backtrack.description")}
            descriptionMode="tooltip"
            grouped
          />
          <SettingContainer
            title={t("dictation.style.cleanupLevel.title")}
            description={t("dictation.style.cleanupLevel.description")}
            descriptionMode="tooltip"
            grouped
          >
            <Dropdown
              options={cleanupOptions}
              selectedValue={cleanupLevel}
              onSelect={(value) =>
                updateSetting("cleanup_level", value as CleanupLevel)
              }
              disabled={isUpdating("cleanup_level")}
            />
          </SettingContainer>
          {llmLevelWithoutProvider && (
            <Alert variant="warning" contained>
              {t("dictation.style.cleanupLevel.needsPostProcessing")}
            </Alert>
          )}
        </SettingsGroup>

        <SettingsGroup
          title={t("dictation.style.groups.tones")}
          description={t("dictation.style.tones.description")}
        >
          {CATEGORIES.map(({ key, category }) => (
            <SettingContainer
              key={key}
              title={t(CATEGORY_LABEL_KEYS[category])}
              description={t("dictation.style.tones.description")}
              descriptionMode="tooltip"
              grouped
            >
              <Dropdown
                options={toneOptions}
                selectedValue={tones[key]}
                onSelect={(value) => setTone(key, value as StyleTone)}
                disabled={isUpdating("style_tones")}
              />
            </SettingContainer>
          ))}
        </SettingsGroup>

        <SettingsGroup
          title={t("dictation.style.groups.apps")}
          description={t("dictation.style.apps.description")}
        >
          <div className="p-4 flex flex-wrap items-center gap-2">
            <Input
              type="text"
              className="flex-1 min-w-40"
              value={pattern}
              onChange={(e) => setPattern(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  addRule();
                }
              }}
              placeholder={t("dictation.style.apps.patternPlaceholder")}
              variant="compact"
              maxLength={100}
              disabled={rulesBusy}
            />
            <Dropdown
              options={categoryOptions}
              selectedValue={patternCategory}
              onSelect={(value) => setPatternCategory(value as AppCategory)}
            />
            <Button
              onClick={addRule}
              disabled={rulesBusy || !pattern.trim()}
              variant="secondary"
              size="md"
            >
              {t("dictation.style.apps.add")}
            </Button>
          </div>
          {rules.length === 0 ? (
            <div className="px-4 py-3 text-sm text-text/60">
              {t("dictation.style.apps.empty")}
            </div>
          ) : (
            rules.map((rule, index) => (
              <div
                key={`${rule.pattern}-${index}`}
                className="px-4 py-2 flex items-center justify-between gap-3"
              >
                <span className="text-sm font-medium truncate">
                  {rule.pattern}
                </span>
                <div className="flex items-center gap-1 shrink-0">
                  <Dropdown
                    options={categoryOptions}
                    selectedValue={rule.category}
                    onSelect={(value) =>
                      setRuleCategory(index, value as AppCategory)
                    }
                    disabled={rulesBusy}
                  />
                  <Button
                    onClick={() => moveRule(index, -1)}
                    disabled={rulesBusy || index === 0}
                    variant="ghost"
                    size="sm"
                    aria-label={t("dictation.style.apps.moveUp")}
                  >
                    <ArrowUp className="w-4 h-4" />
                  </Button>
                  <Button
                    onClick={() => moveRule(index, 1)}
                    disabled={rulesBusy || index === rules.length - 1}
                    variant="ghost"
                    size="sm"
                    aria-label={t("dictation.style.apps.moveDown")}
                  >
                    <ArrowDown className="w-4 h-4" />
                  </Button>
                  <Button
                    onClick={() => removeRule(index)}
                    disabled={rulesBusy}
                    variant="danger-ghost"
                    size="sm"
                    aria-label={t("dictation.style.apps.remove", {
                      pattern: rule.pattern,
                    })}
                  >
                    <X className="w-4 h-4" />
                  </Button>
                </div>
              </div>
            ))
          )}
          <div className="px-4 py-3">
            <Button
              onClick={() => resetSetting("app_category_rules")}
              disabled={rulesBusy}
              variant="secondary"
              size="sm"
            >
              {t("dictation.style.apps.reset")}
            </Button>
          </div>
        </SettingsGroup>
      </div>
    </Page>
  );
};
