import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { History, Plus, Trash2, X } from "lucide-react";
import { commands, type ScratchpadData, type ScratchpadNote } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";

/** Autosave after this long without typing. */
const SAVE_DELAY_MS = 500;
/** A version is snapshotted after this long without typing. */
const SNAPSHOT_DELAY_MS = 2500;

interface PendingSave {
  id: string;
  content: string;
}

const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const preview = (content: string): string => {
  const flat = content.replace(/\s+/g, " ").trim();
  return flat.length > 90 ? `${flat.slice(0, 90)}…` : flat;
};

const ScratchpadApp: React.FC = () => {
  const { t } = useTranslation();
  const [notes, setNotes] = useState<ScratchpadNote[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [showHistory, setShowHistory] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const saveTimer = useRef<number | null>(null);
  const snapshotTimer = useRef<number | null>(null);
  const pendingSave = useRef<PendingSave | null>(null);

  const direction = getLanguageDirection(i18n.language);
  const activeNote = notes.find((note) => note.id === activeId) ?? null;

  const applyData = useCallback((data: ScratchpadData) => {
    setNotes(data.notes);
    setActiveId(data.active_note_id);
  }, []);

  const flushSave = useCallback(async () => {
    if (saveTimer.current !== null) {
      window.clearTimeout(saveTimer.current);
      saveTimer.current = null;
    }
    const pending = pendingSave.current;
    if (!pending) return;
    pendingSave.current = null;
    const result = await commands.updateScratchpadNote(
      pending.id,
      pending.content,
    );
    if (result.status === "error") {
      setError(t("scratchpad.errors.save", { error: result.error }));
    } else {
      setError(null);
    }
    if (!pendingSave.current) setSaving(false);
  }, [t]);

  const takeSnapshot = useCallback(
    async (noteId: string) => {
      await flushSave();
      const result = await commands.snapshotScratchpadNote(noteId);
      if (result.status !== "ok" || !result.data) return;
      const fresh = await commands.getScratchpad();
      if (fresh.status !== "ok") return;
      const updated = fresh.data.notes.find((note) => note.id === noteId);
      if (!updated) return;
      // Only the version list is taken from the backend: the text may have
      // changed locally since the snapshot was requested.
      setNotes((current) =>
        current.map((note) =>
          note.id === noteId ? { ...note, versions: updated.versions } : note,
        ),
      );
    },
    [flushSave],
  );

  const updateContent = useCallback(
    (noteId: string, content: string) => {
      setNotes((current) =>
        current.map((note) =>
          note.id === noteId ? { ...note, content } : note,
        ),
      );
      pendingSave.current = { id: noteId, content };
      setSaving(true);
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(() => {
        void flushSave();
      }, SAVE_DELAY_MS);
      if (snapshotTimer.current !== null) {
        window.clearTimeout(snapshotTimer.current);
      }
      snapshotTimer.current = window.setTimeout(() => {
        void takeSnapshot(noteId);
      }, SNAPSHOT_DELAY_MS);
    },
    [flushSave, takeSnapshot],
  );

  // Load notes and the UI language when the window opens.
  useEffect(() => {
    syncLanguageFromSettings();
    commands
      .getScratchpad()
      .then((result) => {
        if (result.status === "ok") {
          applyData(result.data);
        } else {
          setError(t("scratchpad.errors.load", { error: result.error }));
        }
      })
      .catch((err) =>
        setError(t("scratchpad.errors.load", { error: errorText(err) })),
      );
  }, [applyData, t]);

  // Save before the window is hidden or reloaded.
  useEffect(() => {
    const onLeave = () => {
      void flushSave();
    };
    window.addEventListener("blur", onLeave);
    window.addEventListener("beforeunload", onLeave);
    return () => {
      window.removeEventListener("blur", onLeave);
      window.removeEventListener("beforeunload", onLeave);
    };
  }, [flushSave]);

  // Dictation while this window is focused arrives here instead of a paste.
  const insertText = (text: string) => {
    if (!activeNote) return;
    const textarea = textareaRef.current;
    const start = textarea?.selectionStart ?? activeNote.content.length;
    const end = textarea?.selectionEnd ?? start;
    const next =
      activeNote.content.slice(0, start) + text + activeNote.content.slice(end);
    updateContent(activeNote.id, next);
    const caret = start + text.length;
    window.requestAnimationFrame(() => {
      textareaRef.current?.focus();
      textareaRef.current?.setSelectionRange(caret, caret);
    });
  };
  const insertRef = useRef(insertText);
  insertRef.current = insertText;

  useEffect(() => {
    const unlisten = listen<string>("scratchpad-insert", (event) => {
      insertRef.current(event.payload);
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const selectNote = async (noteId: string) => {
    if (noteId === activeId) return;
    await flushSave();
    setActiveId(noteId);
    setConfirmingDelete(false);
    await commands.setActiveScratchpadNote(noteId);
  };

  const createNote = async () => {
    await flushSave();
    const result = await commands.createScratchpadNote();
    if (result.status === "ok") {
      setNotes((current) => [...current, result.data]);
      setActiveId(result.data.id);
      setRenamingId(null);
      window.requestAnimationFrame(() => textareaRef.current?.focus());
    } else {
      setError(t("scratchpad.errors.save", { error: result.error }));
    }
  };

  const deleteActiveNote = async () => {
    if (!activeNote) return;
    pendingSave.current = null;
    const result = await commands.deleteScratchpadNote(activeNote.id);
    setConfirmingDelete(false);
    if (result.status === "ok") {
      applyData(result.data);
    } else {
      setError(t("scratchpad.errors.save", { error: result.error }));
    }
  };

  const startRename = (note: ScratchpadNote) => {
    setRenamingId(note.id);
    setRenameValue(note.title);
  };

  const commitRename = async () => {
    const noteId = renamingId;
    if (!noteId) return;
    setRenamingId(null);
    const title = renameValue.trim();
    setNotes((current) =>
      current.map((note) => (note.id === noteId ? { ...note, title } : note)),
    );
    const result = await commands.renameScratchpadNote(noteId, title);
    if (result.status === "error") {
      setError(t("scratchpad.errors.save", { error: result.error }));
    }
  };

  const restoreVersion = async (versionId: string) => {
    if (!activeNote) return;
    await flushSave();
    const result = await commands.restoreScratchpadVersion(
      activeNote.id,
      versionId,
    );
    if (result.status === "ok") {
      setNotes((current) =>
        current.map((note) =>
          note.id === result.data.id ? result.data : note,
        ),
      );
    } else {
      setError(t("scratchpad.errors.save", { error: result.error }));
    }
  };

  const versions = activeNote ? [...activeNote.versions].reverse() : [];

  return (
    <div
      dir={direction}
      className="flex flex-col h-screen w-screen bg-background text-text"
    >
      <div className="flex items-center gap-1 px-2 pt-2 border-b border-mid-gray/20 overflow-x-auto">
        {notes.map((note) => {
          const isActive = note.id === activeId;
          return renamingId === note.id ? (
            <input
              key={note.id}
              autoFocus
              value={renameValue}
              maxLength={80}
              onChange={(e) => setRenameValue(e.target.value)}
              onBlur={() => void commitRename()}
              onKeyDown={(e) => {
                if (e.key === "Enter") void commitRename();
                if (e.key === "Escape") setRenamingId(null);
              }}
              className="px-2 py-1 text-sm rounded-t-md bg-logo-primary/20 border border-logo-primary outline-none w-32"
            />
          ) : (
            <button
              key={note.id}
              type="button"
              title={t("scratchpad.renameHint")}
              onClick={() => void selectNote(note.id)}
              onDoubleClick={() => startRename(note)}
              className={`px-3 py-1 text-sm rounded-t-md truncate max-w-[10rem] cursor-pointer ${
                isActive
                  ? "bg-logo-primary/30 font-medium"
                  : "hover:bg-mid-gray/15 opacity-80"
              }`}
            >
              {note.title || t("scratchpad.untitled")}
            </button>
          );
        })}
        <button
          type="button"
          onClick={() => void createNote()}
          title={t("scratchpad.newNote")}
          aria-label={t("scratchpad.newNote")}
          className="p-1 rounded-md hover:bg-mid-gray/15 cursor-pointer"
        >
          <Plus width={16} height={16} />
        </button>
        <div className="flex-1" />
        <button
          type="button"
          onClick={() => setShowHistory((open) => !open)}
          title={
            showHistory ? t("scratchpad.hideHistory") : t("scratchpad.history")
          }
          aria-label={t("scratchpad.history")}
          className={`p-1 rounded-md cursor-pointer ${
            showHistory ? "bg-logo-primary/30" : "hover:bg-mid-gray/15"
          }`}
        >
          <History width={16} height={16} />
        </button>
        <button
          type="button"
          onClick={() => setConfirmingDelete(true)}
          title={t("scratchpad.deleteNote")}
          aria-label={t("scratchpad.deleteNote")}
          disabled={!activeNote}
          className="p-1 rounded-md hover:bg-red-500/15 cursor-pointer disabled:opacity-40"
        >
          <Trash2 width={16} height={16} />
        </button>
      </div>

      {confirmingDelete && activeNote && (
        <div className="flex items-center gap-2 px-3 py-2 text-sm bg-red-500/10">
          <span className="flex-1">{t("scratchpad.confirmDelete")}</span>
          <button
            type="button"
            onClick={() => void deleteActiveNote()}
            className="px-2 py-0.5 rounded-md bg-red-500/80 text-white cursor-pointer"
          >
            {t("scratchpad.confirm")}
          </button>
          <button
            type="button"
            onClick={() => setConfirmingDelete(false)}
            className="px-2 py-0.5 rounded-md hover:bg-mid-gray/15 cursor-pointer"
          >
            {t("scratchpad.cancel")}
          </button>
        </div>
      )}

      <div className="flex flex-1 min-h-0">
        <textarea
          ref={textareaRef}
          value={activeNote?.content ?? ""}
          disabled={!activeNote}
          onChange={(e) =>
            activeNote && updateContent(activeNote.id, e.target.value)
          }
          placeholder={t("scratchpad.placeholder")}
          spellCheck
          className="flex-1 min-w-0 resize-none bg-transparent p-3 text-sm leading-6 outline-none"
        />
        {showHistory && (
          <div className="w-48 shrink-0 border-s border-mid-gray/20 overflow-y-auto">
            <div className="flex items-center justify-between px-2 py-1 border-b border-mid-gray/20">
              <span className="text-xs font-medium uppercase tracking-wide text-mid-gray">
                {t("scratchpad.history")}
              </span>
              <button
                type="button"
                onClick={() => setShowHistory(false)}
                aria-label={t("scratchpad.hideHistory")}
                className="p-0.5 rounded hover:bg-mid-gray/15 cursor-pointer"
              >
                <X width={14} height={14} />
              </button>
            </div>
            {versions.length === 0 ? (
              <p className="p-2 text-xs text-mid-gray">
                {t("scratchpad.noVersions")}
              </p>
            ) : (
              versions.map((version) => (
                <div
                  key={version.id}
                  className="px-2 py-2 border-b border-mid-gray/10 space-y-1"
                >
                  <div className="flex items-center justify-between gap-1">
                    <span className="text-xs font-medium">
                      {new Date(version.created_at).toLocaleString(
                        i18n.language,
                        { dateStyle: "short", timeStyle: "short" },
                      )}
                    </span>
                    {activeNote?.content === version.content ? (
                      <span className="text-xs text-mid-gray">
                        {t("scratchpad.current")}
                      </span>
                    ) : (
                      <button
                        type="button"
                        onClick={() => void restoreVersion(version.id)}
                        className="text-xs px-1.5 rounded bg-logo-primary/30 hover:bg-logo-primary/50 cursor-pointer"
                      >
                        {t("scratchpad.restore")}
                      </button>
                    )}
                  </div>
                  <p className="text-xs text-mid-gray break-words">
                    {preview(version.content)}
                  </p>
                </div>
              ))
            )}
          </div>
        )}
      </div>

      <div className="flex items-center justify-between px-3 py-1 text-xs text-mid-gray border-t border-mid-gray/20">
        <span className="truncate text-red-400">{error}</span>
        <span>{saving ? t("scratchpad.saving") : t("scratchpad.saved")}</span>
      </div>
    </div>
  );
};

export default ScratchpadApp;
