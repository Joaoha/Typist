import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { confirm } from "@/hooks/useConfirm";
import { toast } from "sonner";
import { Pencil, SquarePen, Trash2 } from "lucide-react";
import { commands, type MeetingNote } from "@/bindings";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";

/** The backend rejects longer notes; the fields stop at the same length. */
export const NOTE_MAX_CHARS = 10_000;

/** Called with the changed note, or `null` when the note `id` was deleted. */
export type NoteChangeHandler = (note: MeetingNote | null, id: number) => void;

interface AddNoteInputProps {
  meetingId: number;
  onAdded: (note: MeetingNote) => void;
  placeholder: string;
  disabled?: boolean;
  className?: string;
}

/**
 * The single field that adds a note on Enter. The backend picks the time:
 * the elapsed time while the meeting records, the end of it afterwards.
 */
export const AddNoteInput: React.FC<AddNoteInputProps> = ({
  meetingId,
  onAdded,
  placeholder,
  disabled = false,
  className = "",
}) => {
  const { t } = useTranslation();
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const add = async () => {
    const text = draft.trim();
    if (!text || saving) return;
    setSaving(true);
    try {
      const result = await commands.addMeetingNote(meetingId, text, null);
      if (result.status === "ok") {
        setDraft("");
        onAdded(result.data);
      } else {
        toast.error(
          t("settings.meetings.notes.addError", { error: result.error }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.notes.addError", { error: String(error) }),
      );
    } finally {
      setSaving(false);
    }
  };

  return (
    <Input
      type="text"
      data-testid="note-input"
      value={draft}
      maxLength={NOTE_MAX_CHARS}
      onChange={(e) => setDraft(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          add();
        }
      }}
      placeholder={placeholder}
      aria-label={placeholder}
      readOnly={saving}
      disabled={disabled}
      className={`w-full ${className}`}
    />
  );
};

interface MeetingNoteRowProps {
  note: MeetingNote;
  /** Enables editing and deleting in place. */
  onChanged?: NoteChangeHandler;
}

/**
 * One of the user's own notes: the accent pencil marks it as theirs. With
 * `onChanged` it can be edited and deleted where it stands.
 */
export const MeetingNoteRow: React.FC<MeetingNoteRowProps> = ({
  note,
  onChanged,
}) => {
  const { t } = useTranslation();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);

  const save = async () => {
    const text = draft.trim();
    if (!text || busy) return;
    if (text === note.text) {
      setEditing(false);
      return;
    }
    setBusy(true);
    try {
      const result = await commands.updateMeetingNote(note.id, text);
      if (result.status === "ok") {
        setEditing(false);
        onChanged?.(result.data, note.id);
      } else {
        toast.error(
          t("settings.meetings.notes.saveError", { error: result.error }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.notes.saveError", { error: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    const confirmed = await confirm({
      title: t("settings.meetings.notes.deleteTitle"),
      message: t("settings.meetings.notes.deleteConfirm"),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    setBusy(true);
    try {
      const result = await commands.deleteMeetingNote(note.id);
      if (result.status === "ok") {
        onChanged?.(null, note.id);
      } else {
        toast.error(
          t("settings.meetings.notes.deleteError", { error: result.error }),
        );
      }
    } catch (error) {
      toast.error(
        t("settings.meetings.notes.deleteError", { error: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  };

  if (editing) {
    return (
      <div className="flex items-start gap-2.5">
        <Pencil
          size={14}
          className="mt-2 shrink-0 text-accent-ink"
          aria-hidden="true"
        />
        <div className="flex min-w-0 flex-1 flex-col items-start gap-2">
          <textarea
            data-testid="note-edit"
            value={draft}
            autoFocus
            maxLength={NOTE_MAX_CHARS}
            rows={Math.min(8, Math.max(2, draft.split("\n").length))}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                save();
              } else if (e.key === "Escape") {
                e.stopPropagation();
                setEditing(false);
              }
            }}
            aria-label={t("settings.meetings.notes.edit")}
            readOnly={busy}
            className="w-full resize-y rounded-[9px] border border-line bg-surface px-3 py-1.5 text-sm text-ink select-text hover:border-ink/30 focus:border-accent-ink focus:outline-none"
          />
          <div className="flex items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              onClick={save}
              disabled={busy || !draft.trim()}
            >
              {t("settings.meetings.detail.save")}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setEditing(false)}
              disabled={busy}
            >
              {t("settings.meetings.detail.cancel")}
            </Button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="group relative flex items-start gap-2.5">
      <Pencil
        size={14}
        className="mt-1 shrink-0 text-accent-ink"
        aria-hidden="true"
      />
      <p className="min-w-0 flex-1 font-semibold whitespace-pre-wrap break-words select-text">
        {note.text}
      </p>
      {onChanged && (
        // Over the end of the line rather than beside it, so a note keeps
        // the full width of a narrow column.
        <div className="absolute end-0 -top-1 flex items-center rounded-[7px] bg-surface text-muted opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              setDraft(note.text);
              setEditing(true);
            }}
            disabled={busy}
            title={t("settings.meetings.notes.edit")}
            aria-label={t("settings.meetings.notes.edit")}
          >
            <SquarePen width={14} height={14} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={remove}
            disabled={busy}
            title={t("settings.meetings.notes.delete")}
            aria-label={t("settings.meetings.notes.delete")}
          >
            <Trash2 width={14} height={14} />
          </Button>
        </div>
      )}
    </div>
  );
};
