import React, { useEffect, useState } from "react";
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
import { Button } from "../ui/Button";
import { Dropdown } from "../ui/Dropdown";
import {
  agentSystemErrorText,
  isOpenableUrl,
  openExternalUrl,
  sentOutcomeText,
} from "./agentSystemUtils";
import { useSendTarget } from "./useSendTarget";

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
  const target = useSendTarget(kind, localId);
  const {
    status,
    projects,
    projectsLoading,
    projectsError,
    loadProjects,
    preferredProjectId,
    sent,
    isSending,
    failed,
    ingestFailed,
    notReady,
  } = target;

  const [open, setOpen] = useState(false);
  const [projectId, setProjectId] = useState<string | null>(null);

  useEffect(() => {
    if (open) loadProjects();
  }, [open, loadProjects]);

  // Default to this item's last project, then the last project used.
  useEffect(() => {
    if (projectId === null && preferredProjectId) {
      setProjectId(preferredProjectId);
    }
  }, [projectId, preferredProjectId]);

  if (!status || !target.loaded) return null;

  const projectName = target.projectName(
    target.sendingProjectId ?? sent?.project_id,
  );

  const options = (projects ?? []).map((p) => ({
    value: p.id,
    label: p.project_knowledge_enabled
      ? t("agentSystem.send.knowledge", { name: p.name })
      : p.name,
  }));

  const doSend = async (id: string) => {
    const ok = await target.send(id);
    if (ok) setOpen(false);
  };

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
              {sentOutcomeText(t, sent)}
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
