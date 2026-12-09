import React from "react";
import { useTranslation } from "react-i18next";
import type {
  MeetingAutoRecordApps,
  MeetingAutoRecordMode,
  MeetingScreenshotTarget,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { useOsType } from "@/hooks/useOsType";
import { Dropdown } from "../../ui/Dropdown";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";

const DEFAULT_APPS: MeetingAutoRecordApps = {
  teams: true,
  zoom: true,
  meet: true,
  webex: true,
  slack: true,
};

const APP_KEYS: (keyof MeetingAutoRecordApps)[] = [
  "teams",
  "zoom",
  "meet",
  "webex",
  "slack",
];

const GRACE_OPTIONS = [10, 30, 60, 120, 300];

export const MeetingAutoRecordSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const osType = useOsType();

  const mode: MeetingAutoRecordMode =
    getSetting("meeting_auto_record") ?? "off";
  const apps = getSetting("meeting_auto_record_apps") ?? DEFAULT_APPS;
  const grace = getSetting("meeting_auto_stop_grace_secs") ?? 30;
  const target: MeetingScreenshotTarget =
    getSetting("meeting_screenshot_target") ?? "region";
  const openEditor = getSetting("meeting_screenshot_editor") ?? true;
  const teamsCaptions = getSetting("meeting_teams_captions") ?? true;
  const off = mode === "off";
  // Google Meet is only detected on Windows, from the browser's microphone
  // session; elsewhere a tab title alone is not trusted.
  const appKeys =
    osType === "linux" ? APP_KEYS.filter((key) => key !== "meet") : APP_KEYS;

  const graceOptions = (
    GRACE_OPTIONS.includes(grace) ? GRACE_OPTIONS : [...GRACE_OPTIONS, grace]
  )
    .sort((a, b) => a - b)
    .map((seconds) => ({
      value: String(seconds),
      label: t("settings.meetings.autoRecord.grace.value", { seconds }),
    }));

  return (
    <SettingsGroup
      title={t("settings.meetings.autoRecord.title")}
      description={t("settings.meetings.autoRecord.description")}
    >
      <SettingContainer
        title={t("settings.meetings.autoRecord.mode.label")}
        description={t("settings.meetings.autoRecord.mode.description")}
        descriptionMode="tooltip"
        grouped
      >
        <Dropdown
          options={[
            { value: "off", label: t("settings.meetings.autoRecord.mode.off") },
            { value: "ask", label: t("settings.meetings.autoRecord.mode.ask") },
            {
              value: "always",
              label: t("settings.meetings.autoRecord.mode.always"),
            },
          ]}
          selectedValue={mode}
          onSelect={(value) =>
            updateSetting("meeting_auto_record", value as MeetingAutoRecordMode)
          }
          disabled={isUpdating("meeting_auto_record")}
        />
      </SettingContainer>

      {appKeys.map((key) => (
        <ToggleSwitch
          key={key}
          checked={apps[key]}
          onChange={(checked) =>
            updateSetting("meeting_auto_record_apps", {
              ...apps,
              [key]: checked,
            })
          }
          disabled={off}
          isUpdating={isUpdating("meeting_auto_record_apps")}
          label={t(`settings.meetings.autoRecord.apps.${key}`)}
          description={t("settings.meetings.autoRecord.apps.description")}
          descriptionMode="tooltip"
          grouped
        />
      ))}

      <SettingContainer
        title={t("settings.meetings.autoRecord.grace.label")}
        description={t("settings.meetings.autoRecord.grace.description")}
        descriptionMode="tooltip"
        grouped
        disabled={off}
      >
        <Dropdown
          options={graceOptions}
          selectedValue={String(grace)}
          onSelect={(value) =>
            updateSetting("meeting_auto_stop_grace_secs", Number(value))
          }
          disabled={off || isUpdating("meeting_auto_stop_grace_secs")}
        />
      </SettingContainer>

      {osType === "linux" && !off && (
        <p className="px-4 py-2 text-xs text-mid-gray">
          {t("settings.meetings.autoRecord.platformNote")}
        </p>
      )}

      <SettingContainer
        title={t("settings.meetings.screenshotTarget.label")}
        description={t("settings.meetings.screenshotTarget.description")}
        descriptionMode="tooltip"
        grouped
      >
        <Dropdown
          options={[
            {
              value: "region",
              label: t("settings.meetings.screenshotTarget.region"),
            },
            {
              value: "screen",
              label: t("settings.meetings.screenshotTarget.screen"),
            },
            {
              value: "active_window",
              label: t("settings.meetings.screenshotTarget.activeWindow"),
            },
          ]}
          selectedValue={target}
          onSelect={(value) =>
            updateSetting(
              "meeting_screenshot_target",
              value as MeetingScreenshotTarget,
            )
          }
          disabled={isUpdating("meeting_screenshot_target")}
        />
      </SettingContainer>

      <ToggleSwitch
        label={t("settings.meetings.screenshotEditor.label")}
        description={t("settings.meetings.screenshotEditor.description")}
        descriptionMode="tooltip"
        grouped
        checked={openEditor}
        onChange={(enabled) =>
          updateSetting("meeting_screenshot_editor", enabled)
        }
        isUpdating={isUpdating("meeting_screenshot_editor")}
      />

      {/* Teams captions are read through UI Automation (Windows) or the
          Accessibility API (macOS). */}
      {osType !== "linux" && (
        <ToggleSwitch
          label={t("settings.meetings.teamsCaptions.label")}
          description={t("settings.meetings.teamsCaptions.description")}
          descriptionMode="tooltip"
          grouped
          checked={teamsCaptions}
          onChange={(enabled) =>
            updateSetting("meeting_teams_captions", enabled)
          }
          isUpdating={isUpdating("meeting_teams_captions")}
        />
      )}
    </SettingsGroup>
  );
};
