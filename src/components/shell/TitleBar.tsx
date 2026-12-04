import React, { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { platform } from "@tauri-apps/plugin-os";
import { Mark } from "../brand/Mark";
import { PRODUCT_NAME } from "../brand/Lockup";

/** Stroke glyphs on a 10px grid, the size Windows draws its own. */
const glyphProps = {
  width: 10,
  height: 10,
  viewBox: "0 0 10 10",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1,
  "aria-hidden": true,
} as const;

const MinimiseGlyph = () => (
  <svg {...glyphProps}>
    <path d="M0 5.5h10" />
  </svg>
);

const MaximiseGlyph = () => (
  <svg {...glyphProps}>
    <rect x="0.5" y="0.5" width="9" height="9" rx="1" />
  </svg>
);

const RestoreGlyph = () => (
  <svg {...glyphProps}>
    <rect x="0.5" y="2.5" width="7" height="7" rx="1" />
    <path d="M2.5 2.5v-1a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" />
  </svg>
);

const CloseGlyph = () => (
  <svg {...glyphProps}>
    <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />
  </svg>
);

interface ControlProps {
  testId: string;
  label: string;
  onClick: () => void;
  /** Close turns red under the pointer, as it does on a native title bar. */
  danger?: boolean;
  children: React.ReactNode;
}

const Control: React.FC<ControlProps> = ({
  testId,
  label,
  onClick,
  danger = false,
  children,
}) => (
  <button
    type="button"
    data-testid={testId}
    aria-label={label}
    title={label}
    onClick={onClick}
    className={`flex h-full w-[46px] cursor-default items-center justify-center text-ink/80 transition-colors focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent-ink ${
      danger
        ? "hover:bg-recording hover:text-on-accent"
        : "hover:bg-wash hover:text-ink"
    }`}
  >
    {children}
  </button>
);

/**
 * The main window's title bar, drawn by the app so the top of the window
 * follows the colourway.
 *
 * - Windows: the window has no native decorations (see the main window in
 *   src-tauri/src/lib.rs), so this bar is the drag region and carries
 *   minimise, maximise/restore and close.
 * - macOS: the native bar is an overlay with the traffic lights still in
 *   it; this is the strip behind them, and the drag region.
 * - Linux: the window keeps its native decorations and this renders nothing.
 *
 * While the app shell is showing (`data-shell="app"` on the root, set by
 * App.tsx) the bar continues the sidebar's paper column and the page's
 * surface, so the two columns appear to run to the top of the window. The
 * wordmark sits directly underneath in the sidebar, so the bar shows no name
 * of its own then. On the screens without a sidebar it carries the small mark
 * and the name.
 */
export const TitleBar: React.FC = () => {
  const { t } = useTranslation();
  const os = useMemo(() => platform(), []);
  const [maximised, setMaximised] = useState(false);

  useEffect(() => {
    if (os !== "windows") return;
    const appWindow = getCurrentWindow();
    let active = true;
    const sync = () => {
      appWindow
        .isMaximized()
        .then((value) => {
          if (active) setMaximised(value);
        })
        .catch(() => {});
    };
    sync();
    const unlisten = appWindow.onResized(sync);
    return () => {
      active = false;
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, [os]);

  if (os !== "windows" && os !== "macos") return null;

  const run = (action: () => Promise<void>) => () => {
    action().catch((error) => {
      console.warn("Window control failed:", error);
    });
  };
  const appWindow = getCurrentWindow();

  return (
    <header
      data-testid="title-bar"
      className={`ty-titlebar relative flex shrink-0 select-none bg-surface ${
        os === "macos" ? "h-7" : "h-8"
      }`}
    >
      {/* Tauri drags the window from this layer, and maximises it on a
          double click. It only acts on the element that carries the
          attribute, so everything above it but the controls lets the
          pointer through. */}
      <div
        data-tauri-drag-region
        data-testid="title-bar-drag"
        className="absolute inset-0"
      />
      <div className="ty-titlebar-rail pointer-events-none w-[224px] shrink-0 border-e border-line bg-paper" />
      {os === "windows" && (
        <>
          <div className="ty-titlebar-brand pointer-events-none flex items-center gap-2 ps-3 text-[12px] text-muted">
            <Mark size={16} />
            <span>{PRODUCT_NAME}</span>
          </div>
          {/* Always on the physical right, where Windows puts them, whatever
              the reading direction. */}
          <div
            role="group"
            aria-label={t("titleBar.controls")}
            className="absolute inset-y-0 right-0 flex"
          >
            <Control
              testId="title-bar-minimise"
              label={t("titleBar.minimise")}
              onClick={run(() => appWindow.minimize())}
            >
              <MinimiseGlyph />
            </Control>
            <Control
              testId="title-bar-maximise"
              label={maximised ? t("titleBar.restore") : t("titleBar.maximise")}
              onClick={run(() => appWindow.toggleMaximize())}
            >
              {maximised ? <RestoreGlyph /> : <MaximiseGlyph />}
            </Control>
            {/* Asks the window to close, exactly as the native button did,
                so the backend's close handler still decides what happens. */}
            <Control
              testId="title-bar-close"
              label={t("titleBar.close")}
              onClick={run(() => appWindow.close())}
              danger
            >
              <CloseGlyph />
            </Control>
          </div>
        </>
      )}
    </header>
  );
};

export default TitleBar;
