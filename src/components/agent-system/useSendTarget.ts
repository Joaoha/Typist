import { useCallback, useEffect, useMemo } from "react";
import type { AgentSystemTranscriptKind } from "@/bindings";
import {
  STATUS_INGEST_FAILED,
  sentKey,
  useAgentSystemStore,
} from "@/stores/agentSystemStore";

/**
 * Everything a "send this to a project" control needs for one meeting or
 * dictation: the connection, the project list, where the item was last sent
 * and the state of a send in progress. Shared by the inline `SendToProject`
 * control and the meeting send dialog so both pick, send and report the
 * same way.
 */
export const useSendTarget = (
  kind: AgentSystemTranscriptKind,
  localId: number,
) => {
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

  // Status and sent records are shared by every entry; load them once.
  useEffect(() => {
    if (useAgentSystemStore.getState().status === null) refreshStatus();
    if (!useAgentSystemStore.getState().sentLoaded) loadSent();
  }, [refreshStatus, loadSent]);

  // This item's last project, then the last project used for anything.
  const preferredProjectId = useMemo(
    () =>
      [sent?.project_id, status?.last_project_id].find(
        (id) => id && projects?.some((p) => p.id === id),
      ) ?? null,
    [projects, sent?.project_id, status?.last_project_id],
  );

  /** A project's name, or its id while the list has not loaded. */
  const projectName = useCallback(
    (id: string | null | undefined): string =>
      projects?.find((p) => p.id === id)?.name ?? id ?? "",
    [projects],
  );

  return {
    status,
    /** False until the connection and the sent records are known. */
    loaded: status !== null && sentLoaded,
    /** Sending is not possible: not connected, or switched off by policy. */
    notReady: !status?.paired || status.blocked_by_policy,
    projects,
    projectsLoading,
    projectsError,
    loadProjects,
    preferredProjectId,
    projectName,
    sent,
    isSending: sending?.state === "sending",
    failed: sending?.state === "failed" ? sending : null,
    sendingProjectId: sending?.projectId ?? null,
    ingestFailed: sent?.status === STATUS_INGEST_FAILED,
    send: useCallback(
      (projectId: string, options?: Parameters<typeof send>[3]) =>
        send(kind, localId, projectId, options),
      [send, kind, localId],
    ),
  };
};
