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

/** Format a segment offset in milliseconds using the same clock as `formatDuration`. */
export const formatOffsetMs = (ms: number): string =>
  formatDuration(Math.floor(ms / 1000));

/**
 * Plain-text transcript for copying: one `[m:ss] text` line per non-empty
 * segment, in time order.
 */
export const buildTranscriptText = (segments: MeetingSegment[]): string =>
  [...segments]
    .sort((a, b) => a.start_ms - b.start_ms)
    .filter((seg) => seg.text.trim().length > 0)
    .map((seg) => `[${formatOffsetMs(seg.start_ms)}] ${seg.text.trim()}`)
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
