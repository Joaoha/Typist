import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { WandSparkles } from "lucide-react";
import { commands, type Transform } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";
import { transformName } from "@/components/settings/transforms/transformLabels";

/**
 * Small popup shown by the Transform Selection shortcut. The selection has
 * already been captured by the backend; choosing a transform runs it and
 * pastes the result back into the app the text came from.
 */
const TransformPicker: React.FC = () => {
  const { t } = useTranslation();
  const [transforms, setTransforms] = useState<Transform[]>([]);
  const [highlighted, setHighlighted] = useState(0);
  const closingRef = useRef(false);
  const listRef = useRef<HTMLDivElement>(null);
  const direction = getLanguageDirection(i18n.language);

  const load = useCallback(async () => {
    closingRef.current = false;
    setHighlighted(0);
    await syncLanguageFromSettings();
    try {
      setTransforms(await commands.getTransforms());
    } catch (error) {
      console.error("Failed to load transforms:", error);
    }
    listRef.current?.focus();
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen("transform-picker-open", () => {
      load();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [load]);

  const choose = useCallback(async (transform: Transform | undefined) => {
    if (!transform || closingRef.current) return;
    closingRef.current = true;
    const result = await commands.pickTransform(transform.id);
    if (result.status === "error") {
      console.error("Failed to run transform:", result.error);
      await commands.cancelTransformPicker(true);
    }
  }, []);

  // Escape hands focus back to the original app; a click elsewhere leaves
  // focus where the user put it.
  const cancel = useCallback(async (restoreFocus: boolean) => {
    if (closingRef.current) return;
    closingRef.current = true;
    await commands.cancelTransformPicker(restoreFocus);
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void cancel(true);
      } else if (event.key === "ArrowDown") {
        event.preventDefault();
        setHighlighted((i) => Math.min(i + 1, transforms.length - 1));
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setHighlighted((i) => Math.max(i - 1, 0));
      } else if (event.key === "Enter") {
        event.preventDefault();
        void choose(transforms[highlighted]);
      } else if (/^[1-9]$/.test(event.key)) {
        event.preventDefault();
        void choose(transforms[Number(event.key) - 1]);
      }
    };
    // Clicking elsewhere dismisses the picker like a menu.
    const onBlur = () => {
      void cancel(false);
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
    };
  }, [transforms, highlighted, choose, cancel]);

  return (
    <div
      dir={direction}
      className="flex flex-col h-screen w-screen bg-background text-text border border-mid-gray/30 rounded-lg overflow-hidden"
    >
      <div className="flex items-center gap-2 px-3 py-2 border-b border-mid-gray/20">
        <WandSparkles width={16} height={16} />
        <span className="text-sm font-semibold">
          {t("transforms.picker.title")}
        </span>
      </div>
      <div
        ref={listRef}
        tabIndex={-1}
        className="flex-1 overflow-y-auto py-1 outline-none"
      >
        {transforms.length === 0 ? (
          <p className="px-3 py-2 text-sm text-mid-gray">
            {t("transforms.picker.empty")}
          </p>
        ) : (
          transforms.map((transform, index) => (
            <button
              key={transform.id}
              type="button"
              onMouseEnter={() => setHighlighted(index)}
              onClick={() => void choose(transform)}
              className={`flex w-full items-center gap-3 px-3 py-2 text-start text-sm cursor-pointer ${
                index === highlighted ? "bg-logo-primary/30" : ""
              }`}
            >
              <span className="w-4 text-xs text-mid-gray">
                {index < 9 ? index + 1 : ""}
              </span>
              <span className="truncate">{transformName(t, transform)}</span>
            </button>
          ))
        )}
      </div>
      <div className="px-3 py-1.5 text-xs text-mid-gray border-t border-mid-gray/20">
        {t("transforms.picker.hint")}
      </div>
    </div>
  );
};

export default TransformPicker;
