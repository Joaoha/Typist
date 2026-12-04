import React, { useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  Check,
  ExternalLink,
  Loader2,
  RefreshCw,
  RotateCcw,
  Search,
  Send,
} from "lucide-react";
import type {
  AgentSystemError,
  AgentSystemProject,
  AgentSystemSendPrompt,
} from "@/bindings";
import { sentKey, useAgentSystemStore } from "@/stores/agentSystemStore";
import { useDialogFocus } from "@/hooks/useDialogFocus";
import { formatDurationShort } from "@/utils/meetingFormat";
import { Mark } from "../brand/Mark";
import { Alert } from "../ui/Alert";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import {
  agentSystemErrorText,
  isOpenableUrl,
  openExternalUrl,
  sentOutcomeText,
  serverDisplayName,
} from "./agentSystemUtils";
import { useSendTarget } from "./useSendTarget";

interface SendMeetingDialogProps {
  /** The meeting on offer: its id, title, length and what it holds. */
  meeting: AgentSystemSendPrompt;
  /**
   * Shown because a recording just stopped, rather than because the user
   * asked to send. Adds "Don't ask again" and words the way out as "Not now".
   */
  afterMeeting?: boolean;
  /** Not now, Cancel, Escape, or Done after a send. Nothing is sent. */
  onClose: () => void;
  /** "Don't ask again" (after-meeting prompt only). */
  onNeverAsk?: () => void;
}

/** A square tick, as the "what to include" boxes in the design. */
const Tick: React.FC<{ on: boolean; locked?: boolean }> = ({ on, locked }) => (
  <span
    aria-hidden="true"
    className={`flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-[5px] ${
      on ? "bg-accent" : "shadow-[inset_0_0_0_1.5px_var(--line)]"
    } ${locked ? "opacity-55" : ""}`}
  >
    {on && <Check size={13} strokeWidth={3} className="text-on-accent" />}
  </span>
);

interface IncludeToggleProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled: boolean;
  testId: string;
  children: React.ReactNode;
}

const IncludeToggle: React.FC<IncludeToggleProps> = ({
  checked,
  onChange,
  disabled,
  testId,
  children,
}) => (
  <button
    type="button"
    role="checkbox"
    aria-checked={checked}
    data-testid={testId}
    disabled={disabled}
    onClick={() => onChange(!checked)}
    className="flex cursor-pointer items-center gap-2 rounded-[5px] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-ink/60 disabled:cursor-not-allowed disabled:opacity-50"
  >
    <Tick on={checked} />
    {children}
  </button>
);

/**
 * "Send this meeting to <host>?": pick a project, choose whether the notes
 * and screenshots go with the transcript, and send. The dialog stays open
 * while sending and afterwards shows where the meeting went, or what went
 * wrong with a way to try again. Closing it never sends anything.
 */
export const SendMeetingDialog: React.FC<SendMeetingDialogProps> = ({
  meeting,
  afterMeeting = false,
  onClose,
  onNeverAsk,
}) => {
  const { t, i18n } = useTranslation();
  const target = useSendTarget("meeting", meeting.meeting_id);
  const {
    status,
    projects,
    projectsLoading,
    projectsError,
    loadProjects,
    preferredProjectId,
    notReady,
    isSending,
  } = target;
  const host = serverDisplayName(t, status);

  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  const [includeNotes, setIncludeNotes] = useState(meeting.note_count > 0);
  const [includeScreenshots, setIncludeScreenshots] = useState(
    meeting.screenshot_count > 0,
  );
  // What this dialog did, as opposed to an older send of the same meeting.
  const [done, setDone] = useState(false);
  const [error, setError] = useState<{
    code: AgentSystemError;
    projectId: string;
  } | null>(null);

  const titleId = useId();
  const descriptionId = useId();
  const listRef = useRef<HTMLDivElement>(null);
  const dialogRef = useDialogFocus<HTMLDivElement>(() => {
    if (!isSending) onClose();
  });

  useEffect(() => {
    if (!notReady) loadProjects();
  }, [notReady, loadProjects]);

  // The last project used comes first and starts selected.
  const ordered = useMemo<AgentSystemProject[]>(() => {
    if (!projects) return [];
    const last = status?.last_project_id;
    return [...projects].sort(
      (a, b) => Number(b.id === last) - Number(a.id === last),
    );
  }, [projects, status?.last_project_id]);

  useEffect(() => {
    if (picked === null && preferredProjectId) setPicked(preferredProjectId);
  }, [picked, preferredProjectId]);

  const needle = query.trim().toLowerCase();
  const shown = needle
    ? ordered.filter((p) => p.name.toLowerCase().includes(needle))
    : ordered;
  const pickedProject = projects?.find((p) => p.id === picked) ?? null;

  const submit = async () => {
    if (!pickedProject || isSending) return;
    const projectId = pickedProject.id;
    setError(null);
    const ok = await target.send(projectId, {
      include_notes: includeNotes,
      include_screenshots: includeScreenshots,
    });
    if (ok) {
      setDone(true);
      return;
    }
    const failed =
      useAgentSystemStore.getState().sending[
        sentKey("meeting", meeting.meeting_id)
      ];
    setError({
      code: failed?.state === "failed" ? failed.error : "internal",
      projectId,
    });
  };

  // Arrow keys move the choice through the visible projects, as radios do.
  const moveChoice = (from: string | null, step: number | "first" | "last") => {
    if (shown.length === 0) return;
    const index = shown.findIndex((p) => p.id === from);
    const next =
      step === "first"
        ? 0
        : step === "last"
          ? shown.length - 1
          : index === -1
            ? 0
            : (index + step + shown.length) % shown.length;
    setPicked(shown[next].id);
    listRef.current
      ?.querySelector<HTMLElement>(`[data-project-id="${next}"]`)
      ?.focus();
  };

  const onListKeyDown = (event: React.KeyboardEvent) => {
    const steps: Record<string, number | "first" | "last"> = {
      ArrowDown: 1,
      ArrowRight: 1,
      ArrowUp: -1,
      ArrowLeft: -1,
      Home: "first",
      End: "last",
    };
    const step = steps[event.key];
    if (step === undefined) return;
    event.preventDefault();
    moveChoice(picked, step);
  };

  const sent = done ? target.sent : undefined;
  // One radio is in the tab order: the chosen one, else the first shown.
  const tabStop = shown.some((p) => p.id === picked) ? picked : shown[0]?.id;
  const retrying = error !== null && error.projectId === picked;

  const view = sent
    ? "sent"
    : status === null
      ? "loading"
      : notReady
        ? "notReady"
        : "choose";

  // Each view swaps the controls, so put focus on its starting control.
  useEffect(() => {
    dialogRef.current?.querySelector<HTMLElement>("[data-autofocus]")?.focus();
  }, [view, dialogRef]);

  let body: React.ReactNode;
  if (view === "loading") {
    body = (
      <>
        <h2 id={titleId} className="ty-display mt-4 text-[21px]">
          {t("agentSystem.prompt.title", { name: host })}
        </h2>
        <p
          id={descriptionId}
          className="mt-1 flex items-center gap-2 text-muted"
        >
          <Loader2 size={14} className="animate-spin" />
          {t("agentSystem.send.loadingProjects")}
        </p>
      </>
    );
  } else if (sent) {
    const project = target.projectName(sent.project_id);
    body = (
      <>
        <h2 id={titleId} className="ty-display mt-4 text-[21px]">
          {t("agentSystem.send.sentTo", { project })}
        </h2>
        <p
          id={descriptionId}
          data-testid="send-prompt-outcome"
          className="mt-1 flex items-center gap-2 text-muted"
        >
          {target.ingestFailed ? (
            <AlertTriangle
              size={15}
              className="shrink-0 text-amber-600 dark:text-amber-400"
            />
          ) : (
            <Check size={15} className="shrink-0 text-accent-ink" />
          )}
          {sentOutcomeText(t, sent)}
        </p>
        <div className="mt-6 flex items-center justify-end gap-2">
          {isOpenableUrl(sent.url) && (
            <Button
              variant="secondary"
              data-testid="send-prompt-open"
              onClick={() => openExternalUrl(sent.url)}
            >
              <ExternalLink size={14} />
              {t("agentSystem.prompt.openIn", { name: host })}
            </Button>
          )}
          <Button
            variant="primary"
            data-autofocus
            data-testid="send-prompt-done"
            onClick={onClose}
          >
            {t("agentSystem.prompt.done")}
          </Button>
        </div>
      </>
    );
  } else if (notReady) {
    body = (
      <>
        <h2 id={titleId} className="ty-display mt-4 text-[21px]">
          {t("agentSystem.prompt.title", { name: host })}
        </h2>
        <p id={descriptionId} className="mt-1 text-muted">
          {status?.blocked_by_policy
            ? t("agentSystem.settings.blockedByPolicy")
            : t("agentSystem.send.notConnected")}
        </p>
        <div className="mt-6 flex justify-end">
          <Button variant="secondary" data-autofocus onClick={onClose}>
            {t("agentSystem.send.close")}
          </Button>
        </div>
      </>
    );
  } else {
    body = (
      <>
        <h2 id={titleId} className="ty-display mt-4 text-[21px]">
          {t("agentSystem.prompt.title", { name: host })}
        </h2>
        <p id={descriptionId} className="mt-1 text-muted">
          {t("agentSystem.prompt.description", {
            title: meeting.title.trim() || t("settings.meetings.untitled"),
            duration: formatDurationShort(meeting.duration_secs, i18n.language),
          })}
          {target.sent && ` ${t("agentSystem.send.updatedNote")}`}
        </p>

        <div className="relative mt-5">
          <Search
            size={14}
            className="pointer-events-none absolute start-3 top-1/2 -translate-y-1/2 text-muted"
          />
          <Input
            type="search"
            data-autofocus
            data-testid="send-prompt-search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                moveChoice(null, "first");
              } else if (e.key === "Enter") {
                e.preventDefault();
                if (shown.length === 1) setPicked(shown[0].id);
              }
            }}
            placeholder={t("agentSystem.prompt.findProject")}
            aria-label={t("agentSystem.prompt.findProject")}
            disabled={isSending}
            className="w-full ps-8 [&::-webkit-search-cancel-button]:hidden"
          />
        </div>

        <div
          ref={listRef}
          role="radiogroup"
          aria-label={t("agentSystem.prompt.projects")}
          onKeyDown={onListKeyDown}
          className="mt-2 h-[168px] overflow-y-auto"
        >
          {shown.map((p, index) => {
            const hints = [
              p.id === status?.last_project_id
                ? t("agentSystem.prompt.lastUsed")
                : null,
              p.project_knowledge_enabled
                ? t("agentSystem.prompt.knowledge")
                : null,
            ].filter(Boolean);
            return (
              <button
                key={p.id}
                type="button"
                role="radio"
                aria-checked={p.id === picked}
                tabIndex={p.id === tabStop ? 0 : -1}
                data-testid="send-prompt-project"
                data-project-id={index}
                disabled={isSending}
                onClick={() => setPicked(p.id)}
                className="flex h-10 w-full cursor-pointer items-center gap-3 rounded-lg px-2 text-start hover:bg-wash focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent-ink/60 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <span
                  aria-hidden="true"
                  className={`h-4 w-4 shrink-0 rounded-full ${
                    p.id === picked
                      ? "shadow-[inset_0_0_0_5px_var(--accent)]"
                      : "shadow-[inset_0_0_0_1.5px_var(--line)]"
                  }`}
                />
                <span className="min-w-0 flex-1 truncate font-medium">
                  {p.name}
                </span>
                {hints.length > 0 && (
                  <span className="shrink-0 text-[12.5px] text-muted">
                    {hints.join(" · ")}
                  </span>
                )}
              </button>
            );
          })}
          {shown.length === 0 && (
            <div className="flex h-10 items-center gap-2 px-2 text-muted">
              {projectsLoading ? (
                <>
                  <Loader2 size={14} className="animate-spin" />
                  {t("agentSystem.send.loadingProjects")}
                </>
              ) : projectsError ? (
                <>
                  <span className="min-w-0 flex-1">
                    {agentSystemErrorText(t, projectsError)}
                  </span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => loadProjects(true)}
                  >
                    <RefreshCw size={12} />
                    {t("agentSystem.send.reloadProjects")}
                  </Button>
                </>
              ) : needle ? (
                t("agentSystem.prompt.noMatch", { query: query.trim() })
              ) : (
                t("agentSystem.send.noProjects")
              )}
            </div>
          )}
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-x-5 gap-y-2 border-t border-line pt-4">
          <span
            role="checkbox"
            aria-checked="true"
            aria-disabled="true"
            className="flex items-center gap-2"
          >
            <Tick on locked />
            {t("settings.meetings.detail.transcriptTitle")}
          </span>
          <IncludeToggle
            checked={includeNotes}
            onChange={setIncludeNotes}
            disabled={isSending || meeting.note_count === 0}
            testId="send-prompt-notes"
          >
            {t("meetingsPage.noteCount", { count: meeting.note_count })}
          </IncludeToggle>
          <IncludeToggle
            checked={includeScreenshots}
            onChange={setIncludeScreenshots}
            disabled={isSending || meeting.screenshot_count === 0}
            testId="send-prompt-screenshots"
          >
            {t("meetingsPage.screenshotCount", {
              count: meeting.screenshot_count,
            })}
          </IncludeToggle>
        </div>

        {error && (
          <div data-testid="send-prompt-error" role="alert">
            <Alert variant="error" className="mt-4">
              {t("agentSystem.send.failed", {
                error: agentSystemErrorText(t, error.code),
              })}
            </Alert>
          </div>
        )}

        <div className="mt-6 flex items-center justify-between">
          {afterMeeting && onNeverAsk ? (
            <Button
              variant="ghost"
              data-testid="send-prompt-never"
              onClick={onNeverAsk}
              disabled={isSending}
              className="-ms-3 text-muted"
            >
              {t("agentSystem.prompt.dontAskAgain")}
            </Button>
          ) : (
            <span />
          )}
          <div className="flex min-w-0 gap-2">
            <Button
              variant="secondary"
              data-testid="send-prompt-not-now"
              onClick={onClose}
              disabled={isSending}
            >
              {afterMeeting
                ? t("agentSystem.prompt.notNow")
                : t("agentSystem.pairing.cancel")}
            </Button>
            <Button
              variant="primary"
              data-testid="send-prompt-send"
              onClick={submit}
              disabled={!pickedProject || isSending}
              className="min-w-0"
            >
              {isSending ? (
                <Loader2 size={15} className="shrink-0 animate-spin" />
              ) : retrying ? (
                <RotateCcw size={15} className="shrink-0" />
              ) : (
                <Send size={15} className="shrink-0" />
              )}
              <span className="truncate">
                {isSending
                  ? t("agentSystem.send.sending")
                  : retrying
                    ? t("agentSystem.send.retry")
                    : pickedProject
                      ? t("agentSystem.prompt.sendTo", {
                          name: pickedProject.name,
                        })
                      : t("agentSystem.send.send")}
              </span>
            </Button>
          </div>
        </div>
      </>
    );
  }

  return (
    <div
      data-testid="send-prompt"
      className="fixed inset-0 z-[60] flex items-center justify-center bg-black/35 p-4 dark:bg-black/60"
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={descriptionId}
        tabIndex={-1}
        className="max-h-full w-[476px] max-w-full overflow-y-auto rounded-2xl border border-line bg-surface p-6 shadow-2xl focus:outline-none"
      >
        <Mark size={34} />
        {body}
      </div>
    </div>
  );
};

export default SendMeetingDialog;
