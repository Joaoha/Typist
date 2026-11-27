import type { DayActivity } from "@/bindings";
import { dateKey, parseDateKey } from "../home/feedFormat";

export interface HeatmapCell {
  date: string;
  words: number;
  /** 0 (none) to 4 (busiest). */
  level: number;
  /** False for padding days after `today` in the final week. */
  inRange: boolean;
}

/** Number of week columns shown (a year, plus the current week). */
export const HEATMAP_WEEKS = 53;

/** Intensity level for a day relative to the busiest day. */
export const levelFor = (words: number, max: number): number => {
  if (words <= 0 || max <= 0) return 0;
  const ratio = words / max;
  if (ratio > 0.75) return 4;
  if (ratio > 0.5) return 3;
  if (ratio > 0.25) return 2;
  return 1;
};

/**
 * A GitHub-style grid: `HEATMAP_WEEKS` columns of 7 days (Sunday first),
 * ending with the week that contains `today`.
 */
export const buildHeatmap = (
  activity: DayActivity[],
  today: string,
): HeatmapCell[][] => {
  const byDate = new Map(activity.map((d) => [d.date, d.words]));
  const max = activity.reduce((m, d) => Math.max(m, d.words), 0);
  const end = parseDateKey(today);
  const start = new Date(end);
  start.setDate(end.getDate() - end.getDay() - (HEATMAP_WEEKS - 1) * 7);

  const weeks: HeatmapCell[][] = [];
  const cursor = new Date(start);
  for (let w = 0; w < HEATMAP_WEEKS; w++) {
    const week: HeatmapCell[] = [];
    for (let d = 0; d < 7; d++) {
      const key = dateKey(cursor);
      const inRange = cursor.getTime() <= end.getTime();
      const words = inRange ? (byDate.get(key) ?? 0) : 0;
      week.push({ date: key, words, level: levelFor(words, max), inRange });
      cursor.setDate(cursor.getDate() + 1);
    }
    weeks.push(week);
  }
  return weeks;
};
