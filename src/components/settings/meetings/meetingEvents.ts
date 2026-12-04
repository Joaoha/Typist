import { listen } from "@tauri-apps/api/event";
import type {
  MeetingAsset,
  MeetingNote,
  MeetingPeople,
  MeetingSegment,
  MeetingStatus,
} from "@/bindings";

// Emitted with plain `app.emit` by the backend (not tauri-specta events), so
// they are not part of the generated `events` object in bindings.ts.
export const MEETING_STATUS_EVENT = "meeting-status-changed";
export const MEETING_SEGMENT_EVENT = "meeting-segment";
export const MEETING_PEOPLE_EVENT = "meeting-people-changed";

export const listenMeetingStatus = (cb: (status: MeetingStatus) => void) =>
  listen<MeetingStatus>(MEETING_STATUS_EVENT, (event) => cb(event.payload));

export const listenMeetingSegment = (cb: (segment: MeetingSegment) => void) =>
  listen<MeetingSegment>(MEETING_SEGMENT_EVENT, (event) => cb(event.payload));

/** A meeting's speakers, attendees or matched calendar event changed. */
export const listenMeetingPeople = (cb: (people: MeetingPeople) => void) =>
  listen<MeetingPeople>(MEETING_PEOPLE_EVENT, (event) => cb(event.payload));

/**
 * Insert a segment keeping time order and ignoring duplicates (same start
 * and speaker). The microphone and the system audio are transcribed
 * separately, so two segments can start at the same time.
 */
export const mergeSegment = (
  segments: MeetingSegment[],
  segment: MeetingSegment,
): MeetingSegment[] => {
  if (segment.id && segments.some((s) => s.id === segment.id)) return segments;
  const speaker = segment.speaker ?? null;
  if (
    segments.some(
      (s) => s.start_ms === segment.start_ms && (s.speaker ?? null) === speaker,
    )
  )
    return segments;
  return [...segments, segment].sort((a, b) => a.start_ms - b.start_ms);
};

// Screenshots taken during a meeting (button or shortcut).
export const MEETING_ASSET_EVENT = "meeting-asset-added";

export const listenMeetingAsset = (cb: (asset: MeetingAsset) => void) =>
  listen<MeetingAsset>(MEETING_ASSET_EVENT, (event) => cb(event.payload));

// A screenshot whose title, caption or annotations changed (in the
// screenshot editor window, or here), and one that was deleted.
export const MEETING_ASSET_UPDATED_EVENT = "meeting-asset-updated";
export const MEETING_ASSET_REMOVED_EVENT = "meeting-asset-removed";

export const listenMeetingAssetUpdated = (cb: (asset: MeetingAsset) => void) =>
  listen<MeetingAsset>(MEETING_ASSET_UPDATED_EVENT, (event) =>
    cb(event.payload),
  );

export const listenMeetingAssetRemoved = (
  cb: (removed: { id: number; meeting_id: number }) => void,
) =>
  listen<{ id: number; meeting_id: number }>(
    MEETING_ASSET_REMOVED_EVENT,
    (event) => cb(event.payload),
  );

// A note the user typed. Fires on add only: edits and deletions are applied
// by the view that made them.
export const MEETING_NOTE_EVENT = "meeting-note-added";

export const listenMeetingNote = (cb: (note: MeetingNote) => void) =>
  listen<MeetingNote>(MEETING_NOTE_EVENT, (event) => cb(event.payload));

export { mergeAsset, mergeNote, replaceAsset } from "@/utils/meetingTimeline";
