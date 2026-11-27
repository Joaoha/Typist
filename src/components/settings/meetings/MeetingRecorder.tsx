import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { AppWindow, Camera, Circle, Loader2, Square } from "lucide-react";
import type {
  MeetingAsset,
  MeetingScreenshotTarget,
  MeetingSegment,
  MeetingStatus,
} from "@/bindings";
import { computeElapsedSecs, formatDuration } from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { MeetingTimeline } from "./MeetingScreenshots";

interface MeetingRecorderProps {
  status: MeetingStatus | null;
  statusReceivedAt: number;
  systemAudioSupported: boolean | null;
  includeSystemAudio: boolean;
  onIncludeSystemAudioChange: (value: boolean) => void;
  liveSegments: MeetingSegment[];
  busy: boolean;
  onStart: () => void;
  onStop: () => void;
  liveAssets: MeetingAsset[];
  onAssetChanged: (asset: MeetingAsset | null, id: number) => void;
  capturing: boolean;
  onScreenshot: (
    target: MeetingScreenshotTarget,
    caption: string | null,
  ) => Promise<boolean>;
}

export const MeetingRecorder: React.FC<MeetingRecorderProps> = ({
  status,
  statusReceivedAt,
  systemAudioSupported,
  includeSystemAudio,
  onIncludeSystemAudioChange,
  liveSegments,
  busy,
  onStart,
  onStop,
  liveAssets,
  onAssetChanged,
  capturing,
  onScreenshot,
}) => {
  const { t } = useTranslation();
  const state = status?.state ?? "idle";
  const isRecording = state === "recording";
  const isFinalising = state === "finalising";
  const isActive = isRecording || isFinalising;

  // Tick once a second while recording so the elapsed clock stays live.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!isRecording) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [isRecording]);

  const elapsed = status
    ? isRecording
      ? computeElapsedSecs(
          now,
          status.started_at,
          status.elapsed_secs,
          statusReceivedAt,
        )
      : status.elapsed_secs
    : 0;

  // Keep the newest segment in view as the transcript streams in.
  const scrollRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [liveSegments.length, liveAssets.length]);

  const unsupported = systemAudioSupported === false;

  const [caption, setCaption] = useState("");
  const takeScreenshot = async (target: MeetingScreenshotTarget) => {
    const ok = await onScreenshot(target, caption.trim() || null);
    if (ok) setCaption("");
  };

  return (
    <SettingsGroup
      title={t("settings.meetings.recorder.title")}
      description={t("settings.meetings.recorder.description")}
    >
      <ToggleSwitch
        checked={!unsupported && includeSystemAudio}
        onChange={onIncludeSystemAudioChange}
        disabled={unsupported || isActive || systemAudioSupported === null}
        label={t("settings.meetings.systemAudio.label")}
        description={
          unsupported
            ? t("settings.meetings.systemAudio.unsupported")
            : t("settings.meetings.systemAudio.description")
        }
        descriptionMode="inline"
        grouped
      />

      <div className="px-4 py-3 flex items-center justify-between gap-4">
        <div className="flex items-center gap-3 min-w-0">
          {isRecording && (
            <Circle
              width={12}
              height={12}
              className="shrink-0 text-red-500 animate-pulse"
              fill="currentColor"
            />
          )}
          {isFinalising && (
            <Loader2
              width={16}
              height={16}
              className="shrink-0 text-logo-primary animate-spin"
            />
          )}
          <div className="min-w-0">
            <p className="text-sm font-medium">
              {isRecording
                ? t("settings.meetings.recorder.recording")
                : isFinalising
                  ? t("settings.meetings.recorder.finalising")
                  : t("settings.meetings.recorder.idle")}
            </p>
            {isActive && status && (
              <p className="text-xs text-mid-gray flex gap-3">
                <span>
                  {status.system_audio
                    ? t("settings.meetings.recorder.withSystemAudio")
                    : t("settings.meetings.recorder.micOnly")}
                </span>
                <span>
                  {t("settings.meetings.recorder.segmentsCount", {
                    count: status.segments_transcribed,
                  })}
                </span>
              </p>
            )}
          </div>
        </div>
        <div className="flex items-center gap-3 shrink-0">
          {isActive && (
            <span className="font-mono text-lg tabular-nums">
              {formatDuration(elapsed)}
            </span>
          )}
          {isActive ? (
            <Button
              variant="danger"
              size="md"
              onClick={onStop}
              disabled={busy || isFinalising}
              className="flex items-center gap-2"
            >
              <Square width={14} height={14} fill="currentColor" />
              <span>{t("settings.meetings.recorder.stop")}</span>
            </Button>
          ) : (
            <Button
              variant="primary"
              size="md"
              onClick={onStart}
              disabled={busy || status === null}
              className="flex items-center gap-2"
            >
              <Circle width={14} height={14} fill="currentColor" />
              <span>{t("settings.meetings.recorder.start")}</span>
            </Button>
          )}
        </div>
      </div>

      {isRecording && (
        <div className="px-4 py-3 flex flex-wrap items-center gap-2">
          <Input
            type="text"
            value={caption}
            onChange={(e) => setCaption(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                takeScreenshot("screen");
              }
            }}
            placeholder={t("settings.meetings.screenshots.captionPlaceholder")}
            variant="compact"
            className="flex-1 min-w-40"
            disabled={capturing}
          />
          <Button
            variant="secondary"
            size="sm"
            onClick={() => takeScreenshot("screen")}
            disabled={capturing}
            className="flex items-center gap-1"
          >
            {capturing ? (
              <Loader2 width={14} height={14} className="animate-spin" />
            ) : (
              <Camera width={14} height={14} />
            )}
            <span>{t("settings.meetings.screenshots.takeScreen")}</span>
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => takeScreenshot("active_window")}
            disabled={capturing}
            className="flex items-center gap-1"
          >
            <AppWindow width={14} height={14} />
            <span>{t("settings.meetings.screenshots.takeWindow")}</span>
          </Button>
        </div>
      )}

      {isActive && (
        <div
          ref={scrollRef}
          className="px-4 py-3 max-h-64 overflow-y-auto flex flex-col gap-2"
        >
          {liveSegments.length === 0 && liveAssets.length === 0 ? (
            <p className="text-sm text-text/50 italic">
              {t("settings.meetings.recorder.waitingForSegments")}
            </p>
          ) : (
            <MeetingTimeline
              segments={liveSegments}
              assets={liveAssets}
              onAssetChanged={onAssetChanged}
            />
          )}
        </div>
      )}
    </SettingsGroup>
  );
};
