import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Check, Loader2, RotateCcw } from "lucide-react";
import {
  commands,
  type MeetingAttendee,
  type MeetingPeople,
  type MeetingSpeaker,
} from "@/bindings";
import { otherAttendees } from "@/utils/meetingTimeline";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";

/**
 * Rename a speaker: pick an attendee or type a name. Resolves `true` once
 * the name is saved.
 */
export type SpeakerRenameHandler = (
  speakerId: number,
  name: string | null,
  email: string | null,
) => Promise<boolean>;

/**
 * Save a speaker's name (`null` resets it). Returns the meeting's people as
 * stored now, or `null` after telling the user it failed.
 */
export const saveSpeakerName = async (
  speakerId: number,
  name: string | null,
  email: string | null,
  errorText: (error: string) => string,
): Promise<MeetingPeople | null> => {
  try {
    const result = await commands.renameMeetingSpeaker(speakerId, name, email);
    if (result.status === "ok") return result.data;
    toast.error(errorText(result.error));
  } catch (error) {
    console.error("Failed to rename speaker:", error);
    toast.error(errorText(String(error)));
  }
  return null;
};

/**
 * "With: A, B, C" for the page header: who else was invited to the
 * meeting's calendar event. Nothing when no one was.
 */
export const MeetingAttendeesLine: React.FC<{
  attendees: MeetingAttendee[];
}> = ({ attendees }) => {
  const { t } = useTranslation();
  const names = otherAttendees(attendees).map((a) => a.name.trim());
  if (names.length === 0) return null;
  const text = t("settings.meetings.speaker.with", {
    names: names.join(", "),
  });
  return (
    <span
      data-testid="meeting-attendees"
      className="min-w-0 truncate"
      title={text}
    >
      {text}
    </span>
  );
};

interface SpeakerLabelProps {
  /** The speaker's key (`you`, `others`, `voice:1`, ...). */
  speakerKey: string;
  /** The speaker's row, when the meeting has one for it. */
  speaker: MeetingSpeaker | null;
  /** The name shown. */
  label: string;
  attendees: MeetingAttendee[];
  /** Absent where speakers cannot be renamed. */
  onRename?: SpeakerRenameHandler;
}

/**
 * Who said a transcript line: the user in the accent colour, everyone else
 * muted. Clicking it opens a small picker to name the speaker, which names
 * every line that speaker said.
 */
export const SpeakerLabel: React.FC<SpeakerLabelProps> = ({
  speakerKey,
  speaker,
  label,
  attendees,
  onRename,
}) => {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const tone = speakerKey === "you" ? "text-accent-ink" : "text-muted";

  if (!speaker || !onRename) {
    return (
      <span
        data-testid="segment-speaker"
        data-speaker={speakerKey}
        className={`mr-2 font-medium ${tone}`}
      >
        {label}
      </span>
    );
  }

  return (
    <span className="relative mr-2 inline-block">
      <button
        type="button"
        data-testid="segment-speaker"
        data-speaker={speakerKey}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={t("settings.meetings.speaker.rename")}
        onClick={() => setOpen((v) => !v)}
        className={`cursor-pointer rounded-[4px] font-medium underline-offset-4 hover:underline focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-ink/60 ${tone}`}
      >
        {label}
      </button>
      {open && (
        <SpeakerPicker
          speaker={speaker}
          attendees={attendees}
          onRename={onRename}
          onClose={() => setOpen(false)}
        />
      )}
    </span>
  );
};

interface SpeakerPickerProps {
  speaker: MeetingSpeaker;
  attendees: MeetingAttendee[];
  onRename: SpeakerRenameHandler;
  onClose: () => void;
}

const SpeakerPicker: React.FC<SpeakerPickerProps> = ({
  speaker,
  attendees,
  onRename,
  onClose,
}) => {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    // The label that opened the picker toggles it itself, so a press on it
    // is not an outside press.
    const onDown = (e: MouseEvent) => {
      const container = ref.current?.parentElement ?? ref.current;
      if (container && !container.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [onClose]);

  const apply = async (name: string | null, email: string | null) => {
    setSaving(true);
    const saved = await onRename(speaker.id, name, email);
    setSaving(false);
    if (saved) onClose();
  };

  // The user's own speaker can be matched to the user's own invite; the
  // others to everyone else who did not decline.
  const choices = attendees.filter(
    (a) =>
      a.name.trim().length > 0 &&
      (a.response ?? "").trim().toLowerCase() !== "declined" &&
      (speaker.key === "you" ? a.is_self : !a.is_self),
  );
  const current = speaker.display_name?.trim() ?? "";

  return (
    <div
      ref={ref}
      role="dialog"
      aria-label={t("settings.meetings.speaker.pickerTitle")}
      data-testid="speaker-picker"
      className="absolute start-0 top-full z-50 mt-1 w-72 rounded-[9px] border border-line bg-surface p-1 font-normal text-ink shadow-lg"
    >
      <p className="ty-eyebrow px-2 pt-1.5 pb-1">
        {t("settings.meetings.speaker.pickerTitle")}
      </p>
      {choices.length > 0 && (
        <ul className="max-h-48 overflow-y-auto">
          {choices.map((a) => (
            <li key={a.id}>
              <button
                type="button"
                data-testid="speaker-picker-attendee"
                disabled={saving}
                onClick={() => apply(a.name, a.email)}
                className="grid w-full cursor-pointer grid-cols-[minmax(0,1fr)_auto] items-center gap-2 rounded-md px-2 py-1.5 text-start hover:bg-wash disabled:cursor-default disabled:opacity-60"
              >
                <span className="min-w-0">
                  <span className="block truncate">{a.name}</span>
                  {a.email && (
                    <span className="block truncate text-[12px] text-muted">
                      {a.email}
                    </span>
                  )}
                </span>
                {current === a.name.trim() && (
                  <Check size={14} className="text-accent-ink" />
                )}
              </button>
            </li>
          ))}
        </ul>
      )}
      <form
        className="flex items-center gap-1.5 px-1 pt-1 pb-1"
        onSubmit={(e) => {
          e.preventDefault();
          const name = draft.trim();
          if (name) apply(name, null);
        }}
      >
        <Input
          type="text"
          variant="compact"
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          placeholder={t("settings.meetings.speaker.typeName")}
          aria-label={t("settings.meetings.speaker.typeName")}
          data-testid="speaker-picker-input"
          disabled={saving}
          className="min-w-0 flex-1"
        />
        <Button
          type="submit"
          variant="secondary"
          size="sm"
          disabled={saving || !draft.trim()}
          title={t("settings.meetings.speaker.save")}
          aria-label={t("settings.meetings.speaker.save")}
        >
          {saving ? (
            <Loader2 width={14} height={14} className="animate-spin" />
          ) : (
            <Check width={14} height={14} />
          )}
        </Button>
      </form>
      {current && (
        <button
          type="button"
          data-testid="speaker-picker-reset"
          disabled={saving}
          onClick={() => apply(null, null)}
          className="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-start text-muted hover:bg-wash disabled:cursor-default"
        >
          <RotateCcw size={13} />
          {t("settings.meetings.speaker.reset")}
        </button>
      )}
      <p className="px-2 pt-0.5 pb-1.5 text-[12px] text-muted">
        {t("settings.meetings.speaker.appliesToAll")}
      </p>
    </div>
  );
};
