import React from "react";
import { useTranslation } from "react-i18next";
import type { AccentTheme } from "@/bindings";
import {
  ACCENT_SWATCHES,
  ACCENT_THEMES,
  DEFAULT_ACCENT_THEME,
  isAccentTheme,
} from "@/lib/theme";
import { useSettings } from "../../hooks/useSettings";
import { SettingContainer } from "../ui/SettingContainer";

/**
 * Colour theme: one swatch per colourway. The choice is saved as the
 * `accent_theme` setting and applied to every window straight away.
 */
export const AccentThemePicker: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const saved = getSetting("accent_theme");
  const selected: AccentTheme = isAccentTheme(saved)
    ? saved
    : DEFAULT_ACCENT_THEME;
  const title = t("settings.general.accentTheme.title");

  return (
    <SettingContainer
      title={title}
      description={t("settings.general.accentTheme.description")}
    >
      <div
        role="radiogroup"
        aria-label={title}
        className="flex items-center gap-3"
      >
        <span className="text-[13px] text-muted">
          {t(`settings.general.accentTheme.options.${selected}`)}
        </span>
        {ACCENT_THEMES.map((theme) => {
          const name = t(`settings.general.accentTheme.options.${theme}`);
          const checked = theme === selected;
          return (
            <button
              key={theme}
              type="button"
              role="radio"
              aria-checked={checked}
              aria-label={name}
              title={name}
              data-testid={`accent-theme-${theme}`}
              disabled={isUpdating("accent_theme")}
              onClick={() => {
                if (!checked) updateSetting("accent_theme", theme);
              }}
              className="h-6 w-6 shrink-0 cursor-pointer rounded-full transition-shadow focus:outline-none focus-visible:ring-2 focus-visible:ring-ink disabled:cursor-not-allowed"
              style={{
                background: ACCENT_SWATCHES[theme],
                boxShadow: checked
                  ? "0 0 0 2px var(--surface), 0 0 0 4px var(--ink)"
                  : "inset 0 0 0 1px var(--line)",
              }}
            />
          );
        })}
      </div>
    </SettingContainer>
  );
};
