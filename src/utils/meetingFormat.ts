import type { MeetingSegment } from "@/bindings";

const pad = (n: number): string => String(n).padStart(2, "0");

/**
 * Format a duration in whole seconds as a clock: `m:ss` under an hour,
 * `h:mm:ss` from an hour on. Negative or non-finite input is treated as 0.
 */
export const formatDuration = (totalSecs: number): string => {
  const secs =
    Number.isFinite(totalSecs) && totalSecs > 0 ? Math.floor(totalSecs) : 0;
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
};

/**
 * A meeting's length for a meta line: whole minutes ("24 min") in the
 * reader's language, or seconds for a recording under a minute.
 */
export const formatDurationShort = (
  totalSecs: number,
  locale?: string,
): string => {
  const secs =
    Number.isFinite(totalSecs) && totalSecs > 0 ? Math.floor(totalSecs) : 0;
  const underAMinute = secs < 60;
  const value = underAMinute ? secs : Math.round(secs / 60);
  try {
    return new Intl.NumberFormat(locale, {
      style: "unit",
      unit: underAMinute ? "second" : "minute",
      unitDisplay: "short",
    }).format(value);
  } catch {
    // An unknown locale tag: the clock form needs no words.
    return formatDuration(secs);
  }
};

const sameDay = (a: Date, b: Date): boolean =>
  a.getFullYear() === b.getFullYear() &&
  a.getMonth() === b.getMonth() &&
  a.getDate() === b.getDate();

/**
 * When a meeting started, for a meta line: "Today, 2:00 pm", "Yesterday,
 * 9:30 am", then "Wed 25 Nov, 11:00 am" (with the year once it is not this
 * year), all in the reader's language. `startedAt` is Unix seconds.
 */
export const formatMeetingWhen = (
  startedAt: number,
  locale?: string,
  now: Date = new Date(),
): string => {
  const date = new Date(startedAt * 1000);
  if (Number.isNaN(date.getTime())) return "";
  try {
    const time = new Intl.DateTimeFormat(locale, {
      hour: "numeric",
      minute: "2-digit",
    }).format(date);
    const yesterday = new Date(now);
    yesterday.setDate(now.getDate() - 1);
    const daysAgo = sameDay(date, now)
      ? 0
      : sameDay(date, yesterday)
        ? 1
        : null;
    let day: string;
    if (daysAgo !== null) {
      // "today" / "yesterday" in the reader's language, capitalised.
      const word = new Intl.RelativeTimeFormat(locale, {
        numeric: "auto",
      }).format(-daysAgo, "day");
      day = word.charAt(0).toLocaleUpperCase(locale) + word.slice(1);
    } else {
      day = new Intl.DateTimeFormat(locale, {
        weekday: "short",
        day: "numeric",
        month: "short",
        year: date.getFullYear() === now.getFullYear() ? undefined : "numeric",
      }).format(date);
    }
    return `${day}, ${time}`;
  } catch {
    // An unknown locale tag: fall back to the runtime's own format.
    return date.toLocaleString();
  }
};

/** Format a segment offset in milliseconds using the same clock as `formatDuration`. */
export const formatOffsetMs = (ms: number): string =>
  formatDuration(Math.floor(ms / 1000));

/**
 * Plain-text transcript for copying: one `[m:ss] text` line per non-empty
 * segment, in time order, led by `Label: ` when `speakerLabel` names the
 * segment's speaker.
 */
export const buildTranscriptText = (
  segments: MeetingSegment[],
  speakerLabel: (
    speaker: string,
    segment: MeetingSegment,
  ) => string | null = () => null,
): string =>
  [...segments]
    .sort((a, b) => a.start_ms - b.start_ms)
    .filter((seg) => seg.text.trim().length > 0)
    .map((seg) => {
      const label = seg.speaker ? speakerLabel(seg.speaker, seg) : null;
      const who = label ? `${label}: ` : "";
      return `[${formatOffsetMs(seg.start_ms)}] ${who}${seg.text.trim()}`;
    })
    .join("\n");

/**
 * Seconds elapsed in a running meeting. Prefers the wall-clock start time
 * (survives the window being reopened); falls back to the backend's
 * `elapsed_secs` plus the time since that status was received.
 */
export const computeElapsedSecs = (
  nowMs: number,
  startedAt: number | null,
  elapsedSecs: number,
  receivedAtMs: number,
): number => {
  if (startedAt !== null) {
    return Math.max(0, Math.floor(nowMs / 1000 - startedAt));
  }
  return Math.max(0, elapsedSecs + Math.floor((nowMs - receivedAtMs) / 1000));
};
