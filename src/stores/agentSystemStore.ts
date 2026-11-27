import { create } from "zustand";
import {
  commands,
  type AgentSystemError,
  type AgentSystemProject,
  type AgentSystemSendOptions,
  type AgentSystemSentItem,
  type AgentSystemStatus,
  type AgentSystemTranscriptKind,
} from "@/bindings";

export const sentKey = (kind: AgentSystemTranscriptKind, localId: number) =>
  `${kind}:${localId}`;

export type SendState =
  | { state: "sending"; projectId: string }
  | { state: "failed"; projectId: string; error: AgentSystemError };

/** Errors after which the local pairing is gone and the status must reload. */
const PAIRING_LOST: AgentSystemError[] = ["device_revoked", "not_paired"];

/** Server status for a transcript that was saved but could not be added to
 * Project Knowledge (`502 ingest_failed`). */
export const STATUS_INGEST_FAILED = "ingest_failed";

/** Rust errors arrive as codes; anything unexpected becomes `internal`. */
export const toAgentSystemError = (error: unknown): AgentSystemError =>
  typeof error === "string" ? (error as AgentSystemError) : "internal";

interface AgentSystemStore {
  status: AgentSystemStatus | null;
  projects: AgentSystemProject[] | null;
  projectsLoading: boolean;
  projectsError: AgentSystemError | null;
  sent: Record<string, AgentSystemSentItem>;
  sentLoaded: boolean;
  sending: Record<string, SendState>;

  refreshStatus: () => Promise<void>;
  setStatus: (status: AgentSystemStatus) => void;
  loadProjects: (force?: boolean) => Promise<void>;
  loadSent: () => Promise<void>;
  /** `options` choose a meeting's notes and screenshots; omitted sends all. */
  send: (
    kind: AgentSystemTranscriptKind,
    localId: number,
    projectId: string,
    options?: AgentSystemSendOptions,
  ) => Promise<boolean>;
}

export const useAgentSystemStore = create<AgentSystemStore>()((set, get) => ({
  status: null,
  projects: null,
  projectsLoading: false,
  projectsError: null,
  sent: {},
  sentLoaded: false,
  sending: {},

  refreshStatus: async () => {
    try {
      const status = await commands.agentSystemGetStatus();
      get().setStatus(status);
    } catch (error) {
      console.error("Failed to load Agent System status:", error);
    }
  },

  setStatus: (status) => {
    const previous = get().status;
    set({ status });
    if (!previous) return;
    const pairingChanged =
      previous.paired !== status.paired ||
      previous.server_url !== status.server_url;
    if (pairingChanged) {
      // Projects and sent records belong to the old pairing or server; the
      // backend drops or hides them, so reload rather than show stale links.
      // Failed-send messages stay so a revoked device is still explained.
      set({ projects: null, projectsError: null });
      void get().loadSent();
    }
  },

  loadProjects: async (force = false) => {
    const { status, projects, projectsLoading } = get();
    if (!status?.paired || projectsLoading) return;
    if (projects !== null && !force) return;
    set({ projectsLoading: true, projectsError: null });
    try {
      const result = await commands.agentSystemListProjects();
      if (result.status === "ok") {
        set({ projects: result.data });
      } else {
        const error = toAgentSystemError(result.error);
        set({ projectsError: error });
        if (PAIRING_LOST.includes(error)) await get().refreshStatus();
      }
    } catch (error) {
      console.error("Failed to load Agent System projects:", error);
      set({ projectsError: "internal" });
    } finally {
      set({ projectsLoading: false });
    }
  },

  loadSent: async () => {
    try {
      const items = await commands.agentSystemGetSentItems();
      const sent: Record<string, AgentSystemSentItem> = {};
      for (const item of items) sent[sentKey(item.kind, item.local_id)] = item;
      set({ sent, sentLoaded: true });
    } catch (error) {
      console.error("Failed to load sent Agent System items:", error);
    }
  },

  send: async (kind, localId, projectId, options) => {
    const key = sentKey(kind, localId);
    if (get().sending[key]?.state === "sending") return false;
    set((s) => ({
      sending: { ...s.sending, [key]: { state: "sending", projectId } },
    }));
    let error: AgentSystemError | null = null;
    try {
      const result = await commands.agentSystemSend(
        kind,
        localId,
        projectId,
        options ?? null,
      );
      if (result.status === "ok") {
        set((s) => {
          const sending = { ...s.sending };
          delete sending[key];
          return {
            sending,
            sent: { ...s.sent, [key]: result.data },
            status: s.status
              ? { ...s.status, last_project_id: projectId }
              : s.status,
          };
        });
        return true;
      }
      error = toAgentSystemError(result.error);
    } catch (e) {
      console.error("Failed to send to Agent System:", e);
      error = "internal";
    }
    const failed = error ?? "internal";
    set((s) => ({
      sending: {
        ...s.sending,
        [key]: { state: "failed", projectId, error: failed },
      },
    }));
    if (PAIRING_LOST.includes(failed)) await get().refreshStatus();
    if (failed === "project_not_found") {
      // The project was deleted or archived since the list was loaded. The
      // backend stops preselecting it; refresh the picker to match.
      set((s) => ({
        status:
          s.status && s.status.last_project_id === projectId
            ? { ...s.status, last_project_id: null }
            : s.status,
      }));
      await get().loadProjects(true);
    }
    return false;
  },
}));
