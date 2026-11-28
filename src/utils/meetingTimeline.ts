import type { MeetingAsset, MeetingNote, MeetingSegment } from "@/bindings";

/** Insert an asset keeping time order and ignoring duplicates (same id). */
export const mergeAsset = (
  assets: MeetingAsset[],
  asset: MeetingAsset,
): MeetingAsset[] => {
  if (assets.some((a) => a.id === asset.id)) return assets;
  return [...assets, asset].sort(
    (a, b) => a.offset_seconds - b.offset_seconds || a.id - b.id,
  );
};

/** Swap in the new version of an asset that is already listed. */
export const replaceAsset = (
  assets: MeetingAsset[],
  asset: MeetingAsset,
): MeetingAsset[] => assets.map((a) => (a.id === asset.id ? asset : a));

/** Insert a note keeping time order and ignoring duplicates (same id). */
export const mergeNote = (
  notes: MeetingNote[],
  note: MeetingNote,
): MeetingNote[] => {
  if (notes.some((n) => n.id === note.id)) return notes;
  return [...notes, note].sort(
    (a, b) => a.offset_seconds - b.offset_seconds || a.id - b.id,
  );
};

export type TimelineItem =
  | { kind: "segment"; atMs: number; segment: MeetingSegment }
  | { kind: "note"; atMs: number; note: MeetingNote }
  | { kind: "asset"; atMs: number; asset: MeetingAsset };

/** What a timeline shows: all of it, what was said, or what the user added. */
export type TimelineFilter = "all" | "transcript" | "mine";

export const TIMELINE_FILTERS: TimelineFilter[] = ["all", "transcript", "mine"];

/** At the same offset: what was said, the note about it, then the screenshot. */
const KIND_ORDER: Record<TimelineItem["kind"], number> = {
  segment: 0,
  note: 1,
  asset: 2,
};

const itemId = (item: TimelineItem): number =>
  item.kind === "note"
    ? item.note.id
    : item.kind === "asset"
      ? item.asset.id
      : 0;

/**
 * Segments (non-empty ones), notes and assets in one time-ordered list. At
 * the same offset a segment comes first, then a note, then an asset; two of
 * the same kind keep the order they were made in.
 */
export const buildTimeline = (
  segments: MeetingSegment[],
  assets: MeetingAsset[],
  notes: MeetingNote[] = [],
): TimelineItem[] => {
  const items: TimelineItem[] = [
    ...segments
      .filter((segment) => segment.text.trim().length > 0)
      .map((segment) => ({
        kind: "segment" as const,
        atMs: segment.start_ms,
        segment,
      })),
    ...notes.map((note) => ({
      kind: "note" as const,
      atMs: Math.round(note.offset_seconds * 1000),
      note,
    })),
    ...assets.map((asset) => ({
      kind: "asset" as const,
      atMs: Math.round(asset.offset_seconds * 1000),
      asset,
    })),
  ];
  return items.sort(
    (a, b) =>
      a.atMs - b.atMs ||
      KIND_ORDER[a.kind] - KIND_ORDER[b.kind] ||
      itemId(a) - itemId(b),
  );
};

/** The speakers a segment can be labelled with. */
export type SegmentSpeaker = "you" | "others";

/** A segment's speaker, or `null` when it is unset or not one we know. */
export const segmentSpeaker = (
  segment: MeetingSegment,
): SegmentSpeaker | null =>
  segment.speaker === "you" || segment.speaker === "others"
    ? segment.speaker
    : null;

/**
 * For each item, whether it is a segment whose speaker label should show:
 * the speaker is set and differs from the previous segment's, so a run of
 * segments from one speaker is labelled once.
 */
export const speakerLabelShown = (items: TimelineItem[]): boolean[] => {
  let previous: SegmentSpeaker | null = null;
  return items.map((item) => {
    if (item.kind !== "segment") return false;
    const speaker = segmentSpeaker(item.segment);
    const shown = speaker !== null && speaker !== previous;
    previous = speaker;
    return shown;
  });
};

/** Keep the items a filter shows; the order is unchanged. */
export const filterTimeline = (
  items: TimelineItem[],
  filter: TimelineFilter,
): TimelineItem[] => {
  if (filter === "all") return items;
  return items.filter((item) =>
    filter === "transcript" ? item.kind === "segment" : item.kind !== "segment",
  );
};
