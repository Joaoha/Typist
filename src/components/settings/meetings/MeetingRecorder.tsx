import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Circle, Loader2, Square } from "lucide-react";
import type { MeetingSegment, MeetingStatus } from "@/bindings";
import {
  computeElapsedSecs,
  formatDuration,
  formatOffsetMs,
} from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";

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
  }, [liveSegments.length]);

  const unsupported = systemAudioSupported === false;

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

      {isActive && (
        <div
          ref={scrollRef}
          className="px-4 py-3 max-h-64 overflow-y-auto flex flex-col gap-2"
        >
          {liveSegments.length === 0 ? (
            <p className="text-sm text-text/50 italic">
              {t("settings.meetings.recorder.waitingForSegments")}
            </p>
          ) : (
            liveSegments.map((seg) => (
              <div key={seg.start_ms} className="flex gap-3 text-sm">
                <span className="font-mono text-xs text-mid-gray pt-0.5 shrink-0 tabular-nums">
                  {formatOffsetMs(seg.start_ms)}
                </span>
                <p className="text-text/90 select-text whitespace-pre-wrap break-words">
                  {seg.text}
                </p>
              </div>
            ))
          )}
        </div>
      )}
    </SettingsGroup>
  );
};
