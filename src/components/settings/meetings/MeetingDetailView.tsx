import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { toast } from "sonner";
import {
  ArrowLeft,
  Check,
  Copy,
  FileDown,
  Loader2,
  Pencil,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { commands, type MeetingAsset, type MeetingDetail } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { formatDateTime } from "@/utils/dateFormat";
import { buildTranscriptText, formatDuration } from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import {
  listenMeetingAsset,
  listenMeetingSegment,
  mergeAsset,
  mergeSegment,
} from "./meetingEvents";
import { MeetingTimeline } from "./MeetingScreenshots";
import { SendToProject } from "../../agent-system/SendToProject";

interface MeetingDetailViewProps {
  meetingId: number;
  onBack: () => void;
  onChanged: () => void;
}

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
  const [exporting, setExporting] = useState(false);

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
    },
    [],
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
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [meetingId]);

  const displayTitle = (m: MeetingDetail) =>
    m.title.trim() || t("settings.meetings.untitled");

  const handleCopy = async () => {
    if (!meeting) return;
    try {
      await navigator.clipboard.writeText(
        buildTranscriptText(meeting.segments),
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
    const confirmed = await ask(
      t("settings.meetings.detail.deleteConfirm", {
        title: displayTitle(meeting),
      }),
      { title: t("settings.meetings.detail.deleteTitle"), kind: "warning" },
    );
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

  const backButton = (
    <Button
      variant="ghost"
      size="sm"
      onClick={onBack}
      className="flex items-center gap-1"
    >
      <ArrowLeft width={14} height={14} />
      <span>{t("settings.meetings.detail.back")}</span>
    </Button>
  );

  if (loading && !meeting) {
    return (
      <div className="space-y-2">
        <div className="px-4">{backButton}</div>
        <div className="px-4 py-3 text-center text-text/60">
          {t("settings.meetings.detail.loading")}
        </div>
      </div>
    );
  }

  if (!meeting || notFound) {
    return (
      <div className="space-y-2">
        <div className="px-4">{backButton}</div>
        <div className="px-4 py-3 text-center text-text/60">
          {t("settings.meetings.detail.notFound")}
        </div>
      </div>
    );
  }

  const hasTranscript = meeting.segments.some((s) => s.text.trim().length > 0);

  return (
    <div className="space-y-4">
      <div className="px-4">{backButton}</div>

      <div className="bg-background border border-mid-gray/20 rounded-lg">
        <div className="px-4 py-3 flex flex-col gap-2 border-b border-mid-gray/20">
          {editingTitle ? (
            <div className="flex items-center gap-2">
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
                variant="compact"
                className="flex-1"
                disabled={savingTitle}
              />
              <Button
                variant="primary"
                size="sm"
                onClick={saveRename}
                disabled={savingTitle || !titleDraft.trim()}
                title={t("settings.meetings.detail.save")}
              >
                <Check width={14} height={14} />
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => setEditingTitle(false)}
                disabled={savingTitle}
                title={t("settings.meetings.detail.cancel")}
              >
                <X width={14} height={14} />
              </Button>
            </div>
          ) : (
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-base font-semibold truncate">
                {displayTitle(meeting)}
              </h3>
              <div className="flex items-center gap-1 shrink-0">
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleExport}
                  disabled={exporting}
                  title={t("settings.meetings.export.button")}
                >
                  {exporting ? (
                    <Loader2 width={14} height={14} className="animate-spin" />
                  ) : (
                    <FileDown width={14} height={14} />
                  )}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={startRename}
                  title={t("settings.meetings.detail.rename")}
                >
                  <Pencil width={14} height={14} />
                </Button>
                <Button
                  variant="danger-ghost"
                  size="sm"
                  onClick={handleDelete}
                  title={t("settings.meetings.detail.delete")}
                >
                  <Trash2 width={14} height={14} />
                </Button>
              </div>
            </div>
          )}
          <div className="flex flex-wrap items-center gap-2 text-xs text-mid-gray">
            <span>
              {formatDateTime(String(meeting.started_at), i18n.language)}
            </span>
            <span className="tabular-nums">
              {formatDuration(meeting.duration_secs)}
            </span>
            <span className="px-2 py-0.5 rounded-full bg-mid-gray/20 text-text/70">
              {meeting.system_audio
                ? t("settings.meetings.recorder.withSystemAudio")
                : t("settings.meetings.recorder.micOnly")}
            </span>
          </div>
          <SendToProject
            kind="meeting"
            localId={meeting.id}
            disabled={!hasTranscript}
          />
        </div>

        <div className="px-4 py-3 flex flex-col gap-2 border-b border-mid-gray/20">
          <div className="flex items-center justify-between gap-2">
            <h4 className="text-xs font-medium text-mid-gray uppercase tracking-wide">
              {t("settings.meetings.detail.summaryTitle")}
            </h4>
            <Button
              variant="primary-soft"
              size="sm"
              onClick={handleSummarise}
              disabled={summarising || !hasTranscript || !postProcessEnabled}
              className="flex items-center gap-1"
            >
              {summarising ? (
                <Loader2 width={14} height={14} className="animate-spin" />
              ) : (
                <Sparkles width={14} height={14} />
              )}
              <span>
                {summarising
                  ? t("settings.meetings.detail.summarising")
                  : meeting.summary
                    ? t("settings.meetings.detail.resummarise")
                    : t("settings.meetings.detail.summarise")}
              </span>
            </Button>
          </div>
          {!postProcessEnabled && (
            <p className="text-xs text-mid-gray">
              {t("settings.meetings.detail.summaryNotConfigured")}
            </p>
          )}
          {summaryError && (
            <div className="text-xs text-red-400 flex flex-col gap-1">
              <p>
                {t("settings.meetings.detail.summaryError", {
                  error: summaryError,
                })}
              </p>
              <p className="text-mid-gray">
                {t("settings.meetings.detail.summaryErrorHint")}
              </p>
            </div>
          )}
          {meeting.summary ? (
            <p className="text-sm text-text/90 select-text whitespace-pre-wrap break-words">
              {meeting.summary}
            </p>
          ) : (
            postProcessEnabled &&
            !summaryError && (
              <p className="text-sm text-text/50 italic">
                {t("settings.meetings.detail.noSummary")}
              </p>
            )
          )}
        </div>

        <div className="px-4 py-3 flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <h4 className="text-xs font-medium text-mid-gray uppercase tracking-wide">
              {t("settings.meetings.detail.transcriptTitle")}
            </h4>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCopy}
              disabled={!hasTranscript}
              className="flex items-center gap-1"
            >
              {copied ? (
                <Check width={14} height={14} />
              ) : (
                <Copy width={14} height={14} />
              )}
              <span>
                {copied
                  ? t("settings.meetings.detail.copied")
                  : t("settings.meetings.detail.copy")}
              </span>
            </Button>
          </div>
          {hasTranscript || assets.length > 0 ? (
            <div className="flex flex-col gap-2">
              <MeetingTimeline
                segments={meeting.segments}
                assets={assets}
                onAssetChanged={handleAssetChanged}
              />
            </div>
          ) : (
            <p className="text-sm text-text/50 italic">
              {t("settings.meetings.detail.emptyTranscript")}
            </p>
          )}
        </div>
      </div>
    </div>
  );
};
