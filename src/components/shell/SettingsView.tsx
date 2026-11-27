import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import {
  SECTIONS_CONFIG,
  settingsSections,
  type SidebarSection,
} from "../Sidebar";

interface SettingsViewProps {
  activeTab: SidebarSection;
  onTabChange: (tab: SidebarSection) => void;
}

/**
 * The Settings page: every section registered with "settings" placement
 * (General, Models, Advanced, Post Process, Debug, ...) as a tab.
 */
export const SettingsView: React.FC<SettingsViewProps> = ({
  activeTab,
  onTabChange,
}) => {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const tabs = settingsSections(settings);
  const active = tabs.find((tab) => tab.id === activeTab) ?? tabs[0];
  const ActiveComponent =
    active?.component ?? SECTIONS_CONFIG.general.component;

  return (
    <div className="w-full flex flex-col items-center gap-6 py-4">
      <div className="max-w-3xl w-full flex flex-col gap-4">
        <h1 className="px-1 text-2xl font-semibold tracking-tight">
          {t("settingsShell.title")}
        </h1>
        <div
          role="tablist"
          aria-label={t("settingsShell.tabsLabel")}
          className="flex flex-wrap gap-1 border-b border-mid-gray/20"
        >
          {tabs.map((tab) => {
            const selected = tab.id === active?.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={selected}
                data-testid={`settings-tab-${tab.id}`}
                onClick={() => onTabChange(tab.id)}
                className={`px-3 py-2 -mb-px text-sm border-b-2 transition-colors cursor-pointer ${
                  selected
                    ? "border-logo-primary text-text font-semibold"
                    : "border-transparent text-text/65 hover:text-text"
                }`}
              >
                {t(tab.labelKey)}
              </button>
            );
          })}
        </div>
      </div>
      <ActiveComponent />
    </div>
  );
};
