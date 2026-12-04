import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { confirm } from "@/hooks/useConfirm";
import { toast } from "sonner";
import { Copy, ExternalLink, Loader2, LogOut, RefreshCw } from "lucide-react";
import {
  commands,
  type AgentSystemAfterMeeting,
  type AgentSystemError,
  type AgentSystemPairing,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { formatDateTime } from "@/utils/dateFormat";
import {
  toAgentSystemError,
  useAgentSystemStore,
} from "@/stores/agentSystemStore";
import { Button } from "../ui/Button";
import { SettingsGroup } from "../ui/SettingsGroup";
import {
  agentSystemErrorText,
  openExternalUrl,
  serverDisplayName,
} from "./agentSystemUtils";

/** Poll interval used until the server suggests one (`pollIntervalMs`). */
const DEFAULT_POLL_INTERVAL_MS = 3000;
/** Back-off after a transient (network, rate limit) poll failure. */
const RETRY_INTERVAL_MS = 8000;
const TRANSIENT_ERRORS: AgentSystemError[] = [
  "network",
  "timeout",
  "rate_limited",
  "server_error",
];

type Phase =
  | { kind: "idle" }
  | { kind: "starting" }
  | { kind: "waiting"; pairing: AgentSystemPairing }
  | { kind: "expired" }
  | { kind: "denied" };

const PairingPanel: React.FC<{ serverName: string }> = ({ serverName }) => {
  const { t } = useTranslation();
  const setStatus = useAgentSystemStore((s) => s.setStatus);
  const loadProjects = useAgentSystemStore((s) => s.loadProjects);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [error, setError] = useState<AgentSystemError | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const timer = useRef<number | null>(null);
  const pollInterval = useRef(DEFAULT_POLL_INTERVAL_MS);
  const active = useRef(true);

  const stopPolling = useCallback(() => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
  }, []);

  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      stopPolling();
      commands.agentSystemCancelPairing().catch(() => {});
    };
  }, [stopPolling]);

  const poll = useCallback(async () => {
    timer.current = null;
    if (!active.current) return;
    setNow(Date.now());
    let next = pollInterval.current;
    try {
      const result = await commands.agentSystemPollPairing();
      if (!active.current) return;
      if (result.status === "ok") {
        const { state, status } = result.data;
        if (state === "approved") {
          if (status) setStatus(status);
          setPhase({ kind: "idle" });
          toast.success(
            t("agentSystem.pairing.connected", { name: serverName }),
          );
          loadProjects(true);
          return;
        }
        if (state === "expired" || state === "denied") {
          setPhase({ kind: state });
          return;
        }
        setError(null);
      } else {
        const code = toAgentSystemError(result.error);
        if (!TRANSIENT_ERRORS.includes(code)) {
          setError(code);
          setPhase({ kind: "idle" });
          return;
        }
        setError(code);
        next = Math.max(RETRY_INTERVAL_MS, pollInterval.current);
      }
    } catch (e) {
      console.error("Pairing poll failed:", e);
      next = Math.max(RETRY_INTERVAL_MS, pollInterval.current);
    }
    if (active.current) {
      timer.current = window.setTimeout(poll, next);
    }
  }, [loadProjects, serverName, setStatus, t]);

  const start = async () => {
    stopPolling();
    setError(null);
    setPhase({ kind: "starting" });
    try {
      const result = await commands.agentSystemStartPairing();
      if (!active.current) return;
      if (result.status !== "ok") {
        setError(toAgentSystemError(result.error));
        setPhase({ kind: "idle" });
        return;
      }
      // The backend clamps the server's suggestion to 1-30 s.
      pollInterval.current = result.data.poll_interval_ms;
      setPhase({ kind: "waiting", pairing: result.data });
      setNow(Date.now());
      openExternalUrl(result.data.verification_url);
      timer.current = window.setTimeout(poll, pollInterval.current);
    } catch (e) {
      console.error("Failed to start pairing:", e);
      setError("internal");
      setPhase({ kind: "idle" });
    }
  };

  const cancel = async () => {
    stopPolling();
    setPhase({ kind: "idle" });
    setError(null);
    await commands.agentSystemCancelPairing();
  };

  const copyCode = async (code: string) => {
    try {
      await navigator.clipboard.writeText(code);
      toast.success(t("agentSystem.pairing.codeCopied"));
    } catch (e) {
      console.error("Failed to copy pairing code:", e);
    }
  };

  if (phase.kind === "waiting") {
    const { pairing } = phase;
    const minutes = Math.max(0, Math.ceil((pairing.expires_at - now) / 60000));
    return (
      <div className="px-4 py-3 flex flex-col gap-3">
        <div className="flex flex-col gap-1">
          <span className="text-xs font-medium text-mid-gray uppercase tracking-wide">
            {t("agentSystem.pairing.codeLabel")}
          </span>
          <div className="flex items-center gap-2">
            <span className="text-2xl font-mono font-semibold tracking-widest select-all">
              {pairing.user_code}
            </span>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => copyCode(pairing.user_code)}
              title={t("agentSystem.pairing.copyCode")}
            >
              <Copy width={14} height={14} />
            </Button>
          </div>
          <p className="text-xs text-mid-gray">
            {t("agentSystem.pairing.codeHint", { name: serverName, minutes })}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="primary"
            size="md"
            onClick={() => openExternalUrl(pairing.verification_url)}
            className="flex items-center gap-1"
          >
            <ExternalLink width={14} height={14} />
            <span>
              {t("agentSystem.pairing.openBrowser", { name: serverName })}
            </span>
          </Button>
          <Button variant="secondary" size="md" onClick={cancel}>
            {t("agentSystem.pairing.cancel")}
          </Button>
          <span className="flex items-center gap-1 text-xs text-mid-gray">
            <Loader2 width={12} height={12} className="animate-spin" />
            {t("agentSystem.pairing.waiting")}
          </span>
        </div>
        {error && (
          <p className="text-xs text-red-400">
            {agentSystemErrorText(t, error)}
          </p>
        )}
      </div>
    );
  }

  return (
    <div className="px-4 py-3 flex flex-col gap-3">
      {phase.kind === "expired" && (
        <p className="text-sm text-text/80">
          {t("agentSystem.pairing.expired")}
        </p>
      )}
      {phase.kind === "denied" && (
        <p className="text-sm text-red-400">
          {t("agentSystem.pairing.denied", { name: serverName })}
        </p>
      )}
      {phase.kind === "idle" && (
        <p className="text-sm text-text/80">
          {t("agentSystem.pairing.intro", { name: serverName })}
        </p>
      )}
      <div>
        <Button
          variant="primary"
          size="md"
          onClick={start}
          disabled={phase.kind === "starting"}
          className="flex items-center gap-1"
        >
          {phase.kind === "starting" && (
            <Loader2 width={14} height={14} className="animate-spin" />
          )}
          <span>
            {phase.kind === "starting"
              ? t("agentSystem.pairing.starting")
              : phase.kind === "idle"
                ? t("agentSystem.pairing.connect", { name: serverName })
                : t("agentSystem.pairing.tryAgain")}
          </span>
        </Button>
      </div>
      {error && (
        <p className="text-xs text-red-400">{agentSystemErrorText(t, error)}</p>
      )}
    </div>
  );
};

const AccountPanel: React.FC<{ serverName: string }> = ({ serverName }) => {
  const { t, i18n } = useTranslation();
  const status = useAgentSystemStore((s) => s.status);
  const setStatus = useAgentSystemStore((s) => s.setStatus);
  const [busy, setBusy] = useState<"refresh" | "unpair" | null>(null);
  const [error, setError] = useState<AgentSystemError | null>(null);

  const refresh = async () => {
    setBusy("refresh");
    setError(null);
    try {
      const result = await commands.agentSystemRefresh();
      if (result.status === "ok") {
        setStatus(result.data);
      } else {
        const code = toAgentSystemError(result.error);
        setError(code);
        if (code === "device_revoked" || code === "not_paired") {
          setStatus(await commands.agentSystemGetStatus());
        }
      }
    } catch (e) {
      console.error("Failed to refresh Agent System account:", e);
      setError("internal");
    } finally {
      setBusy(null);
    }
  };

  const unpair = async () => {
    const confirmed = await confirm({
      title: t("agentSystem.account.disconnectTitle"),
      message: t("agentSystem.account.disconnectConfirm", {
        name: serverName,
      }),
      confirmLabel: t("agentSystem.account.disconnect"),
      destructive: true,
    });
    if (!confirmed) return;
    setBusy("unpair");
    setError(null);
    try {
      const result = await commands.agentSystemUnpair();
      if (result.status === "ok") {
        setStatus(result.data);
        toast.success(t("agentSystem.account.disconnected"));
      } else {
        setError(toAgentSystemError(result.error));
      }
    } catch (e) {
      console.error("Failed to disconnect Agent System:", e);
      setError("internal");
    } finally {
      setBusy(null);
    }
  };

  const user = status?.user;
  const name = user?.display_name || user?.email || serverName;

  return (
    <div className="px-4 py-3 flex flex-col gap-3">
      <div className="flex flex-col gap-0.5">
        <p className="text-sm font-semibold">
          {t("agentSystem.account.connectedAs", { name })}
        </p>
        {user?.email && user.email !== name && (
          <p className="text-xs text-mid-gray">{user.email}</p>
        )}
        {status?.device_name && (
          <p className="text-xs text-mid-gray">
            {t("agentSystem.account.device", { name: status.device_name })}
          </p>
        )}
        {status?.paired_at != null && (
          <p className="text-xs text-mid-gray">
            {t("agentSystem.account.pairedAt", {
              date: formatDateTime(
                String(Math.floor(status.paired_at / 1000)),
                i18n.language,
              ),
            })}
          </p>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="secondary"
          size="md"
          onClick={refresh}
          disabled={busy !== null}
          className="flex items-center gap-1"
        >
          <RefreshCw
            width={14}
            height={14}
            className={busy === "refresh" ? "animate-spin" : undefined}
          />
          <span>{t("agentSystem.account.refresh")}</span>
        </Button>
        <Button
          variant="danger-ghost"
          size="md"
          onClick={unpair}
          disabled={busy !== null}
          className="flex items-center gap-1"
        >
          <LogOut width={14} height={14} />
          <span>{t("agentSystem.account.disconnect")}</span>
        </Button>
      </div>
      {error && (
        <p className="text-xs text-red-400">{agentSystemErrorText(t, error)}</p>
      )}
    </div>
  );
};

export const AgentSystemSettings: React.FC = () => {
  const { t } = useTranslation();
  const status = useAgentSystemStore((s) => s.status);
  const refreshStatus = useAgentSystemStore((s) => s.refreshStatus);

  useEffect(() => {
    refreshStatus();
  }, [refreshStatus]);

  const serverName = serverDisplayName(t, status);

  let body: React.ReactNode = null;
  if (status) {
    if (status.blocked_by_policy) {
      body = (
        <p className="px-4 py-3 text-sm text-text/80">
          {t("agentSystem.settings.blockedByPolicy")}
        </p>
      );
    } else if (status.paired) {
      body = <AccountPanel serverName={serverName} />;
    } else if (!status.server_url) {
      body = (
        <p className="px-4 py-3 text-sm text-text/80">
          {t("agentSystem.settings.notConfigured")}
        </p>
      );
    } else {
      body = <PairingPanel serverName={serverName} />;
    }
  }

  return (
    <div className="flex flex-col gap-9">
      <div className="flex flex-col gap-1">
        <p className="max-w-[70ch] text-muted">
          {t("agentSystem.settings.description", { name: serverName })}
        </p>
        {status?.server_url && (
          <p className="text-[13px] text-muted break-all">
            {t("agentSystem.settings.server", { url: status.server_url })}
          </p>
        )}
      </div>
      <SettingsGroup title={t("agentSystem.pairing.title")}>
        {body}
      </SettingsGroup>
      {status && !status.blocked_by_policy && status.server_url && (
        <SettingsGroup title={t("sidebar.meetings")}>
          <AfterMeetingSetting />
        </SettingsGroup>
      )}
    </div>
  );
};

/** Whether a stopped meeting recording is offered for sending. */
const AfterMeetingSetting: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const mode: AgentSystemAfterMeeting =
    getSetting("agent_system_after_meeting") ?? "ask";

  return (
    <SettingContainer
      title={t("agentSystem.afterMeeting.title")}
      description={t("agentSystem.afterMeeting.description")}
    >
      <div data-testid="after-meeting-setting">
        <Dropdown
          options={[
            { value: "ask", label: t("agentSystem.afterMeeting.ask") },
            { value: "never", label: t("agentSystem.afterMeeting.never") },
          ]}
          selectedValue={mode}
          onSelect={(value) =>
            updateSetting(
              "agent_system_after_meeting",
              value as AgentSystemAfterMeeting,
            )
          }
          disabled={isUpdating("agent_system_after_meeting")}
        />
      </div>
    </SettingContainer>
  );
};
