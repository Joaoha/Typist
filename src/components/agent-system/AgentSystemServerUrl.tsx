import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { commands, type AgentSystemError } from "@/bindings";
import {
  toAgentSystemError,
  useAgentSystemStore,
} from "@/stores/agentSystemStore";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { agentSystemErrorText } from "./agentSystemUtils";

interface AgentSystemServerUrlProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

/** Advanced setting: override the Agent System server compiled into the build. */
export const AgentSystemServerUrl: React.FC<AgentSystemServerUrlProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const status = useAgentSystemStore((s) => s.status);
  const setStatus = useAgentSystemStore((s) => s.setStatus);
  const refreshStatus = useAgentSystemStore((s) => s.refreshStatus);
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<AgentSystemError | null>(null);

  useEffect(() => {
    refreshStatus();
  }, [refreshStatus]);

  const current = status?.server_url_overridden
    ? (status.server_url ?? "")
    : "";
  useEffect(() => {
    setDraft(current);
  }, [current]);

  const locked = status?.paired ?? false;

  const save = async (value: string | null) => {
    setSaving(true);
    setError(null);
    try {
      const result = await commands.agentSystemSetServerUrl(value);
      if (result.status === "ok") {
        setStatus(result.data);
        toast.success(t("agentSystem.serverUrl.saved"));
      } else {
        setError(toAgentSystemError(result.error));
      }
    } catch (e) {
      console.error("Failed to set Agent System server:", e);
      setError("internal");
    } finally {
      setSaving(false);
    }
  };

  const trimmed = draft.trim();

  return (
    <SettingContainer
      title={t("agentSystem.serverUrl.title")}
      description={t("agentSystem.serverUrl.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      layout="stacked"
    >
      <div className="flex flex-col gap-2">
        <div className="flex items-center gap-2 flex-wrap">
          <Input
            type="url"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && trimmed && trimmed !== current) {
                e.preventDefault();
                save(trimmed);
              }
            }}
            placeholder={
              status?.default_server_url ??
              t("agentSystem.serverUrl.placeholder")
            }
            variant="compact"
            className="flex-1 min-w-60"
            disabled={locked || saving}
          />
          <Button
            variant="primary"
            size="md"
            onClick={() => save(trimmed)}
            disabled={locked || saving || !trimmed || trimmed === current}
          >
            {t("agentSystem.serverUrl.save")}
          </Button>
          {status?.server_url_overridden && (
            <Button
              variant="secondary"
              size="md"
              onClick={() => save(null)}
              disabled={locked || saving}
            >
              {t("agentSystem.serverUrl.useDefault")}
            </Button>
          )}
        </div>
        {locked && (
          <p className="text-xs text-mid-gray">
            {t("agentSystem.serverUrl.lockedWhilePaired")}
          </p>
        )}
        {error && (
          <p className="text-xs text-red-400">
            {agentSystemErrorText(t, error)}
          </p>
        )}
      </div>
    </SettingContainer>
  );
};
