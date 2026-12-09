import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Trash2 } from "lucide-react";
import { commands, type RememberedVoice } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { useModelStore } from "@/stores/modelStore";
import { Button } from "../../ui/Button";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { listenMeetingPeople } from "./meetingEvents";

/**
 * Id of the speaker embedding model in the model manager
 * (`VOICE_MODEL_ID` in src-tauri/src/managers/meeting/voices/embed.rs).
 */
export const VOICE_MODEL_ID = "voice-campplus-en";

/**
 * "Tell voices apart on calls": the setting (which downloads the voice model
 * the first time it is turned on) and the voices remembered from speakers
 * the user named.
 */
export const MeetingVoiceSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const enabled = getSetting("meeting_voice_speakers") ?? false;

  const downloadModel = useModelStore((s) => s.downloadModel);
  const progress = useModelStore((s) => s.downloadProgress[VOICE_MODEL_ID]);
  const verifying = useModelStore(
    (s) => s.verifyingModels[VOICE_MODEL_ID] ?? false,
  );
  const [fetching, setFetching] = useState(false);

  const [voices, setVoices] = useState<RememberedVoice[]>([]);

  const loadVoices = useCallback(async () => {
    try {
      const result = await commands.listRememberedVoices();
      if (result.status === "ok") setVoices(result.data);
      else console.error("Failed to list remembered voices:", result.error);
    } catch (error) {
      console.error("Failed to list remembered voices:", error);
    }
  }, []);

  useEffect(() => {
    loadVoices();
    // Naming a speaker can remember a voice.
    const unlisten = listenMeetingPeople(() => {
      loadVoices();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [loadVoices]);

  const handleToggle = async (on: boolean) => {
    if (!on) {
      updateSetting("meeting_voice_speakers", false);
      return;
    }
    try {
      const info = await commands.getModelInfo(VOICE_MODEL_ID);
      const ready = info.status === "ok" && info.data?.is_downloaded === true;
      if (!ready) {
        setFetching(true);
        // A failed download is reported by the model store's toast.
        const ok = await downloadModel(VOICE_MODEL_ID);
        if (!ok) return;
      }
      updateSetting("meeting_voice_speakers", true);
    } catch (error) {
      toast.error(
        t("settings.meetings.voices.downloadError", { error: String(error) }),
      );
    } finally {
      setFetching(false);
    }
  };

  const handleForget = async (voice: RememberedVoice) => {
    try {
      const result = await commands.deleteRememberedVoice(voice.id);
      if (result.status === "ok") {
        setVoices((prev) => prev.filter((v) => v.id !== voice.id));
      } else {
        toast.error(
          t("settings.meetings.voices.remembered.forgetError", {
            error: result.error,
          }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.voices.remembered.forgetError", {
          error: String(error),
        }),
      );
    }
  };

  let description = t("settings.meetings.voices.toggle.description");
  if (fetching && verifying) {
    description = t("settings.meetings.voices.verifying");
  } else if (fetching) {
    description = t("settings.meetings.voices.downloading", {
      percent: Math.round(progress?.percentage ?? 0),
    });
  }

  return (
    <>
      <SettingsGroup title={t("settings.meetings.voices.title")}>
        <ToggleSwitch
          checked={enabled}
          onChange={handleToggle}
          disabled={fetching}
          isUpdating={isUpdating("meeting_voice_speakers")}
          label={t("settings.meetings.voices.toggle.label")}
          description={description}
          descriptionMode="inline"
          grouped
        />
      </SettingsGroup>

      {(enabled || voices.length > 0) && (
        <SettingsGroup
          title={t("settings.meetings.voices.remembered.title")}
          description={t("settings.meetings.voices.remembered.description")}
        >
          {voices.length === 0 ? (
            <div
              data-testid="remembered-voices-empty"
              className="px-4 py-3 text-[13px] text-muted"
            >
              {t("settings.meetings.voices.remembered.empty")}
            </div>
          ) : (
            voices.map((voice) => (
              <div
                key={voice.id}
                data-testid="remembered-voice"
                className="flex items-center justify-between gap-4 px-4 py-3"
              >
                <div className="min-w-0">
                  <div className="truncate font-medium">{voice.name}</div>
                  <div className="truncate text-[13px] text-muted">
                    {[
                      voice.email,
                      t("settings.meetings.voices.remembered.meetingCount", {
                        count: voice.meeting_count,
                      }),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </div>
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => handleForget(voice)}
                  title={t("settings.meetings.voices.remembered.forget", {
                    name: voice.name,
                  })}
                  aria-label={t("settings.meetings.voices.remembered.forget", {
                    name: voice.name,
                  })}
                >
                  <Trash2 width={14} height={14} />
                </Button>
              </div>
            ))
          )}
        </SettingsGroup>
      )}
    </>
  );
};
