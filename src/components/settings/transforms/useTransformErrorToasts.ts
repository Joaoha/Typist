import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";

/** Emitted by the backend when a transform or Command Mode run fails. */
interface TransformErrorEvent {
  kind: string;
  detail: string | null;
}

const KNOWN_KINDS = new Set([
  "not_configured",
  "request_failed",
  "empty_response",
  "no_selection",
  "capture_failed",
  "paste_failed",
  "busy",
  "unknown_transform",
  "picker_failed",
  "no_instruction",
]);

/** Show transform failures (which happen outside any command call) as toasts. */
export const useTransformErrorToasts = (): void => {
  const { t } = useTranslation();

  useEffect(() => {
    const unlisten = listen<TransformErrorEvent>("transform-error", (event) => {
      const { kind, detail } = event.payload;
      const key = KNOWN_KINDS.has(kind)
        ? `transforms.errors.${kind}`
        : "transforms.errors.generic";
      toast.error(t(key, { detail: detail ?? "" }));
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [t]);
};
