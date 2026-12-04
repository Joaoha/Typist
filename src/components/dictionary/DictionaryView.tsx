import React from "react";
import { useTranslation } from "react-i18next";
import { DictionarySettings } from "../settings/dictionary/DictionarySettings";
import { TranscriptionCorrections } from "../settings/TranscriptionCorrections";
import { SettingsGroup } from "../ui/SettingsGroup";
import { Page } from "../shell/Page";

/**
 * The Dictionary page: custom words (with stars, use counts and auto-add)
 * and exact corrections.
 */
export const DictionaryView: React.FC = () => {
  const { t } = useTranslation();
  return (
    <Page
      title={t("dictionaryPage.title")}
      sub={t("dictionaryPage.description")}
    >
      <div className="flex flex-col gap-9">
        <DictionarySettings />
        <SettingsGroup>
          <TranscriptionCorrections descriptionMode="inline" grouped />
        </SettingsGroup>
      </div>
    </Page>
  );
};
