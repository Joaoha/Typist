import React from "react";
import { useTranslation } from "react-i18next";
import { DictionarySettings } from "../settings/dictionary/DictionarySettings";
import { TranscriptionCorrections } from "../settings/TranscriptionCorrections";
import { SettingsGroup } from "../ui/SettingsGroup";

/**
 * The Dictionary page: custom words (with stars, use counts and auto-add)
 * and exact corrections.
 */
export const DictionaryView: React.FC = () => {
  const { t } = useTranslation();
  return (
    <div className="max-w-3xl w-full mx-auto flex flex-col gap-6 py-4">
      <header className="flex flex-col gap-1 px-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          {t("dictionaryPage.title")}
        </h1>
        <p className="text-sm text-mid-gray">
          {t("dictionaryPage.description")}
        </p>
      </header>
      <DictionarySettings />
      <SettingsGroup>
        <TranscriptionCorrections descriptionMode="inline" grouped />
      </SettingsGroup>
    </div>
  );
};
