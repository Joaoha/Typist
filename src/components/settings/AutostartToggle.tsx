import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";
import { commands } from "@/bindings";

interface AutostartToggleProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const AutostartToggle: React.FC<AutostartToggleProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const [forcedByPolicy, setForcedByPolicy] = useState(false);

    useEffect(() => {
      commands
        .getManagedPolicy()
        .then((policy) => setForcedByPolicy(policy.force_launch_at_login))
        .catch((error) =>
          console.error("Failed to read managed policy:", error),
        );
    }, []);

    const autostartEnabled =
      forcedByPolicy || (getSetting("autostart_enabled") ?? false);

    return (
      <ToggleSwitch
        checked={autostartEnabled}
        onChange={(enabled) => updateSetting("autostart_enabled", enabled)}
        disabled={forcedByPolicy}
        isUpdating={isUpdating("autostart_enabled")}
        label={t("settings.advanced.autostart.label")}
        description={
          forcedByPolicy
            ? t("settings.advanced.autostart.managed")
            : t("settings.advanced.autostart.description")
        }
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  },
);
