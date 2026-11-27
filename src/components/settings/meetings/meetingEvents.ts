import { listen } from "@tauri-apps/api/event";
import type { MeetingAsset, MeetingSegment, MeetingStatus } from "@/bindings";

// Emitted with plain `app.emit` by the backend (not tauri-specta events), so
// they are not part of the generated `events` object in bindings.ts.
export const MEETING_STATUS_EVENT = "meeting-status-changed";
export const MEETING_SEGMENT_EVENT = "meeting-segment";

export const listenMeetingStatus = (cb: (status: MeetingStatus) => void) =>
  listen<MeetingStatus>(MEETING_STATUS_EVENT, (event) => cb(event.payload));

export const listenMeetingSegment = (cb: (segment: MeetingSegment) => void) =>
  listen<MeetingSegment>(MEETING_SEGMENT_EVENT, (event) => cb(event.payload));

/** Insert a segment keeping time order and ignoring duplicates (same start). */
export const mergeSegment = (
  segments: MeetingSegment[],
  segment: MeetingSegment,
): MeetingSegment[] => {
  if (segments.some((s) => s.start_ms === segment.start_ms)) return segments;
  return [...segments, segment].sort((a, b) => a.start_ms - b.start_ms);
};

// Screenshots taken during a meeting (button or shortcut).
export const MEETING_ASSET_EVENT = "meeting-asset-added";

export const listenMeetingAsset = (cb: (asset: MeetingAsset) => void) =>
  listen<MeetingAsset>(MEETING_ASSET_EVENT, (event) => cb(event.payload));

export { mergeAsset } from "@/utils/meetingTimeline";
