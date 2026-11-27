import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ask } from "@tauri-apps/plugin-dialog";
import { toast } from "sonner";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  ImageOff,
  Loader2,
  Pencil,
  Trash2,
  X,
} from "lucide-react";
import {
  commands,
  type MeetingAsset,
  type MeetingAssetData,
  type MeetingNote,
  type MeetingSegment,
} from "@/bindings";
import { formatOffsetMs } from "@/utils/meetingFormat";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import {
  buildTimeline,
  filterTimeline,
  type TimelineFilter,
  type TimelineItem,
} from "@/utils/meetingTimeline";
import { MeetingNoteRow, type NoteChangeHandler } from "./MeetingNotes";

const toDataUrl = (data: MeetingAssetData) =>
  `data:${data.asset.mime};base64,${data.data_base64}`;

// Thumbnails are small and immutable: keep recently shown ones so lists and
// the live view do not reload them on every render. Bounded (least recently
// used first out) so browsing many meetings does not grow memory forever.
const THUMBNAIL_CACHE_LIMIT = 120;
const thumbnailCache = new Map<number, string>();

const getCachedThumbnail = (id: number): string | undefined => {
  const url = thumbnailCache.get(id);
  if (url !== undefined) {
    // Re-insert to mark as most recently used.
    thumbnailCache.delete(id);
    thumbnailCache.set(id, url);
  }
  return url;
};

const cacheThumbnail = (id: number, url: string) => {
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

interface AssetThumbnailProps {
  asset: MeetingAsset;
  onOpen: () => void;
}

export const AssetThumbnail: React.FC<AssetThumbnailProps> = ({
  asset,
  onOpen,
}) => {
  const { t } = useTranslation();
  const [src, setSrc] = useState<string | null>(
    () => getCachedThumbnail(asset.id) ?? null,
  );
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (thumbnailCache.has(asset.id)) return;
    let cancelled = false;
    commands
      .readMeetingAssetThumbnail(asset.id)
      .then((result) => {
        if (cancelled) return;
        if (result.status === "ok") {
          const url = toDataUrl(result.data);
          cacheThumbnail(asset.id, url);
          setSrc(url);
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
  }, [asset.id]);

  const alt =
    asset.caption?.trim() ||
    t("settings.meetings.screenshots.alt", {
      time: formatOffsetMs(assetTimeMs(asset)),
    });

  return (
    <button
      type="button"
      onClick={onOpen}
      title={t("settings.meetings.screenshots.open")}
      data-testid="screenshot-thumbnail"
      className="group flex w-[300px] max-w-full cursor-pointer flex-col items-stretch text-start"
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
      {asset.caption?.trim() && (
        <span className="mt-1.5 break-words text-[12.5px] text-muted">
          {asset.caption}
        </span>
      )}
    </button>
  );
};

interface ScreenshotLightboxProps {
  assets: MeetingAsset[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  /** Called after a caption change or deletion so the owner can refresh. */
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
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const hasPrev = index > 0;
  const hasNext = index < assets.length - 1;

  useEffect(() => {
    if (!asset) return;
    let cancelled = false;
    setSrc(getCachedThumbnail(asset.id) ?? null);
    setFailed(false);
    setEditing(false);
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
  }, [asset]);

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

  const saveCaption = useCallback(async () => {
    if (!asset) return;
    setSaving(true);
    const caption = draft.trim() || null;
    try {
      const result = await commands.updateMeetingAssetCaption(
        asset.id,
        caption,
      );
      if (result.status === "ok") {
        setEditing(false);
        onAssetChanged?.({ ...asset, caption }, asset.id);
      } else {
        toast.error(
          t("settings.meetings.screenshots.captionError", {
            error: result.error,
          }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.screenshots.captionError", {
          error: String(error),
        }),
      );
    } finally {
      setSaving(false);
    }
  }, [asset, draft, onAssetChanged, t]);

  const handleDelete = async () => {
    if (!asset) return;
    const confirmed = await ask(
      t("settings.meetings.screenshots.deleteConfirm", {
        time: formatOffsetMs(assetTimeMs(asset)),
      }),
      {
        title: t("settings.meetings.screenshots.deleteTitle"),
        kind: "warning",
      },
    );
    if (!confirmed) return;
    try {
      const result = await commands.deleteMeetingAsset(asset.id);
      if (result.status === "ok") {
        thumbnailCache.delete(asset.id);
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
  const alt =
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
          {onAssetChanged && (
            <>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setDraft(asset.caption ?? "");
                  setEditing(true);
                }}
                title={t("settings.meetings.screenshots.editCaption")}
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
          <div className="flex items-center gap-2 w-full max-w-xl">
            <Input
              type="text"
              value={draft}
              autoFocus
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  saveCaption();
                } else if (e.key === "Escape") {
                  setEditing(false);
                }
              }}
              placeholder={t(
                "settings.meetings.screenshots.captionPlaceholder",
              )}
              variant="compact"
              className="flex-1"
              disabled={saving}
            />
            <Button
              variant="primary"
              size="sm"
              onClick={saveCaption}
              disabled={saving}
              title={t("settings.meetings.screenshots.saveCaption")}
            >
              <Check width={14} height={14} />
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setEditing(false)}
              disabled={saving}
              title={t("settings.meetings.screenshots.cancelCaption")}
            >
              <X width={14} height={14} />
            </Button>
          </div>
        ) : (
          asset.caption?.trim() && (
            <p className="text-sm text-center whitespace-pre-wrap break-words max-w-xl">
              {asset.caption}
            </p>
          )
        )}
      </div>
    </div>
  );
};

interface MeetingTimelineProps {
  segments: MeetingSegment[];
  assets: MeetingAsset[];
  notes?: MeetingNote[];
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
    ? `s-${item.segment.start_ms}`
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
  filter = "all",
  divided = false,
  onAssetChanged,
  onNoteChanged,
}) => {
  const [openIndex, setOpenIndex] = useState<number | null>(null);
  const timeline = filterTimeline(
    buildTimeline(segments, assets, notes),
    filter,
  );

  return (
    <>
      {timeline.map((item) => (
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
            <p className="max-w-[66ch] select-text whitespace-pre-wrap break-words">
              {item.segment.text}
            </p>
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
