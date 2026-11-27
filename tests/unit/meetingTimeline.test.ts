import { describe, expect, test } from "bun:test";
import type { MeetingAsset, MeetingSegment } from "../../src/bindings";
import { buildTimeline, mergeAsset } from "../../src/utils/meetingTimeline";

const seg = (start_ms: number, text: string): MeetingSegment => ({
  meeting_id: 1,
  start_ms,
  end_ms: start_ms + 1000,
  text,
});

const shot = (id: number, offset_seconds: number): MeetingAsset => ({
  id,
  meeting_id: 1,
  kind: "screenshot",
  file_path: `/m/1/${id}.png`,
  mime: "image/png",
  caption: null,
  offset_seconds,
  created_at: 0,
});

describe("mergeAsset", () => {
  test("keeps time order and ignores duplicates", () => {
    const a = mergeAsset([], shot(2, 30));
    const b = mergeAsset(a, shot(1, 5));
    expect(b.map((x) => x.id)).toEqual([1, 2]);
    expect(mergeAsset(b, shot(2, 30))).toBe(b);
  });
});

describe("buildTimeline", () => {
  test("interleaves screenshots with segments by offset", () => {
    const items = buildTimeline(
      [seg(0, "hello"), seg(10_000, "  "), seg(60_000, "bye")],
      [shot(7, 30.4), shot(8, 60)],
    );
    expect(
      items.map((i) =>
        i.kind === "segment" ? `s${i.atMs}` : `a${i.asset.id}@${i.atMs}`,
      ),
    ).toEqual(["s0", "a7@30400", "s60000", "a8@60000"]);
  });

  test("is empty without content", () => {
    expect(buildTimeline([], [])).toEqual([]);
  });
});
