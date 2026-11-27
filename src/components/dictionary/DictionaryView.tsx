import React from "react";
import { useTranslation } from "react-i18next";
import { CustomWords } from "../settings/CustomWords";
import { TranscriptionCorrections } from "../settings/TranscriptionCorrections";
import { SettingsGroup } from "../ui/SettingsGroup";

/** Custom words and exact corrections, promoted to a top-level page. */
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
      <SettingsGroup>
        <CustomWords descriptionMode="inline" grouped />
        <TranscriptionCorrections descriptionMode="inline" grouped />
      </SettingsGroup>
    </div>
  );
};
