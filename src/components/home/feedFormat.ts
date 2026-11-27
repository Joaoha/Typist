import type { HistoryEntry } from "@/bindings";

/** Local calendar day of a Unix timestamp (seconds), as `YYYY-MM-DD`. */
export const localDayKey = (timestampSecs: number): string => {
  const d = new Date(timestampSecs * 1000);
  return dateKey(d);
};

/** `YYYY-MM-DD` for a local `Date`. */
export const dateKey = (d: Date): string => {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
};

/** Parses `YYYY-MM-DD` as a local date (not UTC midnight). */
export const parseDateKey = (key: string): Date => {
  const [y, m, d] = key.split("-").map((part) => parseInt(part, 10));
  return new Date(y, (m || 1) - 1, d || 1);
};

export interface DayGroup {
  key: string;
  entries: HistoryEntry[];
}

/** Groups entries (already newest first) into consecutive local days. */
export const groupByDay = (entries: HistoryEntry[]): DayGroup[] => {
  const groups: DayGroup[] = [];
  for (const entry of entries) {
    const key = localDayKey(entry.timestamp);
    const last = groups[groups.length - 1];
    if (last && last.key === key) {
      last.entries.push(entry);
    } else {
      groups.push({ key, entries: [entry] });
    }
  }
  return groups;
};

/** "today", "yesterday" or a formatted date for a day key. */
export const describeDay = (
  key: string,
  locale: string,
  now: Date = new Date(),
): { kind: "today" | "yesterday" | "date"; label: string } => {
  const today = dateKey(now);
  const yesterdayDate = new Date(now);
  yesterdayDate.setDate(now.getDate() - 1);
  if (key === today) return { kind: "today", label: "" };
  if (key === dateKey(yesterdayDate)) return { kind: "yesterday", label: "" };
  const date = parseDateKey(key);
  const sameYear = date.getFullYear() === now.getFullYear();
  const label = new Intl.DateTimeFormat(locale, {
    weekday: "long",
    month: "long",
    day: "numeric",
    ...(sameYear ? {} : { year: "numeric" }),
  }).format(date);
  return { kind: "date", label };
};

/** Short local time, e.g. "2:34 pm". */
export const formatTime = (timestampSecs: number, locale: string): string =>
  new Intl.DateTimeFormat(locale, {
    hour: "numeric",
    minute: "2-digit",
  }).format(new Date(timestampSecs * 1000));

/** Compact number, e.g. 1.2K, 3.4M. */
export const formatCompact = (value: number, locale: string): string =>
  new Intl.NumberFormat(locale, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(value);
