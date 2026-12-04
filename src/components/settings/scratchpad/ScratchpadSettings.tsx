import React from "react";
import { useTranslation } from "react-i18next";
import { Page } from "../../shell/Page";
import { commands } from "@/bindings";
import { SettingContainer, SettingsGroup } from "@/components/ui";
import { Button } from "../../ui/Button";
import { ShortcutInput } from "../ShortcutInput";

export const ScratchpadSettings: React.FC = () => {
  const { t } = useTranslation();

  const openScratchpad = async () => {
    try {
      const result = await commands.toggleScratchpadWindow();
      if (result.status === "error") {
        console.error("Failed to open the scratchpad:", result.error);
      }
    } catch (error) {
      console.error("Failed to open the scratchpad:", error);
    }
  };

  return (
    <Page title={t("sidebar.scratchpad")}>
      <div className="flex flex-col gap-9">
        <SettingsGroup description={t("scratchpad.settingsDescription")}>
          <ShortcutInput shortcutId="scratchpad_toggle" grouped={true} />
          <SettingContainer
            title={t("scratchpad.open")}
            description={t("scratchpad.openDescription")}
            descriptionMode="tooltip"
            layout="horizontal"
            grouped={true}
          >
            <Button variant="primary" size="md" onClick={openScratchpad}>
              {t("scratchpad.openButton")}
            </Button>
          </SettingContainer>
        </SettingsGroup>
      </div>
    </Page>
  );
};
