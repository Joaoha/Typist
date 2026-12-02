import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { open } from "@tauri-apps/plugin-dialog";
import { confirm } from "@/hooks/useConfirm";
import { toast } from "sonner";
import {
  AlertTriangle,
  Check,
  Copy,
  Download,
  ExternalLink,
  Loader2,
  Send,
  Sparkles,
  SquarePen,
  Trash2,
  X,
} from "lucide-react";
import {
  commands,
  type MeetingAsset,
  type MeetingDetail,
  type MeetingNote,
  type MeetingPeople,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import {
  buildTranscriptText,
  formatDurationShort,
  formatMeetingWhen,
} from "@/utils/meetingFormat";
import {
  findSegmentSpeaker,
  segmentSpeakerKey,
  speakerName,
  TIMELINE_FILTERS,
  type TimelineFilter,
} from "@/utils/meetingTimeline";
import { Alert } from "../../ui/Alert";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { Page } from "../../shell/Page";
import {
  listenMeetingAsset,
  listenMeetingAssetRemoved,
  listenMeetingAssetUpdated,
  listenMeetingNote,
  listenMeetingPeople,
  listenMeetingSegment,
  mergeAsset,
  mergeNote,
  mergeSegment,
  replaceAsset,
} from "./meetingEvents";
import { AddNoteInput, type NoteChangeHandler } from "./MeetingNotes";
import { MeetingTimeline } from "./MeetingScreenshots";
import {
  MeetingAttendeesLine,
  saveSpeakerName,
  type SpeakerRenameHandler,
} from "./SpeakerLabel";
import { MeetingViewBar } from "./MeetingViewBar";
import { SendMeetingDialog } from "../../agent-system/SendMeetingDialog";
import {
  isOpenableUrl,
  openExternalUrl,
  sentOutcomeText,
  serverDisplayName,
} from "../../agent-system/agentSystemUtils";
import { useSendTarget } from "../../agent-system/useSendTarget";

interface MeetingDetailViewProps {
  meetingId: number;
  onBack: () => void;
  onChanged: () => void;
}

/** A meeting with its people as the backend now reports them. */
const applyPeople = (
  meeting: MeetingDetail,
  people: MeetingPeople,
): MeetingDetail => ({
  ...meeting,
  title: people.title,
  calendar_event_title: people.calendar_event_title,
  speakers: people.speakers,
  attendees: people.attendees,
});

const FILTER_LABELS: Record<TimelineFilter, string> = {
  all: "meetingsPage.timeline.all",
  transcript: "meetingsPage.timeline.transcript",
  mine: "meetingsPage.timeline.mine",
};

/**
 * One saved meeting: its summary, then a single timeline of what was said,
 * the user's notes and their screenshots in the order they happened.
 */
export const MeetingDetailView: React.FC<MeetingDetailViewProps> = ({
  meetingId,
  onBack,
  onChanged,
}) => {
  const { t, i18n } = useTranslation();
  const { getSetting } = useSettings();
  const postProcessEnabled = getSetting("post_process_enabled") ?? false;

  const [meeting, setMeeting] = useState<MeetingDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [notFound, setNotFound] = useState(false);
  const [copied, setCopied] = useState(false);
  const [summarising, setSummarising] = useState(false);
  const [summaryError, setSummaryError] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const [savingTitle, setSavingTitle] = useState(false);
  const [assets, setAssets] = useState<MeetingAsset[]>([]);
  const [notes, setNotes] = useState<MeetingNote[]>([]);
  const [exporting, setExporting] = useState(false);
  const [filter, setFilter] = useState<TimelineFilter>("all");
  const [sendOpen, setSendOpen] = useState(false);

  const target = useSendTarget("meeting", meetingId);
  const host = serverDisplayName(t, target.status);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const result = await commands.getMeeting(meetingId);
      if (result.status === "ok") {
        setMeeting(result.data);
        setNotFound(result.data === null);
      } else {
        toast.error(
          t("settings.meetings.detail.loadError", { error: result.error }),
        );
      }
    } catch (error) {
      console.error("Failed to load meeting:", error);
      toast.error(
        t("settings.meetings.detail.loadError", { error: String(error) }),
      );
    } finally {
      setLoading(false);
    }
  }, [meetingId, t]);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    let cancelled = false;
    commands
      .listMeetingAssets(meetingId)
      .then((result) => {
        if (cancelled) return;
        if (result.status === "ok") setAssets(result.data);
        else console.error("Failed to load meeting screenshots:", result.error);
      })
      .catch((error) =>
        console.error("Failed to load meeting screenshots:", error),
      );
    const unlisten = listenMeetingAsset((asset) => {
      if (asset.meeting_id === meetingId) {
        setAssets((prev) => mergeAsset(prev, asset));
      }
    });
    // Titled or annotated in the screenshot editor, or deleted from it.
    const unlistenUpdated = listenMeetingAssetUpdated((asset) => {
      if (asset.meeting_id === meetingId) {
        setAssets((prev) => replaceAsset(prev, asset));
      }
    });
    const unlistenRemoved = listenMeetingAssetRemoved((removed) => {
      if (removed.meeting_id !== meetingId) return;
      setAssets((prev) => prev.filter((a) => a.id !== removed.id));
      onChanged();
    });
    return () => {
      cancelled = true;
      unlisten.then((fn) => fn());
      unlistenUpdated.then((fn) => fn());
      unlistenRemoved.then((fn) => fn());
    };
  }, [meetingId, onChanged]);

  useEffect(() => {
    let cancelled = false;
    commands
      .listMeetingNotes(meetingId)
      .then((result) => {
        if (cancelled) return;
        if (result.status === "ok") {
          setNotes((prev) => result.data.reduce(mergeNote, prev));
        } else {
          console.error("Failed to load meeting notes:", result.error);
        }
      })
      .catch((error) => console.error("Failed to load meeting notes:", error));
    const unlisten = listenMeetingNote((note) => {
      if (note.meeting_id === meetingId) {
        setNotes((prev) => mergeNote(prev, note));
      }
    });
    return () => {
      cancelled = true;
      unlisten.then((fn) => fn());
    };
  }, [meetingId]);

  const handleAssetChanged = useCallback(
    (asset: MeetingAsset | null, id: number) => {
      setAssets((prev) =>
        asset
          ? prev.map((a) => (a.id === id ? asset : a))
          : prev.filter((a) => a.id !== id),
      );
      // The list shows how many screenshots a meeting has.
      if (!asset) onChanged();
    },
    [onChanged],
  );

  const handleNoteChanged = useCallback<NoteChangeHandler>(
    (note, id) => {
      setNotes((prev) =>
        note
          ? prev.map((n) => (n.id === id ? note : n))
          : prev.filter((n) => n.id !== id),
      );
      if (!note) onChanged();
    },
    [onChanged],
  );

  const handleNoteAdded = useCallback(
    (note: MeetingNote) => {
      setNotes((prev) => mergeNote(prev, note));
      onChanged();
    },
    [onChanged],
  );

  const handleExport = async () => {
    if (!meeting) return;
    let dir: string | null = null;
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: t("settings.meetings.export.chooseFolder"),
      });
      dir = typeof picked === "string" ? picked : null;
    } catch (error) {
      console.error("Failed to open the folder picker:", error);
    }
    if (!dir) return;
    setExporting(true);
    try {
      const result = await commands.exportMeetingMarkdown(meeting.id, dir);
      if (result.status === "ok") {
        toast.success(
          t("settings.meetings.export.done", { path: result.data }),
        );
      } else {
        toast.error(
          t("settings.meetings.export.error", { error: result.error }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.export.error", { error: String(error) }),
      );
    } finally {
      setExporting(false);
    }
  };

  // A just-stopped meeting may still be finalising: pick up trailing segments.
  useEffect(() => {
    const unlisten = listenMeetingSegment((segment) => {
      if (segment.meeting_id !== meetingId) return;
      setMeeting((prev) =>
        prev
          ? { ...prev, segments: mergeSegment(prev.segments, segment) }
          : prev,
      );
    });
    // Speakers named by the calendar match (it can finish after the stop)
    // or renamed in another window.
    const unlistenPeople = listenMeetingPeople((people) => {
      if (people.meeting_id !== meetingId) return;
      setMeeting((prev) => (prev ? applyPeople(prev, people) : prev));
    });
    return () => {
      unlisten.then((fn) => fn());
      unlistenPeople.then((fn) => fn());
    };
  }, [meetingId]);

  const handleRenameSpeaker = useCallback<SpeakerRenameHandler>(
    async (speakerId, name, email) => {
      const people = await saveSpeakerName(speakerId, name, email, (error) =>
        t("settings.meetings.speaker.renameError", { error }),
      );
      if (!people) return false;
      setMeeting((prev) => (prev ? applyPeople(prev, people) : prev));
      return true;
    },
    [t],
  );

  const displayTitle = (m: MeetingDetail) =>
    m.title.trim() || t("settings.meetings.untitled");

  const handleCopy = async () => {
    if (!meeting) return;
    const labels = {
      you: t("settings.meetings.speaker.you"),
      others: t("settings.meetings.speaker.others"),
      numbered: (n: string) => t("settings.meetings.speaker.numbered", { n }),
    };
    try {
      await navigator.clipboard.writeText(
        buildTranscriptText(meeting.segments, (_, segment) => {
          const key = segmentSpeakerKey(segment, meeting.speakers);
          if (key === null) return null;
          const speaker = findSegmentSpeaker(segment, meeting.speakers);
          return speakerName(key, speaker, labels);
        }),
      );
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch (error) {
      console.error("Failed to copy transcript:", error);
      toast.error(t("settings.meetings.detail.copyError"));
    }
  };

  const handleSummarise = async () => {
    if (!meeting) return;
    setSummarising(true);
    setSummaryError(null);
    try {
      const result = await commands.summariseMeeting(meeting.id);
      if (result.status === "ok") {
        setMeeting((prev) => (prev ? { ...prev, summary: result.data } : prev));
        onChanged();
      } else {
        setSummaryError(result.error);
      }
    } catch (error) {
      console.error("Failed to summarise meeting:", error);
      setSummaryError(String(error));
    } finally {
      setSummarising(false);
    }
  };

  const startRename = () => {
    if (!meeting) return;
    setTitleDraft(meeting.title);
    setEditingTitle(true);
  };

  const saveRename = async () => {
    if (!meeting) return;
    const title = titleDraft.trim();
    if (!title || title === meeting.title) {
      setEditingTitle(false);
      return;
    }
    setSavingTitle(true);
    try {
      const result = await commands.renameMeeting(meeting.id, title);
      if (result.status === "ok") {
        setMeeting((prev) => (prev ? { ...prev, title } : prev));
        setEditingTitle(false);
        onChanged();
      } else {
        toast.error(
          t("settings.meetings.detail.renameError", { error: result.error }),
        );
      }
    } catch (error) {
      console.error("Failed to rename meeting:", error);
      toast.error(
        t("settings.meetings.detail.renameError", { error: String(error) }),
      );
    } finally {
      setSavingTitle(false);
    }
  };

  const handleDelete = async () => {
    if (!meeting) return;
    const confirmed = await confirm({
      title: t("settings.meetings.detail.deleteTitle"),
      message: t("settings.meetings.detail.deleteConfirm", {
        title: displayTitle(meeting),
      }),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    try {
      const result = await commands.deleteMeeting(meeting.id);
      if (result.status === "ok") {
        onChanged();
        onBack();
      } else {
        toast.error(
          t("settings.meetings.detail.deleteError", { error: result.error }),
        );
      }
    } catch (error) {
      console.error("Failed to delete meeting:", error);
      toast.error(
        t("settings.meetings.detail.deleteError", { error: String(error) }),
      );
    }
  };

  if (!meeting || notFound) {
    return (
      <Page title={t("sidebar.meetings")}>
        <MeetingViewBar onBack={onBack} />
        <p className="text-muted">
          {loading && !notFound
            ? t("settings.meetings.detail.loading")
            : t("settings.meetings.detail.notFound")}
        </p>
      </Page>
    );
  }

  const hasTranscript = meeting.segments.some((s) => s.text.trim().length > 0);
  const screenshotCount = assets.filter((a) => a.kind === "screenshot").length;
  const hasMine = notes.length > 0 || assets.length > 0;
  const emptyMessage =
    filter === "mine"
      ? hasMine
        ? null
        : t("meetingsPage.timeline.emptyMine")
      : hasTranscript || (filter === "all" && hasMine)
        ? null
        : t("settings.meetings.detail.emptyTranscript");

  const sent = target.sent;
  let sendAction: React.ReactNode = null;
  if (target.loaded && sent) {
    const project = target.projectName(sent.project_id);
    const label = project
      ? t("meetingsPage.inProject", { project })
      : t("meetingsPage.sent");
    const openable = isOpenableUrl(sent.url);
    sendAction = (
      <Button
        variant="secondary"
        data-testid="meeting-sent"
        onClick={() => (openable ? openExternalUrl(sent.url) : undefined)}
        disabled={!openable}
        title={sentOutcomeText(t, sent)}
        className="max-w-72 disabled:opacity-100"
      >
        {target.ingestFailed ? (
          <AlertTriangle
            size={15}
            className="shrink-0 text-amber-600 dark:text-amber-400"
          />
        ) : (
          <Check size={15} className="shrink-0 text-accent-ink" />
        )}
        <span className="truncate">{label}</span>
        {openable && <ExternalLink size={13} className="shrink-0 text-muted" />}
      </Button>
    );
  } else if (target.loaded) {
    sendAction = (
      <Button
        // The accent is for a send that can happen; unconnected, the dialog
        // only explains how to connect.
        variant={target.notReady ? "secondary" : "primary"}
        data-testid="meeting-send"
        onClick={() => setSendOpen(true)}
        disabled={!hasTranscript}
        title={
          hasTranscript ? undefined : t("agentSystem.errors.empty_transcript")
        }
      >
        <Send size={15} />
        {t("agentSystem.prompt.sendTo", { name: host })}
      </Button>
    );
  }

  return (
    <Page
      title={displayTitle(meeting)}
      sub={
        <>
          <span data-testid="meeting-meta" className="min-w-0 truncate">
            {[
              formatMeetingWhen(meeting.started_at, i18n.language),
              formatDurationShort(meeting.duration_secs, i18n.language),
              t("meetingsPage.noteCount", { count: notes.length }),
              t("meetingsPage.screenshotCount", { count: screenshotCount }),
            ].join(" · ")}
          </span>
          <MeetingAttendeesLine attendees={meeting.attendees ?? []} />
        </>
      }
      actions={
        <>
          <Button
            variant="secondary"
            data-testid="meeting-export"
            onClick={handleExport}
            disabled={exporting}
            title={t("settings.meetings.export.button")}
          >
            {exporting ? (
              <Loader2 width={15} height={15} className="animate-spin" />
            ) : (
              <Download width={15} height={15} />
            )}
            {t("meetingsPage.export")}
          </Button>
          {sendAction}
        </>
      }
    >
      {editingTitle ? (
        <div className="-mt-3 mb-6 flex min-h-7 items-center gap-2">
          <Input
            type="text"
            value={titleDraft}
            autoFocus
            onChange={(e) => setTitleDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                saveRename();
              } else if (e.key === "Escape") {
                setEditingTitle(false);
              }
            }}
            placeholder={t("settings.meetings.detail.titlePlaceholder")}
            aria-label={t("settings.meetings.detail.titlePlaceholder")}
            variant="compact"
            className="min-w-0 flex-1"
            disabled={savingTitle}
          />
          <Button
            variant="secondary"
            size="sm"
            onClick={saveRename}
            disabled={savingTitle || !titleDraft.trim()}
            title={t("settings.meetings.detail.save")}
            aria-label={t("settings.meetings.detail.save")}
          >
            <Check width={14} height={14} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setEditingTitle(false)}
            disabled={savingTitle}
            title={t("settings.meetings.detail.cancel")}
            aria-label={t("settings.meetings.detail.cancel")}
          >
            <X width={14} height={14} />
          </Button>
        </div>
      ) : (
        <MeetingViewBar onBack={onBack}>
          {sent && (
            <Button
              variant="ghost"
              size="sm"
              data-testid="meeting-send-again"
              onClick={() => setSendOpen(true)}
              disabled={!hasTranscript}
            >
              <Send width={14} height={14} />
              {t("agentSystem.send.sendAgain")}
            </Button>
          )}
          <Button
            variant="ghost"
            size="sm"
            onClick={handleCopy}
            disabled={!hasTranscript}
          >
            {copied ? (
              <Check width={14} height={14} />
            ) : (
              <Copy width={14} height={14} />
            )}
            {copied
              ? t("settings.meetings.detail.copied")
              : t("settings.meetings.detail.copy")}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={startRename}
            title={t("settings.meetings.detail.rename")}
            aria-label={t("settings.meetings.detail.rename")}
          >
            <SquarePen width={14} height={14} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={handleDelete}
            title={t("settings.meetings.detail.delete")}
            aria-label={t("settings.meetings.detail.delete")}
          >
            <Trash2 width={14} height={14} />
          </Button>
        </MeetingViewBar>
      )}

      <section>
        <div className="mb-2 flex min-h-7 items-center justify-between gap-4">
          <h2 className="ty-eyebrow">
            {t("settings.meetings.detail.summaryTitle")}
          </h2>
          <Button
            variant="ghost"
            size="sm"
            onClick={handleSummarise}
            disabled={summarising || !hasTranscript || !postProcessEnabled}
            className="text-muted"
          >
            {summarising ? (
              <Loader2 width={14} height={14} className="animate-spin" />
            ) : (
              <Sparkles width={14} height={14} />
            )}
            {summarising
              ? t("settings.meetings.detail.summarising")
              : meeting.summary
                ? t("settings.meetings.detail.resummarise")
                : t("settings.meetings.detail.summarise")}
          </Button>
        </div>
        {meeting.summary ? (
          <p
            data-testid="meeting-summary"
            className="max-w-[70ch] select-text whitespace-pre-wrap break-words"
          >
            {meeting.summary}
          </p>
        ) : (
          !summaryError && (
            <p className="max-w-[70ch] text-muted">
              {postProcessEnabled
                ? t("settings.meetings.detail.noSummary")
                : t("settings.meetings.detail.summaryNotConfigured")}
            </p>
          )
        )}
        {meeting.summary && !postProcessEnabled && (
          <p className="mt-2 max-w-[70ch] text-[13px] text-muted">
            {t("settings.meetings.detail.summaryNotConfigured")}
          </p>
        )}
        {summaryError && (
          <Alert variant="error" className="mt-3">
            {t("settings.meetings.detail.summaryError", {
              error: summaryError,
            })}{" "}
            {t("settings.meetings.detail.summaryErrorHint")}
          </Alert>
        )}
      </section>

      <section className="mt-9">
        <div className="mb-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <h2 className="ty-eyebrow">{t("meetingsPage.timeline.title")}</h2>
          <div
            role="group"
            aria-label={t("meetingsPage.timeline.title")}
            className="inline-flex rounded-[10px] bg-wash p-[3px]"
          >
            {TIMELINE_FILTERS.map((id) => (
              <button
                key={id}
                type="button"
                data-testid={`timeline-filter-${id}`}
                aria-pressed={filter === id}
                onClick={() => setFilter(id)}
                className={`h-7 cursor-pointer rounded-[7px] px-3 font-medium focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-ink/60 ${
                  filter === id
                    ? "bg-surface text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)]"
                    : "text-muted hover:text-ink"
                }`}
              >
                {t(FILTER_LABELS[id])}
              </button>
            ))}
          </div>
        </div>
        <div data-testid="meeting-timeline" className="border-t border-line">
          <MeetingTimeline
            segments={meeting.segments}
            assets={assets}
            notes={notes}
            speakers={meeting.speakers ?? []}
            attendees={meeting.attendees ?? []}
            onRenameSpeaker={handleRenameSpeaker}
            filter={filter}
            divided
            onAssetChanged={handleAssetChanged}
            onNoteChanged={handleNoteChanged}
          />
          {emptyMessage && (
            <p className="border-b border-line py-3 text-muted">
              {emptyMessage}
            </p>
          )}
          {filter !== "transcript" && (
            <div className="grid grid-cols-[64px_minmax(0,1fr)] gap-2 py-3">
              <span />
              <AddNoteInput
                meetingId={meeting.id}
                onAdded={handleNoteAdded}
                placeholder={t("meetingsPage.timeline.addNote")}
                className="max-w-[66ch]"
              />
            </div>
          )}
        </div>
      </section>

      {sendOpen && (
        <SendMeetingDialog
          meeting={{
            meeting_id: meeting.id,
            title: meeting.title,
            duration_secs: meeting.duration_secs,
            note_count: notes.length,
            screenshot_count: screenshotCount,
          }}
          onClose={() => setSendOpen(false)}
        />
      )}
    </Page>
  );
};
