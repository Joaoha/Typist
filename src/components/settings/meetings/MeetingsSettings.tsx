import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ChevronRight, Search, Sparkles, X } from "lucide-react";
import {
  commands,
  type MeetingAsset,
  type MeetingScreenshotTarget,
  type MeetingSegment,
  type MeetingStatus,
  type MeetingSummary,
} from "@/bindings";
import { formatDateTime } from "@/utils/dateFormat";
import { formatDuration } from "@/utils/meetingFormat";
import { MeetingDetailView } from "./MeetingDetailView";
import { MeetingRecorder } from "./MeetingRecorder";
import { MeetingAutoRecordSettings } from "./MeetingAutoRecordSettings";
import { Input } from "../../ui/Input";
import {
  listenMeetingAsset,
  listenMeetingSegment,
  listenMeetingStatus,
  mergeAsset,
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
  const [liveAssets, setLiveAssets] = useState<MeetingAsset[]>([]);
  const [capturing, setCapturing] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<MeetingSummary[] | null>(
    null,
  );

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
      const assets = await commands.listMeetingAssets(meetingId);
      if (assets.status === "ok") {
        setLiveAssets((prev) => assets.data.reduce(mergeAsset, prev));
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
        setLiveAssets([]);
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
    const unlistenAsset = listenMeetingAsset((asset) => {
      if (
        liveMeetingIdRef.current !== null &&
        asset.meeting_id !== liveMeetingIdRef.current
      ) {
        return;
      }
      setLiveAssets((prev) => mergeAsset(prev, asset));
    });
    return () => {
      unlistenStatus.then((fn) => fn());
      unlistenSegment.then((fn) => fn());
      unlistenAsset.then((fn) => fn());
    };
  }, [applyStatus]);

  // Search runs shortly after typing stops; a blank query shows every meeting.
  useEffect(() => {
    const query = searchQuery.trim();
    if (!query) {
      setSearchResults(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const result = await commands.searchMeetings(query);
        if (cancelled) return;
        if (result.status === "ok") {
          setSearchResults(result.data);
        } else {
          toast.error(
            t("settings.meetings.search.error", { error: result.error }),
          );
        }
      } catch (error) {
        if (!cancelled) {
          toast.error(
            t("settings.meetings.search.error", { error: String(error) }),
          );
        }
      }
    }, 250);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [searchQuery, meetings, t]);

  const handleScreenshot = async (
    target: MeetingScreenshotTarget,
    caption: string | null,
  ): Promise<boolean> => {
    setCapturing(true);
    try {
      const result = await commands.captureMeetingScreenshot(target, caption);
      if (result.status === "ok") {
        setLiveAssets((prev) => mergeAsset(prev, result.data));
        toast.success(t("settings.meetings.screenshots.added"));
        return true;
      }
      toast.error(
        t("settings.meetings.screenshots.error", { error: result.error }),
      );
    } catch (error) {
      toast.error(
        t("settings.meetings.screenshots.error", { error: String(error) }),
      );
    } finally {
      setCapturing(false);
    }
    return false;
  };

  const handleLiveAssetChanged = (asset: MeetingAsset | null, id: number) => {
    setLiveAssets((prev) =>
      asset
        ? prev.map((a) => (a.id === id ? asset : a))
        : prev.filter((a) => a.id !== id),
    );
  };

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

  const shownMeetings = searchResults ?? meetings;

  let listContent: React.ReactNode;
  if (loadingList) {
    listContent = (
      <div className="px-4 py-3 text-center text-text/60">
        {t("settings.meetings.list.loading")}
      </div>
    );
  } else if (searchResults !== null && searchResults.length === 0) {
    listContent = (
      <div className="px-4 py-3 text-center text-text/60">
        {t("settings.meetings.search.noResults", {
          query: searchQuery.trim(),
        })}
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
        {shownMeetings.map((m) => (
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
        liveAssets={liveAssets}
        onAssetChanged={handleLiveAssetChanged}
        capturing={capturing}
        onScreenshot={handleScreenshot}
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
          <div className="relative">
            <Search
              width={14}
              height={14}
              className="absolute start-3 top-1/2 -translate-y-1/2 text-mid-gray pointer-events-none"
            />
            <Input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setSearchQuery("");
              }}
              placeholder={t("settings.meetings.search.placeholder")}
              aria-label={t("settings.meetings.search.placeholder")}
              className="w-full ps-8 pe-8"
            />
            {searchQuery && (
              <button
                type="button"
                onClick={() => setSearchQuery("")}
                title={t("settings.meetings.search.clear")}
                className="absolute end-2 top-1/2 -translate-y-1/2 text-mid-gray hover:text-text cursor-pointer"
              >
                <X width={14} height={14} />
              </button>
            )}
          </div>
          <div className="bg-background border border-mid-gray/20 rounded-lg overflow-visible">
            {listContent}
          </div>
        </div>
      )}

      <MeetingAutoRecordSettings />
    </div>
  );
};
