import type { TFunction } from "i18next";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AgentSystemError,
  AgentSystemSentItem,
  AgentSystemStatus,
} from "@/bindings";
import { STATUS_INGEST_FAILED } from "@/stores/agentSystemStore";

/** What became of a sent transcript on the server, in the reader's words. */
export const sentOutcomeText = (
  t: TFunction,
  sent: AgentSystemSentItem,
): string =>
  sent.status === STATUS_INGEST_FAILED
    ? t("agentSystem.send.ingestFailed")
    : sent.project_knowledge
      ? t("agentSystem.send.addedToKnowledge")
      : t("agentSystem.send.storedAsTranscript");

const LOOPBACK_HOSTS = ["localhost", "127.0.0.1", "[::1]"];

/** Only https links (or plain http to this computer) are opened. */
export const isOpenableUrl = (url: string): boolean => {
  try {
    const parsed = new URL(url);
    return (
      parsed.protocol === "https:" ||
      (parsed.protocol === "http:" && LOOPBACK_HOSTS.includes(parsed.hostname))
    );
  } catch {
    return false;
  }
};

/** Open a server-provided link in the browser. Returns false if refused. */
export const openExternalUrl = async (url: string): Promise<boolean> => {
  if (!isOpenableUrl(url)) return false;
  try {
    await openUrl(url);
    return true;
  } catch (error) {
    console.error("Failed to open link:", error);
    return false;
  }
};

export const serverDisplayName = (
  t: TFunction,
  status: AgentSystemStatus | null,
): string => status?.brand_name ?? t("agentSystem.defaultServerName");

export const agentSystemErrorText = (
  t: TFunction,
  error: AgentSystemError,
): string =>
  t(`agentSystem.errors.${error}`, {
    defaultValue: t("agentSystem.errors.internal"),
  });
