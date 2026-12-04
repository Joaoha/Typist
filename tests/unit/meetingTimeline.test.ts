import { describe, expect, test } from "bun:test";
import type {
  MeetingAsset,
  MeetingAttendee,
  MeetingNote,
  MeetingSegment,
  MeetingSpeaker,
} from "../../src/bindings";
import {
  buildTimeline,
  filterTimeline,
  findSegmentSpeaker,
  otherAttendees,
  segmentSpeakerKey,
  speakerLabelShown,
  speakerName,
  mergeAsset,
  mergeNote,
  replaceAsset,
  type TimelineItem,
} from "../../src/utils/meetingTimeline";

const seg = (start_ms: number, text: string): MeetingSegment => ({
  id: 0,
  meeting_id: 1,
  start_ms,
  end_ms: start_ms + 1000,
  text,
  speaker: null,
  speaker_id: null,
});

const said = (
  start_ms: number,
  text: string,
  speaker: string,
): MeetingSegment => ({ ...seg(start_ms, text), speaker });

const shot = (id: number, offset_seconds: number): MeetingAsset => ({
  id,
  meeting_id: 1,
  kind: "screenshot",
  file_path: `/m/1/${id}.png`,
  mime: "image/png",
  title: null,
  caption: null,
  annotated: false,
  offset_seconds,
  created_at: 0,
});

const note = (id: number, offset_seconds: number): MeetingNote => ({
  id,
  meeting_id: 1,
  text: `note ${id}`,
  offset_seconds,
  created_at: 0,
  updated_at: 0,
});

const label = (i: TimelineItem): string =>
  i.kind === "segment"
    ? `s${i.atMs}`
    : i.kind === "note"
      ? `n${i.note.id}@${i.atMs}`
      : `a${i.asset.id}@${i.atMs}`;

describe("mergeAsset", () => {
  test("keeps time order and ignores duplicates", () => {
    const a = mergeAsset([], shot(2, 30));
    const b = mergeAsset(a, shot(1, 5));
    expect(b.map((x) => x.id)).toEqual([1, 2]);
    expect(mergeAsset(b, shot(2, 30))).toBe(b);
  });
});

describe("mergeNote", () => {
  test("keeps time order and ignores duplicates", () => {
    const a = mergeNote([], note(2, 30));
    const b = mergeNote(a, note(1, 5));
    const c = mergeNote(b, note(3, 30));
    expect(c.map((x) => x.id)).toEqual([1, 2, 3]);
    expect(mergeNote(c, note(2, 30))).toBe(c);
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
        i.kind === "segment"
          ? `s${i.atMs}`
          : i.kind === "asset"
            ? `a${i.asset.id}@${i.atMs}`
            : "unexpected",
      ),
    ).toEqual(["s0", "a7@30400", "s60000", "a8@60000"]);
  });

  test("interleaves notes with segments and screenshots by offset", () => {
    const items = buildTimeline(
      [seg(0, "hello"), seg(60_000, "bye")],
      [shot(7, 30.4), shot(8, 60)],
      [note(3, 80), note(1, 12.5), note(4, 60), note(2, 60)],
    );
    // At the same offset: what was said, then notes (oldest first), then
    // the screenshot.
    expect(items.map(label)).toEqual([
      "s0",
      "n1@12500",
      "a7@30400",
      "s60000",
      "n2@60000",
      "n4@60000",
      "a8@60000",
      "n3@80000",
    ]);
  });

  test("notes are optional and can stand alone", () => {
    expect(buildTimeline([seg(0, "hello")], []).map(label)).toEqual(["s0"]);
    expect(buildTimeline([], [], [note(1, 2)]).map(label)).toEqual(["n1@2000"]);
  });

  test("is empty without content", () => {
    expect(buildTimeline([], [])).toEqual([]);
    expect(buildTimeline([], [], [])).toEqual([]);
  });
});

describe("filterTimeline", () => {
  const items = buildTimeline(
    [seg(0, "hello"), seg(60_000, "bye")],
    [shot(7, 30)],
    [note(1, 10)],
  );

  test("everything keeps every item", () => {
    expect(filterTimeline(items, "all")).toBe(items);
  });

  test("transcript keeps only what was said", () => {
    expect(filterTimeline(items, "transcript").map(label)).toEqual([
      "s0",
      "s60000",
    ]);
  });

  test("notes and screenshots keeps what the user added, in order", () => {
    expect(filterTimeline(items, "mine").map(label)).toEqual([
      "n1@10000",
      "a7@30000",
    ]);
  });
});

describe("replaceAsset", () => {
  test("swaps in the edited screenshot and keeps the others", () => {
    const assets = [shot(1, 5), shot(2, 30)];
    const titled = { ...shot(2, 30), title: "Pricing table", annotated: true };
    const next = replaceAsset(assets, titled);
    expect(next.map((a) => a.title)).toEqual([null, "Pricing table"]);
    expect(next[0]).toBe(assets[0]);
    // An asset that is not listed is not added by an edit.
    expect(replaceAsset(assets, shot(9, 1)).map((a) => a.id)).toEqual([1, 2]);
  });
});

describe("speakerLabelShown", () => {
  test("labels the first segment of each run of one speaker", () => {
    const items = buildTimeline(
      [
        said(0, "hi", "you"),
        said(1_000, "still me", "you"),
        said(1_000, "hello", "others"),
        said(5_000, "me again", "you"),
        seg(9_000, "unknown"),
        said(9_500, "back", "you"),
      ],
      [],
      [note(3, 6)],
    );
    expect(items.map((i) => i.kind)).toEqual([
      "segment",
      "segment",
      "segment",
      "segment",
      "note",
      "segment",
      "segment",
    ]);
    // A note between segments does not break a speaker's run; an unset
    // speaker is never labelled but does end the run.
    expect(speakerLabelShown(items)).toEqual([
      true,
      false,
      true,
      true,
      false,
      false,
      true,
    ]);
  });

  test("mic-only meetings show no labels", () => {
    const items = buildTimeline([seg(0, "a"), seg(1_000, "b")], []);
    expect(speakerLabelShown(items)).toEqual([false, false]);
  });
});

describe("speaker names", () => {
  const speaker = (
    id: number,
    key: string,
    display_name: string | null,
  ): MeetingSpeaker => ({
    id,
    meeting_id: 1,
    key,
    display_name,
    source: display_name ? "calendar" : "system",
    email: null,
  });
  const speakers = [
    speaker(1, "you", null),
    speaker(2, "others", "Priya Shah"),
    speaker(3, "voice:2", null),
  ];
  const labels = {
    you: "You",
    others: "Others",
    numbered: (n: string) => `Speaker ${n}`,
  };

  test("a segment's speaker is found by id, else by its channel", () => {
    const byId = { ...said(0, "a", "others"), speaker_id: 3 };
    expect(findSegmentSpeaker(byId, speakers)?.key).toBe("voice:2");
    // A live segment that arrived without its speaker id.
    expect(findSegmentSpeaker(said(0, "b", "others"), speakers)?.id).toBe(2);
    expect(findSegmentSpeaker(seg(0, "c"), speakers)).toBeNull();
    expect(segmentSpeakerKey(said(0, "d", "you"), [])).toBe("you");
  });

  test("names fall back to the default label for the key", () => {
    expect(speakerName("others", speakers[1], labels)).toBe("Priya Shah");
    expect(speakerName("you", speakers[0], labels)).toBe("You");
    expect(speakerName("voice:2", speakers[2], labels)).toBe("Speaker 2");
    expect(speakerName("caption:Lee Chan", null, labels)).toBe("Lee Chan");
  });

  test("runs are grouped by speaker, not by channel", () => {
    const items = buildTimeline(
      [
        { ...said(0, "a", "others"), speaker_id: 2 },
        { ...said(1_000, "b", "others"), speaker_id: 3 },
        { ...said(2_000, "c", "others"), speaker_id: 3 },
      ],
      [],
    );
    expect(
      speakerLabelShown(items, (s) => segmentSpeakerKey(s, speakers)),
    ).toEqual([true, true, false]);
  });

  test("other attendees leave out the user and those who declined", () => {
    const attendee = (
      name: string,
      response: string | null,
      is_self = false,
    ): MeetingAttendee => ({
      id: 0,
      meeting_id: 1,
      name,
      email: null,
      is_organizer: false,
      response,
      is_self,
    });
    const names = otherAttendees([
      attendee("Sam", "accepted", true),
      attendee("Priya", "tentative"),
      attendee("Lee", "Declined"),
      attendee(" ", null),
    ]).map((a) => a.name);
    expect(names).toEqual(["Priya"]);
  });
});
