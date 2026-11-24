import { describe, expect, test } from "bun:test";
import {
  buildTranscriptText,
  computeElapsedSecs,
  formatDuration,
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
      { meeting_id: 1, start_ms: 30_000, end_ms: 55_000, text: " second " },
      { meeting_id: 1, start_ms: 0, end_ms: 30_000, text: "first" },
      { meeting_id: 1, start_ms: 55_000, end_ms: 60_000, text: "   " },
    ]);
    expect(text).toBe("[0:00] first\n[0:30] second");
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
