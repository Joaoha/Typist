import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { confirm } from "@/hooks/useConfirm";
import { toast } from "sonner";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  ImageOff,
  Loader2,
  Pencil,
  PenLine,
  Trash2,
  X,
} from "lucide-react";
import {
  commands,
  type MeetingAsset,
  type MeetingAssetData,
  type MeetingAttendee,
  type MeetingNote,
  type MeetingSegment,
  type MeetingSpeaker,
} from "@/bindings";
import { formatOffsetMs } from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import {
  buildTimeline,
  filterTimeline,
  findSegmentSpeaker,
  segmentSpeakerKey,
  speakerLabelShown,
  speakerName,
  type TimelineFilter,
  type TimelineItem,
} from "@/utils/meetingTimeline";
import { MeetingNoteRow, type NoteChangeHandler } from "./MeetingNotes";
import { SpeakerLabel, type SpeakerRenameHandler } from "./SpeakerLabel";

const toDataUrl = (data: MeetingAssetData) =>
  `data:${data.asset.mime};base64,${data.data_base64}`;

// Thumbnails are small: keep recently shown ones so lists and the live view
// do not reload them on every render. A screenshot's picture changes when it
// is annotated, and its file path with it, so the path is part of the key.
// Bounded (least recently used first out) so browsing many meetings does not
// grow memory forever.
const THUMBNAIL_CACHE_LIMIT = 120;
const thumbnailCache = new Map<string, string>();

const thumbnailKey = (asset: MeetingAsset): string =>
  `${asset.id}|${asset.file_path}`;

const getCachedThumbnail = (id: string): string | undefined => {
  const url = thumbnailCache.get(id);
  if (url !== undefined) {
    // Re-insert to mark as most recently used.
    thumbnailCache.delete(id);
    thumbnailCache.set(id, url);
  }
  return url;
};

const cacheThumbnail = (id: string, url: string) => {
  thumbnailCache.delete(id);
  thumbnailCache.set(id, url);
  while (thumbnailCache.size > THUMBNAIL_CACHE_LIMIT) {
    const oldest = thumbnailCache.keys().next().value;
    if (oldest === undefined) break;
    thumbnailCache.delete(oldest);
  }
};

const assetTimeMs = (asset: MeetingAsset) =>
  Math.round(asset.offset_seconds * 1000);

/** Open the screenshot editor window on a screenshot. */
const openEditor = async (
  asset: MeetingAsset,
  onError: (error: string) => void,
) => {
  try {
    const result = await commands.openScreenshotEditor(asset.id);
    if (result.status !== "ok") onError(result.error);
  } catch (error) {
    onError(String(error));
  }
};

interface AssetThumbnailProps {
  asset: MeetingAsset;
  onOpen: () => void;
}

export const AssetThumbnail: React.FC<AssetThumbnailProps> = ({
  asset,
  onOpen,
}) => {
  const { t } = useTranslation();
  const cacheKey = thumbnailKey(asset);
  const [src, setSrc] = useState<string | null>(
    () => getCachedThumbnail(cacheKey) ?? null,
  );
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const cached = getCachedThumbnail(cacheKey);
    if (cached !== undefined) {
      setSrc(cached);
      return;
    }
    let cancelled = false;
    commands
      .readMeetingAssetThumbnail(asset.id)
      .then((result) => {
        if (cancelled) return;
        if (result.status === "ok") {
          const url = toDataUrl(result.data);
          cacheThumbnail(cacheKey, url);
          setSrc(url);
          setFailed(false);
        } else {
          console.error("Failed to load screenshot thumbnail:", result.error);
          setFailed(true);
        }
      })
      .catch((error) => {
        console.error("Failed to load screenshot thumbnail:", error);
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [asset.id, cacheKey]);

  const title = asset.title?.trim();
  const caption = asset.caption?.trim();
  const alt =
    title ||
    caption ||
    t("settings.meetings.screenshots.alt", {
      time: formatOffsetMs(assetTimeMs(asset)),
    });

  return (
    <div className="flex w-[300px] max-w-full flex-col items-stretch">
      <button
        type="button"
        onClick={onOpen}
        title={t("settings.meetings.screenshots.open")}
        data-testid="screenshot-thumbnail"
        className="group block w-full cursor-pointer text-start"
      >
        <span className="block aspect-video w-full overflow-hidden rounded-lg border border-line bg-paper transition-colors group-hover:border-ink/30 group-focus-visible:border-accent-ink">
          {src ? (
            <img src={src} alt={alt} className="h-full w-full object-cover" />
          ) : (
            <span className="flex h-full w-full items-center justify-center text-muted">
              {failed ? (
                <ImageOff width={18} height={18} />
              ) : (
                <Loader2 width={18} height={18} className="animate-spin" />
              )}
            </span>
          )}
        </span>
      </button>
      <div className="mt-1.5 flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          {title && (
            <p
              data-testid="screenshot-title"
              className="font-medium break-words select-text"
            >
              {title}
            </p>
          )}
          {caption && (
            <p className="text-[12.5px] break-words text-muted select-text">
              {caption}
            </p>
          )}
        </div>
        <Button
          variant="ghost"
          size="sm"
          data-testid="screenshot-annotate"
          onClick={() =>
            openEditor(asset, (error) =>
              toast.error(
                t("settings.meetings.screenshots.editorError", { error }),
              ),
            )
          }
          title={t("settings.meetings.screenshots.annotate")}
          aria-label={t("settings.meetings.screenshots.annotate")}
          className="-me-1 shrink-0 px-2 text-muted"
        >
          <PenLine width={14} height={14} />
        </Button>
      </div>
    </div>
  );
};

interface ScreenshotLightboxProps {
  assets: MeetingAsset[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  /** Called after a title or caption change, or a deletion, so the owner can refresh. */
  onAssetChanged?: (asset: MeetingAsset | null, id: number) => void;
}

export const ScreenshotLightbox: React.FC<ScreenshotLightboxProps> = ({
  assets,
  index,
  onIndexChange,
  onClose,
  onAssetChanged,
}) => {
  const { t } = useTranslation();
  const asset = assets[index];
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [editing, setEditing] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const hasPrev = index > 0;
  const hasNext = index < assets.length - 1;

  useEffect(() => {
    if (!asset) return;
    let cancelled = false;
    setSrc(getCachedThumbnail(thumbnailKey(asset)) ?? null);
    setFailed(false);
    commands
      .readMeetingAsset(asset.id)
      .then((result) => {
        if (cancelled) return;
        if (result.status === "ok") {
          setSrc(toDataUrl(result.data));
        } else {
          console.error("Failed to load screenshot:", result.error);
          setFailed(true);
        }
      })
      .catch((error) => {
        console.error("Failed to load screenshot:", error);
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
    // The picture is reloaded when the screenshot or its file changes (it
    // was annotated), not when only its title or caption did.
  }, [asset?.id, asset?.file_path]);

  // Moving to another screenshot leaves the edit of the last one.
  useEffect(() => {
    setEditing(false);
  }, [asset?.id]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (editing) return;
      if (e.key === "Escape") onClose();
      else if (e.key === "ArrowLeft" && hasPrev) onIndexChange(index - 1);
      else if (e.key === "ArrowRight" && hasNext) onIndexChange(index + 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editing, hasPrev, hasNext, index, onClose, onIndexChange]);

  const saveDetails = useCallback(async () => {
    if (!asset) return;
    setSaving(true);
    const title = titleDraft.trim() || null;
    const caption = draft.trim() || null;
    try {
      let updated = asset;
      if (title !== (asset.title?.trim() || null)) {
        const result = await commands.updateMeetingAssetTitle(asset.id, title);
        if (result.status !== "ok") {
          toast.error(
            t("settings.meetings.screenshots.titleError", {
              error: result.error,
            }),
          );
          return;
        }
        updated = result.data;
      }
      if (caption !== (asset.caption?.trim() || null)) {
        const result = await commands.updateMeetingAssetCaption(
          asset.id,
          caption,
        );
        if (result.status !== "ok") {
          toast.error(
            t("settings.meetings.screenshots.captionError", {
              error: result.error,
            }),
          );
          return;
        }
        updated = { ...updated, caption };
      }
      setEditing(false);
      if (updated !== asset) onAssetChanged?.(updated, asset.id);
    } catch (error) {
      toast.error(
        t("settings.meetings.screenshots.captionError", {
          error: String(error),
        }),
      );
    } finally {
      setSaving(false);
    }
  }, [asset, draft, titleDraft, onAssetChanged, t]);

  const handleDelete = async () => {
    if (!asset) return;
    const confirmed = await confirm({
      title: t("settings.meetings.screenshots.deleteTitle"),
      message: t("settings.meetings.screenshots.deleteConfirm", {
        time: formatOffsetMs(assetTimeMs(asset)),
      }),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    try {
      const result = await commands.deleteMeetingAsset(asset.id);
      if (result.status === "ok") {
        thumbnailCache.delete(thumbnailKey(asset));
        onAssetChanged?.(null, asset.id);
        if (assets.length <= 1) onClose();
        else if (index >= assets.length - 1) onIndexChange(index - 1);
      } else {
        toast.error(
          t("settings.meetings.screenshots.deleteError", {
            error: result.error,
          }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.screenshots.deleteError", {
          error: String(error),
        }),
      );
    }
  };

  if (!asset) return null;

  const timeLabel = formatOffsetMs(assetTimeMs(asset));
  const title = asset.title?.trim();
  const alt =
    title ||
    asset.caption?.trim() ||
    t("settings.meetings.screenshots.alt", { time: timeLabel });

  return (
    <div
      className="fixed inset-0 z-50 bg-black/80 flex flex-col"
      role="dialog"
      aria-modal="true"
      aria-label={alt}
      onClick={onClose}
    >
      <div
        className="flex items-center justify-between gap-2 px-4 py-2 text-white"
        onClick={(e) => e.stopPropagation()}
      >
        <span className="font-mono text-sm tabular-nums">{timeLabel}</span>
        <div className="flex items-center gap-1">
          <Button
            variant="ghost"
            size="sm"
            data-testid="lightbox-annotate"
            onClick={() => {
              // The editor is its own window: this view steps aside for it.
              onClose();
              void openEditor(asset, (error) =>
                toast.error(
                  t("settings.meetings.screenshots.editorError", { error }),
                ),
              );
            }}
            title={t("settings.meetings.screenshots.annotate")}
            aria-label={t("settings.meetings.screenshots.annotate")}
          >
            <PenLine width={14} height={14} />
          </Button>
          {onAssetChanged && (
            <>
              <Button
                variant="ghost"
                size="sm"
                data-testid="lightbox-edit"
                onClick={() => {
                  setTitleDraft(asset.title ?? "");
                  setDraft(asset.caption ?? "");
                  setEditing(true);
                }}
                title={t("settings.meetings.screenshots.editDetails")}
                aria-label={t("settings.meetings.screenshots.editDetails")}
              >
                <Pencil width={14} height={14} />
              </Button>
              <Button
                variant="danger-ghost"
                size="sm"
                onClick={handleDelete}
                title={t("settings.meetings.screenshots.delete")}
              >
                <Trash2 width={14} height={14} />
              </Button>
            </>
          )}
          <Button
            variant="ghost"
            size="sm"
            onClick={onClose}
            title={t("settings.meetings.screenshots.close")}
          >
            <X width={16} height={16} />
          </Button>
        </div>
      </div>

      <div className="flex-1 min-h-0 flex items-center justify-center gap-2 px-2">
        <Button
          variant="ghost"
          size="sm"
          onClick={(e) => {
            e.stopPropagation();
            onIndexChange(index - 1);
          }}
          disabled={!hasPrev}
          title={t("settings.meetings.screenshots.previous")}
          className="text-white shrink-0"
        >
          <ChevronLeft width={20} height={20} />
        </Button>
        <div
          className="flex-1 min-w-0 h-full flex items-center justify-center"
          onClick={(e) => e.stopPropagation()}
        >
          {src ? (
            <img
              src={src}
              alt={alt}
              className="max-w-full max-h-full object-contain rounded"
            />
          ) : failed ? (
            <p className="text-sm text-white/80">
              {t("settings.meetings.screenshots.loadError")}
            </p>
          ) : (
            <Loader2
              width={24}
              height={24}
              className="text-white animate-spin"
            />
          )}
        </div>
        <Button
          variant="ghost"
          size="sm"
          onClick={(e) => {
            e.stopPropagation();
            onIndexChange(index + 1);
          }}
          disabled={!hasNext}
          title={t("settings.meetings.screenshots.next")}
          className="text-white shrink-0"
        >
          <ChevronRight width={20} height={20} />
        </Button>
      </div>

      <div
        className="px-4 py-3 text-white flex justify-center"
        onClick={(e) => e.stopPropagation()}
      >
        {editing ? (
          <div className="flex w-full max-w-xl items-center gap-2">
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <Input
                type="text"
                data-testid="lightbox-title-input"
                value={titleDraft}
                autoFocus
                maxLength={120}
                onChange={(e) => setTitleDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    saveDetails();
                  } else if (e.key === "Escape") {
                    setEditing(false);
                  }
                }}
                placeholder={t(
                  "settings.meetings.screenshots.titlePlaceholder",
                )}
                aria-label={t("settings.meetings.screenshots.titlePlaceholder")}
                variant="compact"
                disabled={saving}
              />
              <Input
                type="text"
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    saveDetails();
                  } else if (e.key === "Escape") {
                    setEditing(false);
                  }
                }}
                placeholder={t(
                  "settings.meetings.screenshots.captionPlaceholder",
                )}
                aria-label={t(
                  "settings.meetings.screenshots.captionPlaceholder",
                )}
                variant="compact"
                disabled={saving}
              />
            </div>
            <Button
              variant="primary"
              size="sm"
              data-testid="lightbox-save"
              onClick={saveDetails}
              disabled={saving}
              title={t("settings.meetings.screenshots.saveDetails")}
              aria-label={t("settings.meetings.screenshots.saveDetails")}
            >
              <Check width={14} height={14} />
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setEditing(false)}
              disabled={saving}
              title={t("settings.meetings.screenshots.cancelCaption")}
              aria-label={t("settings.meetings.screenshots.cancelCaption")}
            >
              <X width={14} height={14} />
            </Button>
          </div>
        ) : (
          (title || asset.caption?.trim()) && (
            <div className="max-w-xl text-center break-words">
              {title && (
                <p data-testid="lightbox-title" className="font-medium">
                  {title}
                </p>
              )}
              {asset.caption?.trim() && (
                <p className="text-sm whitespace-pre-wrap text-white/80">
                  {asset.caption}
                </p>
              )}
            </div>
          )
        )}
      </div>
    </div>
  );
};

/**
 * A transcript row's text, led by who spoke when that is shown.
 */
const SegmentText: React.FC<{
  text: string;
  /** Set when the row shows who spoke. */
  who: {
    key: string;
    speaker: MeetingSpeaker | null;
    label: string;
  } | null;
  attendees: MeetingAttendee[];
  onRenameSpeaker?: SpeakerRenameHandler;
}> = ({ text, who, attendees, onRenameSpeaker }) => (
  <div className="max-w-[66ch] select-text whitespace-pre-wrap break-words">
    {who && (
      <SpeakerLabel
        speakerKey={who.key}
        speaker={who.speaker}
        label={who.label}
        attendees={attendees}
        onRename={onRenameSpeaker}
      />
    )}
    {text}
  </div>
);

interface MeetingTimelineProps {
  segments: MeetingSegment[];
  assets: MeetingAsset[];
  notes?: MeetingNote[];
  /** The meeting's speakers, which name the segments. */
  speakers?: MeetingSpeaker[];
  /** The matched calendar event's attendees, offered when renaming. */
  attendees?: MeetingAttendee[];
  /** Enables renaming a speaker from its label. */
  onRenameSpeaker?: SpeakerRenameHandler;
  /** Which kinds of row to show. Defaults to all of them. */
  filter?: TimelineFilter;
  /** Hairlines between rows, as on the meeting page. */
  divided?: boolean;
  /** Enables caption editing and deletion in the lightbox. */
  onAssetChanged?: (asset: MeetingAsset | null, id: number) => void;
  /** Enables editing and deleting notes in place. */
  onNoteChanged?: NoteChangeHandler;
}

const itemKey = (item: TimelineItem): string =>
  item.kind === "segment"
    ? item.segment.id
      ? `s-${item.segment.id}`
      : `s-${item.segment.start_ms}-${item.segment.speaker ?? ""}`
    : item.kind === "note"
      ? `n-${item.note.id}`
      : `a-${item.asset.id}`;

/**
 * What was said, the user's notes and their screenshots in one list, each at
 * its time: a mono timestamp column, then the row.
 */
export const MeetingTimeline: React.FC<MeetingTimelineProps> = ({
  segments,
  assets,
  notes = [],
  speakers = [],
  attendees = [],
  onRenameSpeaker,
  filter = "all",
  divided = false,
  onAssetChanged,
  onNoteChanged,
}) => {
  const { t } = useTranslation();
  const [openIndex, setOpenIndex] = useState<number | null>(null);
  const timeline = filterTimeline(
    buildTimeline(segments, assets, notes),
    filter,
  );
  const labelShown = speakerLabelShown(timeline, (segment) =>
    segmentSpeakerKey(segment, speakers),
  );
  const labels = {
    you: t("settings.meetings.speaker.you"),
    others: t("settings.meetings.speaker.others"),
    numbered: (n: string) => t("settings.meetings.speaker.numbered", { n }),
  };
  const whoSaid = (segment: MeetingSegment) => {
    const key = segmentSpeakerKey(segment, speakers);
    if (key === null) return null;
    const speaker = findSegmentSpeaker(segment, speakers);
    return { key, speaker, label: speakerName(key, speaker, labels) };
  };

  return (
    <>
      {timeline.map((item, index) => (
        <div
          key={itemKey(item)}
          data-testid="timeline-row"
          data-kind={item.kind}
          className={`grid grid-cols-[64px_minmax(0,1fr)] gap-2 py-3 ${
            divided ? "border-b border-line" : ""
          }`}
        >
          <span className="ty-mono pt-0.5 text-muted">
            {formatOffsetMs(item.atMs)}
          </span>
          {item.kind === "segment" && (
            <SegmentText
              text={item.segment.text}
              who={labelShown[index] ? whoSaid(item.segment) : null}
              attendees={attendees}
              onRenameSpeaker={onRenameSpeaker}
            />
          )}
          {item.kind === "note" && (
            <MeetingNoteRow note={item.note} onChanged={onNoteChanged} />
          )}
          {item.kind === "asset" && (
            <AssetThumbnail
              asset={item.asset}
              onOpen={() =>
                setOpenIndex(assets.findIndex((a) => a.id === item.asset.id))
              }
            />
          )}
        </div>
      ))}
      {openIndex !== null && openIndex >= 0 && openIndex < assets.length && (
        <ScreenshotLightbox
          assets={assets}
          index={openIndex}
          onIndexChange={setOpenIndex}
          onClose={() => setOpenIndex(null)}
          onAssetChanged={onAssetChanged}
        />
      )}
    </>
  );
};
