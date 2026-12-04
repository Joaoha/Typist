import React, { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { commands, type AgentSystemSendPrompt } from "@/bindings";
import { useSettingsStore } from "@/stores/settingsStore";
import { SendMeetingDialog } from "./SendMeetingDialog";

// Emitted with plain `app.emit` when a stopped meeting is offered for sending.
export const SEND_PROMPT_EVENT = "agent-system-send-prompt";

/**
 * Asks, when a meeting recording stops, whether to send it to an Agent System
 * project. The backend decides whether there is anything to ask (connected,
 * not switched off, the meeting has a transcript) and remembers the question
 * until it is answered, so a window that was hidden when the recording
 * stopped still asks once it is shown.
 */
export const AfterMeetingPrompt: React.FC = () => {
  const [prompt, setPrompt] = useState<AgentSystemSendPrompt | null>(null);
  // Meetings already answered in this window. A read of the pending
  // question that was in flight while the user answered must not ask again.
  const answered = useRef(new Set<number>());

  // Pick up a question that was asked while this window was not looking.
  // An open dialog is left alone: the user is in the middle of answering.
  const checkPending = useCallback(async () => {
    try {
      const pending = await commands.agentSystemGetSendPrompt();
      if (pending && !answered.current.has(pending.meeting_id)) {
        setPrompt((current) => current ?? pending);
      }
    } catch (error) {
      console.error("Failed to read the pending send prompt:", error);
    }
  }, []);

  useEffect(() => {
    checkPending();
    // A newer meeting replaces a question that was never answered.
    const unlisten = listen<AgentSystemSendPrompt>(SEND_PROMPT_EVENT, (event) =>
      setPrompt(event.payload),
    );
    const onShown = () => {
      if (document.visibilityState === "visible") checkPending();
    };
    window.addEventListener("focus", onShown);
    document.addEventListener("visibilitychange", onShown);
    return () => {
      unlisten.then((fn) => fn());
      window.removeEventListener("focus", onShown);
      document.removeEventListener("visibilitychange", onShown);
    };
  }, [checkPending]);

  const dismiss = useCallback(async (meetingId: number) => {
    answered.current.add(meetingId);
    setPrompt((current) =>
      current?.meeting_id === meetingId ? null : current,
    );
    try {
      // After a send the backend has already cleared it; this is a no-op.
      await commands.agentSystemDismissSendPrompt(meetingId);
    } catch (error) {
      console.error("Failed to dismiss the send prompt:", error);
    }
  }, []);

  const neverAsk = useCallback(
    async (meetingId: number) => {
      // Setting it to "never" also clears the pending question.
      await useSettingsStore
        .getState()
        .updateSetting("agent_system_after_meeting", "never");
      await dismiss(meetingId);
    },
    [dismiss],
  );

  if (!prompt) return null;

  return (
    <SendMeetingDialog
      key={prompt.meeting_id}
      meeting={prompt}
      afterMeeting
      onClose={() => dismiss(prompt.meeting_id)}
      onNeverAsk={() => neverAsk(prompt.meeting_id)}
    />
  );
};

export default AfterMeetingPrompt;
