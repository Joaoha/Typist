import { describe, expect, test } from "bun:test";
import type { HistoryEntry } from "../../src/bindings";
import {
  dateKey,
  describeDay,
  groupByDay,
  parseDateKey,
} from "../../src/components/home/feedFormat";
import {
  HEATMAP_WEEKS,
  buildHeatmap,
  levelFor,
} from "../../src/components/insights/heatmap";

const entryAt = (id: number, date: Date): HistoryEntry => ({
  id,
  file_name: `typist-${id}.wav`,
  timestamp: Math.floor(date.getTime() / 1000),
  saved: false,
  title: "",
  transcription_text: "text",
  post_processed_text: null,
  post_process_prompt: null,
  post_process_requested: false,
  duration_ms: null,
  app_name: null,
});

describe("feed grouping", () => {
  test("groups consecutive entries by local day", () => {
    const groups = groupByDay([
      entryAt(3, new Date(2027, 0, 15, 18, 0)),
      entryAt(2, new Date(2027, 0, 15, 9, 0)),
      entryAt(1, new Date(2027, 0, 14, 23, 59)),
    ]);
    expect(groups.map((g) => g.key)).toEqual(["2027-01-15", "2027-01-14"]);
    expect(groups[0].entries.map((e) => e.id)).toEqual([3, 2]);
  });

  test("labels today and yesterday", () => {
    const now = new Date(2027, 0, 15, 12, 0);
    expect(describeDay("2027-01-15", "en", now).kind).toBe("today");
    expect(describeDay("2027-01-14", "en", now).kind).toBe("yesterday");
    const older = describeDay("2027-01-10", "en", now);
    expect(older.kind).toBe("date");
    expect(older.label).toContain("January");
  });

  test("date keys round-trip as local dates", () => {
    expect(dateKey(parseDateKey("2027-03-09"))).toBe("2027-03-09");
  });
});

describe("heatmap", () => {
  test("levels scale with the busiest day", () => {
    expect(levelFor(0, 100)).toBe(0);
    expect(levelFor(10, 100)).toBe(1);
    expect(levelFor(40, 100)).toBe(2);
    expect(levelFor(60, 100)).toBe(3);
    expect(levelFor(100, 100)).toBe(4);
  });

  test("ends on the week containing today, Sunday first", () => {
    // 2027-01-15 is a Friday.
    const weeks = buildHeatmap(
      [
        { date: "2027-01-15", dictations: 2, words: 50 },
        { date: "2027-01-10", dictations: 1, words: 10 },
      ],
      "2027-01-15",
    );
    expect(weeks).toHaveLength(HEATMAP_WEEKS);
    const last = weeks[weeks.length - 1];
    expect(last[0].date).toBe("2027-01-10");
    expect(last[0].words).toBe(10);
    expect(last[5].date).toBe("2027-01-15");
    expect(last[5].level).toBe(4);
    expect(last[6].inRange).toBe(false);
    expect(parseDateKey(weeks[0][0].date).getDay()).toBe(0);
  });
});
