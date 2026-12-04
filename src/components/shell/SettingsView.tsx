import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import {
  SECTIONS_CONFIG,
  settingsSections,
  type SidebarSection,
} from "../Sidebar";
import { Page } from "./Page";

interface SettingsViewProps {
  activeTab: SidebarSection;
  onTabChange: (tab: SidebarSection) => void;
}

/**
 * The Settings page: every section registered with "settings" placement
 * (General, Models, Advanced, Post Process, Debug, ...) in a sub-navigation
 * on the left, with the chosen section's setting rows beside it.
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
    <Page title={t("settingsShell.title")}>
      {/* Narrow windows stack the sub-navigation above the rows. */}
      <div className="grid grid-cols-1 gap-x-12 gap-y-6 min-[1000px]:grid-cols-[176px_minmax(0,1fr)]">
        <div
          role="tablist"
          aria-label={t("settingsShell.tabsLabel")}
          className="flex flex-row flex-wrap gap-0.5 self-start p-px min-[1000px]:flex-col min-[1000px]:flex-nowrap"
        >
          {tabs.map((tab) => {
            const selected = tab.id === active?.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                id={`settings-tab-${tab.id}`}
                aria-selected={selected}
                aria-controls="settings-panel"
                data-active={selected}
                data-testid={`settings-tab-${tab.id}`}
                onClick={() => onTabChange(tab.id)}
                className="ty-nav-item max-[999px]:w-auto"
              >
                <span className="truncate">{t(tab.labelKey)}</span>
              </button>
            );
          })}
        </div>
        <div
          role="tabpanel"
          id="settings-panel"
          aria-labelledby={active ? `settings-tab-${active.id}` : undefined}
          className="min-w-0"
        >
          {active && (
            <h2 className="ty-display mb-5 text-[18px]">
              {t(active.labelKey)}
            </h2>
          )}
          <ActiveComponent />
        </div>
      </div>
    </Page>
  );
};
