import React from "react";
import ReactDOM from "react-dom/client";
import { platform } from "@tauri-apps/plugin-os";
import App from "./App";
import ErrorBoundary from "./lib/errorBoundary";
import { applyAccentTheme, initAccentTheme, isAccentTheme } from "./lib/theme";
import { useSettingsStore } from "./stores/settingsStore";

// Set platform before render so CSS can scope per-platform (e.g. scrollbar styles)
document.documentElement.dataset.platform = platform();

// Colourway: apply the saved one now, then follow the setting as it changes.
initAccentTheme();
useSettingsStore.subscribe(
  (state) => state.settings?.accent_theme,
  (theme) => {
    if (isAccentTheme(theme)) applyAccentTheme(theme);
  },
);

// Initialize i18n
import "./i18n";

// Initialize model store (loads models and sets up event listeners)
import { useModelStore } from "./stores/modelStore";
useModelStore.getState().initialize();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
