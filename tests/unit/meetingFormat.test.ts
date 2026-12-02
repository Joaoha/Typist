import { describe, expect, test } from "bun:test";
import {
  buildTranscriptText,
  computeElapsedSecs,
  formatDuration,
  formatDurationShort,
  formatMeetingWhen,
  formatOffsetMs,
} from "../../src/utils/meetingFormat";

describe("formatDuration", () => {
  test("uses m:ss under an hour", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(9)).toBe("0:09");
    expect(formatDuration(65)).toBe("1:05");
    expect(formatDuration(3599)).toBe("59:59");
  });

  test("uses h:mm:ss from an hour on", () => {
    expect(formatDuration(3600)).toBe("1:00:00");
    expect(formatDuration(3725)).toBe("1:02:05");
  });

  test("clamps bad input to zero and floors fractions", () => {
    expect(formatDuration(-5)).toBe("0:00");
    expect(formatDuration(Number.NaN)).toBe("0:00");
    expect(formatDuration(61.9)).toBe("1:01");
  });
});

describe("formatDurationShort", () => {
  test("rounds to whole minutes from a minute on", () => {
    expect(formatDurationShort(60, "en")).toBe("1 min");
    expect(formatDurationShort(24 * 60 + 12, "en")).toBe("24 min");
    expect(formatDurationShort(95 * 60, "en")).toBe("95 min");
  });

  test("uses seconds under a minute and clamps bad input", () => {
    expect(formatDurationShort(42, "en")).toBe("42 sec");
    expect(formatDurationShort(-3, "en")).toBe("0 sec");
    expect(formatDurationShort(Number.NaN, "en")).toBe("0 sec");
  });

  test("falls back to the clock for an unusable locale", () => {
    expect(formatDurationShort(125, "not a locale")).toBe("2:05");
  });
});

describe("formatMeetingWhen", () => {
  // Local times, so the test does not depend on the machine's time zone.
  const now = new Date(2026, 10, 27, 16, 30);
  const at = (...parts: [number, number, number, number, number]) =>
    Math.floor(new Date(...parts).getTime() / 1000);
  // Some runtimes put a narrow no-break space before "pm"; NFKC makes it
  // an ordinary space.
  const when = (startedAt: number) =>
    formatMeetingWhen(startedAt, "en-AU", now).normalize("NFKC");

  test("names today and yesterday", () => {
    expect(when(at(2026, 10, 27, 14, 0))).toBe("Today, 2:00 pm");
    expect(when(at(2026, 10, 26, 9, 30))).toBe("Yesterday, 9:30 am");
  });

  test("gives the weekday and date before that", () => {
    expect(when(at(2026, 10, 25, 11, 0))).toBe("Wed, 25 Nov, 11:00 am");
  });

  test("adds the year once it is not this year", () => {
    expect(when(at(2025, 11, 24, 15, 15))).toBe("Wed, 24 Dec 2025, 3:15 pm");
  });

  test("is empty for a time that is not a date", () => {
    expect(formatMeetingWhen(Number.NaN, "en-AU", now)).toBe("");
  });
});

describe("formatOffsetMs", () => {
  test("converts milliseconds", () => {
    expect(formatOffsetMs(0)).toBe("0:00");
    expect(formatOffsetMs(25_999)).toBe("0:25");
    expect(formatOffsetMs(90_000)).toBe("1:30");
  });
});

describe("buildTranscriptText", () => {
  test("orders segments, prefixes offsets and skips empty ones", () => {
    const text = buildTranscriptText([
      {
        meeting_id: 1,
        start_ms: 30_000,
        end_ms: 55_000,
        text: " second ",
        speaker: null,
      },
      {
        meeting_id: 1,
        start_ms: 0,
        end_ms: 30_000,
        text: "first",
        speaker: null,
      },
      {
        meeting_id: 1,
        start_ms: 55_000,
        end_ms: 60_000,
        text: "   ",
        speaker: null,
      },
    ]);
    expect(text).toBe("[0:00] first\n[0:30] second");
  });

  test("leads each line with its speaker when one is set", () => {
    const label = (speaker: string) =>
      speaker === "you" ? "You" : speaker === "others" ? "Others" : null;
    const text = buildTranscriptText(
      [
        {
          meeting_id: 1,
          start_ms: 2_000,
          end_ms: 6_000,
          text: "sure",
          speaker: "others",
        },
        {
          meeting_id: 1,
          start_ms: 0,
          end_ms: 4_000,
          text: "ready?",
          speaker: "you",
        },
        {
          meeting_id: 1,
          start_ms: 7_000,
          end_ms: 8_000,
          text: "hm",
          speaker: null,
        },
      ],
      label,
    );
    expect(text).toBe("[0:00] You: ready?\n[0:02] Others: sure\n[0:07] hm");
  });
});

describe("computeElapsedSecs", () => {
  test("prefers the wall-clock start time", () => {
    expect(computeElapsedSecs(1_000_125_000, 1_000_000, 3, 0)).toBe(125);
  });

  test("falls back to elapsed_secs plus time since the status arrived", () => {
    expect(computeElapsedSecs(12_500, null, 40, 10_000)).toBe(42);
  });
});
