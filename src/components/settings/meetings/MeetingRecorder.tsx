import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AppWindow,
  Captions,
  Crop,
  Loader2,
  Monitor,
  Square,
} from "lucide-react";
import type {
  MeetingAsset,
  MeetingAttendee,
  MeetingNote,
  MeetingScreenshotTarget,
  MeetingSegment,
  MeetingSpeaker,
  MeetingStatus,
} from "@/bindings";
import { computeElapsedSecs, formatDuration } from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { Page } from "../../shell/Page";
import { AddNoteInput, type NoteChangeHandler } from "./MeetingNotes";
import { MeetingTimeline } from "./MeetingScreenshots";
import { MeetingViewBar } from "./MeetingViewBar";
import {
  MeetingAttendeesLine,
  type SpeakerRenameHandler,
} from "./SpeakerLabel";

interface MeetingRecorderProps {
  /** The running (or finalising) meeting. */
  status: MeetingStatus;
  statusReceivedAt: number;
  title: string;
  segments: MeetingSegment[];
  speakers: MeetingSpeaker[];
  attendees: MeetingAttendee[];
  onRenameSpeaker: SpeakerRenameHandler;
  /** Teams is in a call but shows no live captions to name speakers by. */
  captionsHint?: boolean;
  assets: MeetingAsset[];
  notes: MeetingNote[];
  busy: boolean;
  capturing: boolean;
  onStop: () => void;
  onScreenshot: (target: MeetingScreenshotTarget) => void;
  onAssetChanged: (asset: MeetingAsset | null, id: number) => void;
  onNoteAdded: (note: MeetingNote) => void;
  onNoteChanged: NoteChangeHandler;
  onBack: () => void;
}

/**
 * The live recording page: what is being said on the left, and on the right
 * the user's own notes and screenshots, each stamped with the time it was
 * made. Stopping saves the meeting.
 */
export const MeetingRecorder: React.FC<MeetingRecorderProps> = ({
  status,
  statusReceivedAt,
  title,
  segments,
  speakers,
  attendees,
  onRenameSpeaker,
  captionsHint = false,
  assets,
  notes,
  busy,
  capturing,
  onStop,
  onScreenshot,
  onAssetChanged,
  onNoteAdded,
  onNoteChanged,
  onBack,
}) => {
  const { t } = useTranslation();
  const isRecording = status.state === "recording";
  const meetingId = status.meeting_id;

  // Tick once a second while recording so the elapsed clock stays live.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!isRecording) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [isRecording]);

  const elapsed = isRecording
    ? computeElapsedSecs(
        now,
        status.started_at,
        status.elapsed_secs,
        statusReceivedAt,
      )
    : status.elapsed_secs;

  // Keep the newest segment in view as the transcript streams in, unless
  // the reader has scrolled back to look at something earlier.
  const scrollRef = useRef<HTMLDivElement>(null);
  const followRef = useRef(true);
  useEffect(() => {
    const el = scrollRef.current;
    if (el && followRef.current) el.scrollTop = el.scrollHeight;
  }, [segments.length]);

  return (
    <Page
      title={title.trim() || t("settings.meetings.untitled")}
      sub={
        <span
          data-testid="live-status"
          className="flex min-w-0 items-center gap-2"
        >
          {isRecording ? (
            <span className="ty-rec-dot" aria-hidden="true" />
          ) : (
            <Loader2 width={14} height={14} className="shrink-0 animate-spin" />
          )}
          <span className="truncate">
            {isRecording
              ? t("meetingsPage.live.recording")
              : t("settings.meetings.recorder.finalising")}
            {" · "}
            <span className="tabular-nums">{formatDuration(elapsed)}</span>
            {" · "}
            {status.system_audio
              ? t("settings.meetings.recorder.withSystemAudio")
              : t("settings.meetings.recorder.micOnly")}
          </span>
          <MeetingAttendeesLine attendees={attendees} />
        </span>
      }
      actions={
        <>
          <Button
            variant="ghost"
            data-testid="live-capture-window"
            onClick={() => onScreenshot("active_window")}
            disabled={!isRecording || capturing}
            title={t("settings.meetings.screenshots.takeWindow")}
            aria-label={t("settings.meetings.screenshots.takeWindow")}
            className="px-2.5 text-muted"
          >
            <AppWindow width={15} height={15} />
          </Button>
          <Button
            variant="ghost"
            data-testid="live-capture-screen"
            onClick={() => onScreenshot("screen")}
            disabled={!isRecording || capturing}
            title={t("settings.meetings.screenshots.takeScreen")}
            aria-label={t("settings.meetings.screenshots.takeScreen")}
            className="px-2.5 text-muted"
          >
            <Monitor width={15} height={15} />
          </Button>
          <Button
            variant="secondary"
            data-testid="live-screenshot"
            onClick={() => onScreenshot("region")}
            disabled={!isRecording || capturing}
            title={t("settings.meetings.screenshots.takeRegion")}
          >
            {capturing ? (
              <Loader2 width={15} height={15} className="animate-spin" />
            ) : (
              <Crop width={15} height={15} />
            )}
            {t("settings.meetings.screenshots.take")}
          </Button>
          <Button
            variant="primary"
            data-testid="live-stop"
            onClick={onStop}
            disabled={busy || !isRecording}
          >
            <Square width={13} height={13} fill="currentColor" />
            {t("meetingsPage.live.stopAndSave")}
          </Button>
        </>
      }
    >
      <MeetingViewBar onBack={onBack}>
        <span className="truncate text-[13px]">
          {t("settings.meetings.recorder.segmentsCount", {
            count: status.segments_transcribed,
          })}
        </span>
      </MeetingViewBar>
      <div className="grid grid-cols-1 gap-x-12 gap-y-9 min-[880px]:grid-cols-[minmax(0,1fr)_340px]">
        <section className="min-w-0">
          <h2 className="ty-eyebrow mb-1">
            {t("meetingsPage.live.transcript")}
          </h2>
          {captionsHint && (
            <p
              data-testid="captions-hint"
              className="mb-2 flex items-center gap-1.5 text-[12.5px] text-muted"
            >
              <Captions size={14} aria-hidden="true" className="shrink-0" />
              {t("settings.meetings.recorder.captionsHint")}
            </p>
          )}
          <div
            ref={scrollRef}
            data-testid="live-transcript"
            onScroll={(e) => {
              const el = e.currentTarget;
              followRef.current =
                el.scrollHeight - el.scrollTop - el.clientHeight < 48;
            }}
            className="max-h-[calc(100vh-18rem)] min-h-24 overflow-y-auto"
          >
            {segments.some((s) => s.text.trim().length > 0) ? (
              <MeetingTimeline
                segments={segments}
                assets={[]}
                speakers={speakers}
                attendees={attendees}
                onRenameSpeaker={onRenameSpeaker}
              />
            ) : (
              <p className="py-3 text-muted">
                {t("settings.meetings.recorder.waitingForSegments")}
              </p>
            )}
          </div>
        </section>
        <section className="min-w-0">
          <h2 className="ty-eyebrow mb-3">
            {t("meetingsPage.live.yourNotes")}
          </h2>
          {meetingId !== null && (
            <AddNoteInput
              meetingId={meetingId}
              onAdded={onNoteAdded}
              placeholder={t("meetingsPage.live.notePlaceholder")}
              disabled={!isRecording}
            />
          )}
          <p className="mt-2 mb-2 text-[12.5px] text-muted">
            {t("meetingsPage.live.noteHint")}
          </p>
          <MeetingTimeline
            segments={[]}
            assets={assets}
            notes={notes}
            onAssetChanged={onAssetChanged}
            onNoteChanged={onNoteChanged}
          />
        </section>
      </div>
    </Page>
  );
};
