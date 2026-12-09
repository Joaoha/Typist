import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Check, Mic, Search, Sparkles, X } from "lucide-react";
import {
  commands,
  type MeetingAsset,
  type MeetingAttendee,
  type MeetingCaptionsStatus,
  type MeetingNote,
  type MeetingScreenshotTarget,
  type MeetingSegment,
  type MeetingSpeaker,
  type MeetingStatus,
  type MeetingSummary,
} from "@/bindings";
import { saveSpeakerName, type SpeakerRenameHandler } from "./SpeakerLabel";
import { formatDurationShort, formatMeetingWhen } from "@/utils/meetingFormat";
import { MeetingDetailView } from "./MeetingDetailView";
import { MeetingRecorder } from "./MeetingRecorder";
import { MeetingAutoRecordSettings } from "./MeetingAutoRecordSettings";
import { MeetingVoiceSettings } from "./MeetingVoiceSettings";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { Page } from "../../shell/Page";
import { sentKey, useAgentSystemStore } from "@/stores/agentSystemStore";
import {
  applySegmentSpeaker,
  applySegmentSpeakers,
  listenMeetingAsset,
  listenMeetingAssetRemoved,
  listenMeetingAssetUpdated,
  listenMeetingNote,
  listenMeetingPeople,
  listenMeetingSegment,
  listenMeetingSegmentSpeaker,
  listenMeetingStatus,
  listenMeetingCaptionsStatus,
  listenSegmentSpeakers,
  mergeAsset,
  mergeNote,
  mergeSegment,
  replaceAsset,
} from "./meetingEvents";

/** Which of the three meeting screens is showing. */
type View =
  | { kind: "list" }
  | { kind: "live" }
  | { kind: "detail"; id: number };

const LIST: View = { kind: "list" };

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
  const [view, setView] = useState<View>(LIST);
  const [liveAssets, setLiveAssets] = useState<MeetingAsset[]>([]);
  const [liveNotes, setLiveNotes] = useState<MeetingNote[]>([]);
  const [liveTitle, setLiveTitle] = useState("");
  const [liveSpeakers, setLiveSpeakers] = useState<MeetingSpeaker[]>([]);
  const [liveAttendees, setLiveAttendees] = useState<MeetingAttendee[]>([]);
  const [captionsStatus, setCaptionsStatus] =
    useState<MeetingCaptionsStatus | null>(null);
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

  // Pull what is already stored when attaching to a meeting that is already
  // running (window reopened mid-meeting, or started from the tray).
  const backfillLive = useCallback(async (meetingId: number) => {
    try {
      const result = await commands.getMeeting(meetingId);
      if (result.status === "ok" && result.data) {
        const stored = result.data.segments;
        setLiveTitle(result.data.title);
        setLiveSpeakers(result.data.speakers ?? []);
        setLiveAttendees(result.data.attendees ?? []);
        setLiveSegments((prev) => stored.reduce(mergeSegment, prev));
      }
      const assets = await commands.listMeetingAssets(meetingId);
      if (assets.status === "ok") {
        setLiveAssets((prev) => assets.data.reduce(mergeAsset, prev));
      }
      const notes = await commands.listMeetingNotes(meetingId);
      if (notes.status === "ok") {
        setLiveNotes((prev) => notes.data.reduce(mergeNote, prev));
      }
    } catch (error) {
      console.error("Failed to load the running meeting:", error);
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
        setLiveNotes([]);
        setLiveTitle("");
        setLiveSpeakers([]);
        setLiveAttendees([]);
        if (next.state !== "idle") backfillLive(next.meeting_id);
      }

      const prev = prevStateRef.current;
      prevStateRef.current = next.state;
      if ((prev === null || prev === "idle") && next.state !== "idle") {
        // A recording is running (started here, from Home, the tray, the
        // CLI or auto-record): show it.
        setView({ kind: "live" });
      }
      // A meeting just finished (stopped here, from the tray, or the CLI).
      if (prev !== null && prev !== "idle" && next.state === "idle") {
        loadMeetings();
        const finished = liveMeetingIdRef.current;
        setView((current) =>
          current.kind !== "live"
            ? current
            : finished !== null
              ? { kind: "detail", id: finished }
              : LIST,
        );
      }
    },
    [backfillLive, loadMeetings],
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
    const isOther = (meetingId: number) =>
      liveMeetingIdRef.current !== null &&
      meetingId !== liveMeetingIdRef.current;
    const unlistenStatus = listenMeetingStatus(applyStatus);
    const unlistenSegment = listenMeetingSegment((segment) => {
      if (isOther(segment.meeting_id)) return;
      liveMeetingIdRef.current = segment.meeting_id;
      setLiveSegments((prev) => mergeSegment(prev, segment));
    });
    // A voice was told apart after its segment was shown.
    const unlistenSegmentSpeaker = listenMeetingSegmentSpeaker((change) => {
      if (change.meeting_id !== liveMeetingIdRef.current) return;
      setLiveSegments((prev) => applySegmentSpeaker(prev, change));
    });
    const unlistenAsset = listenMeetingAsset((asset) => {
      if (isOther(asset.meeting_id)) return;
      setLiveAssets((prev) => mergeAsset(prev, asset));
    });
    // Titled or annotated in the screenshot editor, or deleted from it.
    const unlistenAssetUpdated = listenMeetingAssetUpdated((asset) => {
      setLiveAssets((prev) => replaceAsset(prev, asset));
    });
    const unlistenAssetRemoved = listenMeetingAssetRemoved(({ id }) => {
      setLiveAssets((prev) => prev.filter((a) => a.id !== id));
      // The list counts each meeting's screenshots.
      loadMeetings();
    });
    const unlistenNote = listenMeetingNote((note) => {
      if (isOther(note.meeting_id)) return;
      setLiveNotes((prev) => mergeNote(prev, note));
    });
    // The calendar match names the speakers (and may title the meeting)
    // a moment after the recording starts.
    const unlistenPeople = listenMeetingPeople((people) => {
      if (people.meeting_id !== liveMeetingIdRef.current) return;
      setLiveTitle(people.title);
      setLiveSpeakers(people.speakers);
      setLiveAttendees(people.attendees);
    });
    // Teams live captions name the people on the call as it goes.
    const unlistenSegmentSpeakers = listenSegmentSpeakers((changed) => {
      if (changed.meeting_id !== liveMeetingIdRef.current) return;
      setLiveSegments((prev) => applySegmentSpeakers(prev, changed));
    });
    const unlistenCaptions = listenMeetingCaptionsStatus(setCaptionsStatus);
    commands
      .getMeetingCaptionsStatus()
      .then(setCaptionsStatus)
      .catch((error) =>
        console.error("Failed to get the captions status:", error),
      );
    return () => {
      unlistenSegmentSpeakers.then((fn) => fn());
      unlistenCaptions.then((fn) => fn());
      unlistenPeople.then((fn) => fn());
      unlistenStatus.then((fn) => fn());
      unlistenSegment.then((fn) => fn());
      unlistenSegmentSpeaker.then((fn) => fn());
      unlistenAsset.then((fn) => fn());
      unlistenAssetUpdated.then((fn) => fn());
      unlistenAssetRemoved.then((fn) => fn());
      unlistenNote.then((fn) => fn());
    };
  }, [applyStatus, loadMeetings]);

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

  const handleScreenshot = async (target: MeetingScreenshotTarget) => {
    setCapturing(true);
    try {
      // The title and any caption are added afterwards, in the editor.
      const result = await commands.captureMeetingScreenshot(target, null);
      if (result.status === "ok") {
        // A region answers with nothing: the snip overlay is open, and the
        // screenshot arrives as an event once the area has been dragged.
        const taken = result.data;
        if (taken) {
          setLiveAssets((prev) => mergeAsset(prev, taken));
          toast.success(t("settings.meetings.screenshots.added"));
        }
      } else {
        toast.error(
          t("settings.meetings.screenshots.error", { error: result.error }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.screenshots.error", { error: String(error) }),
      );
    } finally {
      setCapturing(false);
    }
  };

  const handleLiveAssetChanged = (asset: MeetingAsset | null, id: number) => {
    setLiveAssets((prev) =>
      asset
        ? prev.map((a) => (a.id === id ? asset : a))
        : prev.filter((a) => a.id !== id),
    );
  };

  const handleLiveNoteChanged = (note: MeetingNote | null, id: number) => {
    setLiveNotes((prev) =>
      note
        ? prev.map((n) => (n.id === id ? note : n))
        : prev.filter((n) => n.id !== id),
    );
  };

  const handleLiveRenameSpeaker: SpeakerRenameHandler = async (
    speakerId,
    name,
    email,
  ) => {
    const people = await saveSpeakerName(speakerId, name, email, (error) =>
      t("settings.meetings.speaker.renameError", { error }),
    );
    if (!people) return false;
    if (people.meeting_id === liveMeetingIdRef.current) {
      setLiveSpeakers(people.speakers);
      setLiveAttendees(people.attendees);
    }
    return true;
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
        setView({ kind: "detail", id: result.data });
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

  // "In <project>" on meetings already sent to Agent System. Sent records
  // only hold the project id, so the names come from the project list.
  const paired = useAgentSystemStore((s) => s.status?.paired ?? false);
  const sent = useAgentSystemStore((s) => s.sent);
  const projects = useAgentSystemStore((s) => s.projects);
  useEffect(() => {
    if (!paired) return;
    const store = useAgentSystemStore.getState();
    if (!store.sentLoaded) store.loadSent();
    store.loadProjects();
  }, [paired]);
  const sentMarker = (meetingId: number): string | null => {
    if (!paired) return null;
    const item = sent[sentKey("meeting", meetingId)];
    if (!item) return null;
    const project = projects?.find((p) => p.id === item.project_id);
    return project
      ? t("meetingsPage.inProject", { project: project.name })
      : t("meetingsPage.sent");
  };

  const isActive = status !== null && status.state !== "idle";

  if (view.kind === "live" && status && isActive) {
    return (
      <MeetingRecorder
        status={status}
        statusReceivedAt={statusReceivedAt}
        title={liveTitle}
        segments={liveSegments}
        speakers={liveSpeakers}
        attendees={liveAttendees}
        onRenameSpeaker={handleLiveRenameSpeaker}
        captionsHint={
          captionsStatus?.show_hint === true &&
          captionsStatus.meeting_id === status.meeting_id
        }
        assets={liveAssets}
        notes={liveNotes}
        busy={busy}
        capturing={capturing}
        onStop={handleStop}
        onScreenshot={handleScreenshot}
        onAssetChanged={handleLiveAssetChanged}
        onNoteAdded={(note) => setLiveNotes((prev) => mergeNote(prev, note))}
        onNoteChanged={handleLiveNoteChanged}
        onBack={() => setView(LIST)}
      />
    );
  }

  if (view.kind === "detail") {
    return (
      <MeetingDetailView
        key={view.id}
        meetingId={view.id}
        onBack={() => setView(LIST)}
        onChanged={loadMeetings}
      />
    );
  }

  let listContent: React.ReactNode;
  if (loadingList) {
    listContent = (
      <div className="py-6 text-muted">
        {t("settings.meetings.list.loading")}
      </div>
    );
  } else if (searchResults !== null && searchResults.length === 0) {
    listContent = (
      <div className="py-6 text-muted">
        {t("settings.meetings.search.noResults", {
          query: searchQuery.trim(),
        })}
      </div>
    );
  } else if (meetings.length === 0) {
    listContent = (
      <div className="py-6 text-muted">{t("settings.meetings.list.empty")}</div>
    );
  } else {
    listContent = (
      <div>
        {shownMeetings.map((m) => {
          const marker = sentMarker(m.id);
          return (
            <button
              key={m.id}
              type="button"
              data-testid="meeting-row"
              onClick={() => setView({ kind: "detail", id: m.id })}
              className="ty-row-hover -mx-3 flex w-[calc(100%+1.5rem)] cursor-pointer items-center justify-between gap-6 px-3 py-4 text-start"
            >
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <span className="truncate font-semibold">
                    {m.title.trim() || t("settings.meetings.untitled")}
                  </span>
                  {m.has_summary && (
                    <Sparkles
                      width={12}
                      height={12}
                      className="shrink-0 text-accent-ink"
                      aria-label={t("settings.meetings.list.hasSummary")}
                    />
                  )}
                </div>
                <div
                  data-testid="meeting-row-meta"
                  className="mt-0.5 truncate text-[13px] text-muted"
                >
                  {[
                    formatMeetingWhen(m.started_at, i18n.language),
                    formatDurationShort(m.duration_secs, i18n.language),
                    t("meetingsPage.noteCount", { count: m.note_count }),
                    t("meetingsPage.screenshotCount", {
                      count: m.screenshot_count,
                    }),
                  ].join(" · ")}
                </div>
                {/* While searching, the excerpt shows why a meeting matched. */}
                {searchResults !== null && m.preview.trim() && (
                  <div className="mt-0.5 truncate text-[13px] text-muted">
                    {m.preview}
                  </div>
                )}
              </div>
              {marker && (
                <span className="flex shrink-0 items-center gap-1.5 text-[13px] text-muted">
                  <Check size={14} className="text-accent-ink" />
                  {marker}
                </span>
              )}
            </button>
          );
        })}
      </div>
    );
  }

  const unsupported = systemAudioSupported === false;

  return (
    <Page
      title={t("sidebar.meetings")}
      sub={t("meetingsPage.subtitle")}
      actions={
        <>
          <div className="relative w-56">
            <Search
              width={14}
              height={14}
              className="absolute start-3 top-1/2 -translate-y-1/2 text-muted pointer-events-none"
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
              title={t("settings.meetings.search.placeholder")}
              className="w-full ps-8 pe-8 [&::-webkit-search-cancel-button]:hidden"
            />
            {searchQuery && (
              <button
                type="button"
                onClick={() => setSearchQuery("")}
                title={t("settings.meetings.search.clear")}
                aria-label={t("settings.meetings.search.clear")}
                className="absolute end-2.5 top-1/2 -translate-y-1/2 text-muted hover:text-ink cursor-pointer"
              >
                <X width={14} height={14} />
              </button>
            )}
          </div>
          {isActive ? (
            // A recording is already running: the way back to it.
            <Button
              variant="secondary"
              data-testid="meetings-return-to-live"
              onClick={() => setView({ kind: "live" })}
            >
              <span className="ty-rec-dot" aria-hidden="true" />
              {t("settings.meetings.recorder.recording")}
            </Button>
          ) : (
            <Button
              variant="primary"
              data-testid="meetings-record"
              onClick={handleStart}
              disabled={busy || status === null}
            >
              <Mic width={15} height={15} />
              {t("home.recordMeeting")}
            </Button>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-9">
        <section>{listContent}</section>

        <SettingsGroup title={t("settings.meetings.recorder.title")}>
          <ToggleSwitch
            checked={!unsupported && includeSystemAudio}
            onChange={setIncludeSystemAudio}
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
        </SettingsGroup>

        <MeetingAutoRecordSettings />

        <MeetingVoiceSettings />
      </div>
    </Page>
  );
};
