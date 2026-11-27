import type { MeetingAsset, MeetingSegment } from "@/bindings";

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

export type TimelineItem =
  | { kind: "segment"; atMs: number; segment: MeetingSegment }
  | { kind: "asset"; atMs: number; asset: MeetingAsset };

/**
 * Segments (non-empty ones) and assets in one time-ordered list. At the same
 * offset a segment comes before an asset.
 */
export const buildTimeline = (
  segments: MeetingSegment[],
  assets: MeetingAsset[],
): TimelineItem[] => {
  const items: TimelineItem[] = [
    ...segments
      .filter((segment) => segment.text.trim().length > 0)
      .map((segment) => ({
        kind: "segment" as const,
        atMs: segment.start_ms,
        segment,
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
      (a.kind === b.kind ? 0 : a.kind === "segment" ? -1 : 1),
  );
};
