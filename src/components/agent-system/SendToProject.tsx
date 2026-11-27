import React, { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  Check,
  ExternalLink,
  Loader2,
  RefreshCw,
  RotateCcw,
  Send,
  X,
} from "lucide-react";
import type { AgentSystemTranscriptKind } from "@/bindings";
import {
  STATUS_INGEST_FAILED,
  sentKey,
  useAgentSystemStore,
} from "@/stores/agentSystemStore";
import { Button } from "../ui/Button";
import { Dropdown } from "../ui/Dropdown";
import {
  agentSystemErrorText,
  isOpenableUrl,
  openExternalUrl,
} from "./agentSystemUtils";

interface SendToProjectProps {
  kind: AgentSystemTranscriptKind;
  localId: number;
  disabled?: boolean;
}

/**
 * "Send to project" for one meeting or dictation: project picker, send
 * status (sending, sent with a link, failed with retry). Re-sending the same
 * item updates the same Agent System transcript.
 */
export const SendToProject: React.FC<SendToProjectProps> = ({
  kind,
  localId,
  disabled = false,
}) => {
  const { t } = useTranslation();
  const key = sentKey(kind, localId);
  const status = useAgentSystemStore((s) => s.status);
  const projects = useAgentSystemStore((s) => s.projects);
  const projectsLoading = useAgentSystemStore((s) => s.projectsLoading);
  const projectsError = useAgentSystemStore((s) => s.projectsError);
  const sentLoaded = useAgentSystemStore((s) => s.sentLoaded);
  const sent = useAgentSystemStore((s) => s.sent[key]);
  const sending = useAgentSystemStore((s) => s.sending[key]);
  const refreshStatus = useAgentSystemStore((s) => s.refreshStatus);
  const loadSent = useAgentSystemStore((s) => s.loadSent);
  const loadProjects = useAgentSystemStore((s) => s.loadProjects);
  const send = useAgentSystemStore((s) => s.send);

  const [open, setOpen] = useState(false);
  const [projectId, setProjectId] = useState<string | null>(null);

  // Status and sent records are shared by every entry; load them once.
  useEffect(() => {
    if (useAgentSystemStore.getState().status === null) refreshStatus();
    if (!useAgentSystemStore.getState().sentLoaded) loadSent();
  }, [refreshStatus, loadSent]);

  useEffect(() => {
    if (open) loadProjects();
  }, [open, loadProjects]);

  // Default to this item's last project, then the last project used.
  useEffect(() => {
    if (projectId !== null || !projects) return;
    const preferred = [sent?.project_id, status?.last_project_id].find(
      (id) => id && projects.some((p) => p.id === id),
    );
    if (preferred) setProjectId(preferred);
  }, [projects, projectId, sent?.project_id, status?.last_project_id]);

  const projectName = useMemo(() => {
    const id = sending?.projectId ?? sent?.project_id;
    return projects?.find((p) => p.id === id)?.name ?? id ?? "";
  }, [projects, sending?.projectId, sent?.project_id]);

  if (!status || !sentLoaded) return null;

  const options = (projects ?? []).map((p) => ({
    value: p.id,
    label: p.project_knowledge_enabled
      ? t("agentSystem.send.knowledge", { name: p.name })
      : p.name,
  }));

  const isSending = sending?.state === "sending";
  const failed = sending?.state === "failed" ? sending : null;
  const ingestFailed = sent?.status === STATUS_INGEST_FAILED;

  const doSend = async (id: string) => {
    const ok = await send(kind, localId, id);
    if (ok) setOpen(false);
  };

  const notReady = !status.paired || status.blocked_by_policy;

  return (
    <div className="flex flex-col gap-2 text-xs">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="secondary"
          size="sm"
          onClick={() => setOpen((v) => !v)}
          disabled={disabled || isSending}
          className="flex items-center gap-1"
        >
          <Send width={12} height={12} />
          <span>
            {sent
              ? t("agentSystem.send.sendAgain")
              : t("agentSystem.send.button")}
          </span>
        </Button>

        {isSending && (
          <span className="flex items-center gap-1 text-mid-gray">
            <Loader2 width={12} height={12} className="animate-spin" />
            {t("agentSystem.send.sending")}
          </span>
        )}

        {!isSending && !failed && sent && (
          <span className="flex flex-wrap items-center gap-1 text-text/70">
            {ingestFailed ? (
              <AlertTriangle
                width={12}
                height={12}
                className="text-amber-400"
              />
            ) : (
              <Check width={12} height={12} className="text-logo-primary" />
            )}
            <span>
              {t("agentSystem.send.sentTo", { project: projectName })}
            </span>
            <span className={ingestFailed ? "text-amber-400" : "text-mid-gray"}>
              {ingestFailed
                ? t("agentSystem.send.ingestFailed")
                : sent.project_knowledge
                  ? t("agentSystem.send.addedToKnowledge")
                  : t("agentSystem.send.storedAsTranscript")}
            </span>
            {isOpenableUrl(sent.url) && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => openExternalUrl(sent.url)}
                className="flex items-center gap-1"
              >
                <ExternalLink width={12} height={12} />
                <span>{t("agentSystem.send.open")}</span>
              </Button>
            )}
          </span>
        )}

        {failed && (
          <span className="flex flex-wrap items-center gap-1 text-red-400">
            <span>
              {t("agentSystem.send.failed", {
                error: agentSystemErrorText(t, failed.error),
              })}
            </span>
            {!notReady && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => doSend(failed.projectId)}
                className="flex items-center gap-1"
              >
                <RotateCcw width={12} height={12} />
                <span>{t("agentSystem.send.retry")}</span>
              </Button>
            )}
          </span>
        )}
      </div>

      {open && (
        <div className="flex flex-col gap-2 rounded-lg border border-mid-gray/20 p-3">
          {notReady ? (
            <p className="text-mid-gray">
              {status.blocked_by_policy
                ? t("agentSystem.settings.blockedByPolicy")
                : t("agentSystem.send.notConnected")}
            </p>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <Dropdown
                  options={options}
                  selectedValue={projectId}
                  onSelect={setProjectId}
                  placeholder={
                    projectsLoading
                      ? t("agentSystem.send.loadingProjects")
                      : projects && projects.length === 0
                        ? t("agentSystem.send.noProjects")
                        : t("agentSystem.send.selectProject")
                  }
                  disabled={projectsLoading || isSending}
                  className="flex-1 min-w-48"
                />
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => loadProjects(true)}
                  disabled={projectsLoading}
                  title={t("agentSystem.send.reloadProjects")}
                >
                  <RefreshCw
                    width={12}
                    height={12}
                    className={projectsLoading ? "animate-spin" : undefined}
                  />
                </Button>
                <Button
                  variant="primary"
                  size="md"
                  onClick={() => projectId && doSend(projectId)}
                  disabled={!projectId || isSending}
                >
                  {isSending
                    ? t("agentSystem.send.sending")
                    : t("agentSystem.send.send")}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setOpen(false)}
                  title={t("agentSystem.send.close")}
                >
                  <X width={12} height={12} />
                </Button>
              </div>
              {projectsError && (
                <p className="text-red-400">
                  {agentSystemErrorText(t, projectsError)}
                </p>
              )}
              {sent && (
                <p className="text-mid-gray">
                  {t("agentSystem.send.updatedNote")}
                </p>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
};
