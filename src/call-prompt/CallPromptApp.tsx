import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { commands, type CallPrompt } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";
import { Button } from "@/components/ui/Button";
import { Mark } from "@/components/brand/Mark";

/**
 * The auto-record prompt: a small always-on-top window in the corner of the
 * screen, shown when a call is detected in Ask mode. Record starts the
 * meeting; Dismiss (or Escape) leaves the call unrecorded. The backend
 * dismisses it on its own after a timeout; the countdown here only shows it.
 */
const CallPromptApp: React.FC = () => {
  const { t } = useTranslation();
  const [prompt, setPrompt] = useState<CallPrompt | null>(null);
  const [remaining, setRemaining] = useState(0);
  const answeredRef = useRef(false);
  const direction = getLanguageDirection(i18n.language);

  const load = useCallback(async () => {
    await syncLanguageFromSettings();
    try {
      const result = await commands.getCallPrompt();
      if (result.status === "ok") {
        answeredRef.current = false;
        setPrompt(result.data);
        setRemaining(result.data?.remaining_secs ?? 0);
      }
    } catch (error) {
      console.error("Failed to load the call prompt:", error);
    }
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen("call-prompt-open", () => {
      load();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [load]);

  useEffect(() => {
    if (!prompt) return;
    const timer = window.setInterval(() => {
      setRemaining((seconds) => Math.max(seconds - 1, 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [prompt]);

  const answer = useCallback(
    async (record: boolean) => {
      if (!prompt || answeredRef.current) return;
      answeredRef.current = true;
      try {
        await commands.answerCallPrompt(prompt.id, record);
      } catch (error) {
        console.error("Failed to answer the call prompt:", error);
      }
      setPrompt(null);
    },
    [prompt],
  );

  // Enter records and Escape dismisses, once the window has focus (it opens
  // without taking focus from the call).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void answer(false);
      } else if (event.key === "Enter") {
        event.preventDefault();
        void answer(true);
      }
    };
    const onFocus = () =>
      document
        .querySelector<HTMLButtonElement>("[data-testid='call-prompt-record']")
        ?.focus();
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("focus", onFocus);
    };
  }, [answer]);

  return (
    <div
      dir={direction}
      role="alertdialog"
      aria-labelledby="call-prompt-title"
      aria-describedby="call-prompt-message"
      data-testid="call-prompt"
      className="flex h-screen w-screen select-none flex-col justify-between border border-line bg-surface p-4 text-ink"
    >
      <div className="flex items-start gap-3">
        <Mark size={30} className="shrink-0" />
        <div className="min-w-0">
          <h1 id="call-prompt-title" className="ty-display text-[15px]">
            {t("callPrompt.title")}
          </h1>
          <p
            id="call-prompt-message"
            className="mt-0.5 text-[13px] leading-snug text-muted"
          >
            {t("callPrompt.message", { app: prompt?.app ?? "" })}
          </p>
        </div>
      </div>
      <div className="flex items-center justify-between gap-2">
        <span
          className="ty-mono truncate text-[11px] text-muted"
          aria-live="off"
        >
          {prompt && remaining > 0
            ? t("callPrompt.autoDismiss", { seconds: remaining })
            : ""}
        </span>
        <div className="flex shrink-0 gap-2">
          <Button
            variant="secondary"
            size="sm"
            data-testid="call-prompt-dismiss"
            disabled={!prompt}
            onClick={() => void answer(false)}
          >
            {t("callPrompt.dismiss")}
          </Button>
          <Button
            variant="primary"
            size="sm"
            data-testid="call-prompt-record"
            disabled={!prompt}
            onClick={() => void answer(true)}
          >
            {t("callPrompt.record")}
          </Button>
        </div>
      </div>
    </div>
  );
};

export default CallPromptApp;
