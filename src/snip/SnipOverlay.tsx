import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { commands, type SnipFrame, type SnipSelection } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";

/** Sent by the backend when a new snip is waiting for its region. */
const OPEN_EVENT = "snip-open";

/** A press that moves less than this (CSS pixels) is a click, not a drag. */
const MIN_DRAG_PX = 4;

interface Drag {
  startX: number;
  startY: number;
  x: number;
  y: number;
}

const rectOf = (drag: Drag) => ({
  x: Math.min(drag.startX, drag.x),
  y: Math.min(drag.startY, drag.y),
  width: Math.abs(drag.x - drag.startX),
  height: Math.abs(drag.y - drag.startY),
});

const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

/**
 * The snip overlay: a borderless window that covers one monitor with the
 * frozen picture of that monitor, dimmed. Dragging picks the part to keep;
 * the backend crops it from the full-resolution frame.
 *
 * The rectangle is reported in the CSS pixels of this window together with
 * the window's size, so the display scale never has to be known here.
 */
const SnipOverlay: React.FC = () => {
  const { t } = useTranslation();
  const [frame, setFrame] = useState<SnipFrame | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [error, setError] = useState<string | null>(null);
  const frameRef = useRef<SnipFrame | null>(null);
  const busyRef = useRef(false);
  const loadSeq = useRef(0);
  const direction = getLanguageDirection(i18n.language);

  const show = (next: SnipFrame | null) => {
    frameRef.current = next;
    setFrame(next);
    setDrag(null);
  };

  const load = useCallback(async () => {
    const seq = ++loadSeq.current;
    busyRef.current = false;
    setError(null);
    void syncLanguageFromSettings();
    try {
      const result = await commands.getSnipFrame();
      if (seq !== loadSeq.current) return;
      if (result.status === "ok") {
        show(result.data);
      } else {
        console.error(
          "Failed to load the screen to select from:",
          result.error,
        );
        show(null);
        await commands.cancelSnip(null);
      }
    } catch (e) {
      console.error("Failed to load the screen to select from:", e);
    }
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen(OPEN_EVENT, () => {
      // A new snip: whatever the last one left here must not flash first.
      show(null);
      load();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [load]);

  /** Keep `selection` of the frame, or all of it when `null`. */
  const finish = useCallback(
    async (selection: SnipSelection | null) => {
      const current = frameRef.current;
      if (!current || busyRef.current) return;
      busyRef.current = true;
      setError(null);
      try {
        const result = await commands.finishSnip(current.session_id, selection);
        if (result.status === "ok") {
          // The backend has hidden the window; drop the old picture so it
          // cannot flash when the next snip opens.
          if (frameRef.current === current) show(null);
        } else {
          // Too small, say: the overlay stays for another try.
          setError(t("snip.error", { error: result.error }));
          setDrag(null);
        }
      } catch (e) {
        setError(t("snip.error", { error: errorText(e) }));
        setDrag(null);
      } finally {
        busyRef.current = false;
      }
    },
    [t],
  );

  const cancel = useCallback(async () => {
    const current = frameRef.current;
    if (busyRef.current) return;
    show(null);
    try {
      await commands.cancelSnip(current?.session_id ?? null);
    } catch (e) {
      console.error("Failed to cancel the screenshot:", e);
    }
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void cancel();
      } else if (e.key === "Enter") {
        e.preventDefault();
        void finish(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [cancel, finish]);

  if (!frame) return null;

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (busyRef.current) return;
    // The other buttons cancel, as they do in other snipping tools.
    if (e.button !== 0) {
      e.preventDefault();
      void cancel();
      return;
    }
    e.currentTarget.setPointerCapture(e.pointerId);
    setError(null);
    setDrag({
      startX: e.clientX,
      startY: e.clientY,
      x: e.clientX,
      y: e.clientY,
    });
  };

  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!drag || busyRef.current) return;
    setDrag({ ...drag, x: e.clientX, y: e.clientY });
  };

  const onPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!drag || busyRef.current) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    const end = { ...drag, x: e.clientX, y: e.clientY };
    const rect = rectOf(end);
    if (rect.width < MIN_DRAG_PX || rect.height < MIN_DRAG_PX) {
      setDrag(null);
      return;
    }
    setDrag(end);
    void finish({
      ...rect,
      view_width: window.innerWidth,
      view_height: window.innerHeight,
    });
  };

  const rect = drag ? rectOf(drag) : null;
  // The size of what will be kept, in the pixels of the screen itself.
  const pixels = rect
    ? `${Math.round((rect.width * frame.width) / window.innerWidth)} × ${Math.round(
        (rect.height * frame.height) / window.innerHeight,
      )}`
    : null;

  return (
    <div
      dir={direction}
      data-testid="snip-overlay"
      data-session={frame.session_id}
      role="application"
      aria-label={t("snip.hint")}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => setDrag(null)}
      onContextMenu={(e) => e.preventDefault()}
      className="fixed inset-0 cursor-crosshair touch-none overflow-hidden select-none"
    >
      <img
        src={`data:image/png;base64,${frame.data_base64}`}
        alt=""
        draggable={false}
        className="pointer-events-none absolute inset-0 h-full w-full"
      />
      {rect ? (
        <div
          data-testid="snip-selection"
          className="pointer-events-none absolute border border-white shadow-[0_0_0_200vmax_rgba(0,0,0,0.5)]"
          style={{
            left: rect.x,
            top: rect.y,
            width: rect.width,
            height: rect.height,
          }}
        >
          <span
            className={`ty-mono absolute start-0 rounded bg-black/75 px-1.5 py-0.5 whitespace-nowrap text-white ${
              rect.y > 28 ? "-top-7" : "top-1"
            }`}
          >
            {pixels}
          </span>
        </div>
      ) : (
        <div className="pointer-events-none absolute inset-0 bg-black/50" />
      )}
      {!rect && (
        <div className="pointer-events-none absolute inset-x-0 top-6 flex justify-center">
          <div
            data-testid="snip-hint"
            className="rounded-lg bg-black/75 px-4 py-2 text-center text-white"
          >
            <p className="font-medium">{t("snip.hint")}</p>
            <p className="text-[12.5px] text-white/75">{t("snip.keys")}</p>
          </div>
        </div>
      )}
      {error && (
        <div className="pointer-events-none absolute inset-x-0 bottom-8 flex justify-center">
          <p
            role="alert"
            data-testid="snip-error"
            className="rounded-lg bg-black/80 px-4 py-2 text-white"
          >
            {error}
          </p>
        </div>
      )}
    </div>
  );
};

export default SnipOverlay;
