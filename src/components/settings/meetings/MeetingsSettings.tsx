import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ChevronRight, Sparkles } from "lucide-react";
import {
  commands,
  type MeetingSegment,
  type MeetingStatus,
  type MeetingSummary,
} from "@/bindings";
import { formatDateTime } from "@/utils/dateFormat";
import { formatDuration } from "@/utils/meetingFormat";
import { MeetingDetailView } from "./MeetingDetailView";
import { MeetingRecorder } from "./MeetingRecorder";
import {
  listenMeetingSegment,
  listenMeetingStatus,
  mergeSegment,
} from "./meetingEvents";

export const MeetingsSettings: React.FC = () => {
  const { t, i18n } = useTranslation();

  const [status, setStatusState] = useState<MeetingStatus | null>(null);
  const [statusReceivedAt, setStatusReceivedAt] = useState(() => Date.now());
  const [systemAudioSupported, setSystemAudioSupported] = useState<
    boolean | null
  >(null);
  const [includeSystemAudio, setIncludeSystemAudio] = useState(true);
  const [liveSegments, setLiveSegments] = useState<MeetingSegment[]>([]);
  const [busy, setBusy] = useState(false);
  const [meetings, setMeetings] = useState<MeetingSummary[]>([]);
  const [loadingList, setLoadingList] = useState(true);
  const [selectedId, setSelectedId] = useState<number | null>(null);

  // The meeting whose segments are shown live; segments for any other id
  // (e.g. a late tail from a previous meeting) are ignored.
  const liveMeetingIdRef = useRef<number | null>(null);
  const prevStateRef = useRef<MeetingStatus["state"] | null>(null);

  const loadMeetings = useCallback(async () => {
    try {
      const result = await commands.listMeetings();
      if (result.status === "ok") {
        setMeetings(result.data);
      } else {
        console.error("Failed to list meetings:", result.error);
      }
    } catch (error) {
      console.error("Failed to list meetings:", error);
    } finally {
      setLoadingList(false);
    }
  }, []);

  // Pull already-stored segments when attaching to a meeting that is already
  // running (window reopened mid-meeting, or started from the tray).
  const backfillSegments = useCallback(async (meetingId: number) => {
    try {
      const result = await commands.getMeeting(meetingId);
      if (result.status === "ok" && result.data) {
        const stored = result.data.segments;
        setLiveSegments((prev) => stored.reduce(mergeSegment, prev));
      }
    } catch (error) {
      console.error("Failed to load meeting segments:", error);
    }
  }, []);

  const applyStatus = useCallback(
    (next: MeetingStatus) => {
      setStatusState(next);
      setStatusReceivedAt(Date.now());

      if (
        next.meeting_id !== null &&
        next.meeting_id !== liveMeetingIdRef.current
      ) {
        liveMeetingIdRef.current = next.meeting_id;
        setLiveSegments([]);
        if (next.state !== "idle") backfillSegments(next.meeting_id);
      }

      const prev = prevStateRef.current;
      prevStateRef.current = next.state;
      // A meeting just finished (stopped here, from the tray, or the CLI).
      if (prev !== null && prev !== "idle" && next.state === "idle") {
        loadMeetings();
      }
    },
    [backfillSegments, loadMeetings],
  );

  useEffect(() => {
    let cancelled = false;
    commands
      .getMeetingStatus()
      .then((s) => {
        if (!cancelled) applyStatus(s);
      })
      .catch((error) => console.error("Failed to get meeting status:", error));
    commands
      .isSystemAudioCaptureSupported()
      .then((supported) => {
        if (!cancelled) setSystemAudioSupported(supported);
      })
      .catch((error) => {
        console.error("Failed to query system audio support:", error);
        if (!cancelled) setSystemAudioSupported(false);
      });
    loadMeetings();
    return () => {
      cancelled = true;
    };
  }, [applyStatus, loadMeetings]);

  useEffect(() => {
    const unlistenStatus = listenMeetingStatus(applyStatus);
    const unlistenSegment = listenMeetingSegment((segment) => {
      if (
        liveMeetingIdRef.current !== null &&
        segment.meeting_id !== liveMeetingIdRef.current
      ) {
        return;
      }
      liveMeetingIdRef.current = segment.meeting_id;
      setLiveSegments((prev) => mergeSegment(prev, segment));
    });
    return () => {
      unlistenStatus.then((fn) => fn());
      unlistenSegment.then((fn) => fn());
    };
  }, [applyStatus]);

  const handleStart = async () => {
    setBusy(true);
    try {
      const result = await commands.startMeeting(
        systemAudioSupported === true && includeSystemAudio,
      );
      if (result.status === "error") {
        toast.error(
          t("settings.meetings.recorder.startError", { error: result.error }),
        );
      } else {
        // The status event normally arrives first; poll in case it doesn't.
        applyStatus(await commands.getMeetingStatus());
      }
    } catch (error) {
      console.error("Failed to start meeting:", error);
      toast.error(
        t("settings.meetings.recorder.startError", { error: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async () => {
    setBusy(true);
    try {
      const result = await commands.stopMeeting();
      if (result.status === "error") {
        toast.error(
          t("settings.meetings.recorder.stopError", { error: result.error }),
        );
      } else {
        applyStatus(await commands.getMeetingStatus());
        await loadMeetings();
        setSelectedId(result.data);
      }
    } catch (error) {
      console.error("Failed to stop meeting:", error);
      toast.error(
        t("settings.meetings.recorder.stopError", { error: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  };

  let listContent: React.ReactNode;
  if (loadingList) {
    listContent = (
      <div className="px-4 py-3 text-center text-text/60">
        {t("settings.meetings.list.loading")}
      </div>
    );
  } else if (meetings.length === 0) {
    listContent = (
      <div className="px-4 py-3 text-center text-text/60">
        {t("settings.meetings.list.empty")}
      </div>
    );
  } else {
    listContent = (
      <div className="divide-y divide-mid-gray/20">
        {meetings.map((m) => (
          <button
            key={m.id}
            onClick={() => setSelectedId(m.id)}
            className="w-full px-4 py-3 flex items-center gap-3 text-start hover:bg-mid-gray/10 transition-colors cursor-pointer"
          >
            <div className="flex-1 min-w-0 flex flex-col gap-1">
              <div className="flex items-center gap-2">
                <p className="text-sm font-medium truncate">
                  {m.title.trim() || t("settings.meetings.untitled")}
                </p>
                {m.has_summary && (
                  <Sparkles
                    width={12}
                    height={12}
                    className="shrink-0 text-logo-primary"
                    aria-label={t("settings.meetings.list.hasSummary")}
                  />
                )}
              </div>
              <p className="text-xs text-mid-gray flex gap-3">
                <span>
                  {formatDateTime(String(m.started_at), i18n.language)}
                </span>
                <span className="tabular-nums">
                  {formatDuration(m.duration_secs)}
                </span>
              </p>
              {m.preview.trim() && (
                <p className="text-xs text-text/70 truncate">{m.preview}</p>
              )}
            </div>
            <ChevronRight
              width={16}
              height={16}
              className="shrink-0 text-mid-gray"
            />
          </button>
        ))}
      </div>
    );
  }

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <MeetingRecorder
        status={status}
        statusReceivedAt={statusReceivedAt}
        systemAudioSupported={systemAudioSupported}
        includeSystemAudio={includeSystemAudio}
        onIncludeSystemAudioChange={setIncludeSystemAudio}
        liveSegments={liveSegments}
        busy={busy}
        onStart={handleStart}
        onStop={handleStop}
      />

      {selectedId !== null ? (
        <MeetingDetailView
          key={selectedId}
          meetingId={selectedId}
          onBack={() => setSelectedId(null)}
          onChanged={loadMeetings}
        />
      ) : (
        <div className="space-y-2">
          <div className="px-4">
            <h2 className="text-xs font-medium text-mid-gray uppercase tracking-wide">
              {t("settings.meetings.list.title")}
            </h2>
          </div>
          <div className="bg-background border border-mid-gray/20 rounded-lg overflow-visible">
            {listContent}
          </div>
        </div>
      )}
    </div>
  );
};
