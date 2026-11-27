import { listen } from "@tauri-apps/api/event";
import { commands, type AccentTheme } from "@/bindings";

/**
 * The app's colourways. The palettes themselves live in
 * `src/styles/tokens.css`, keyed on `data-theme` on the root element.
 */
export const ACCENT_THEMES: readonly AccentTheme[] = [
  "garnet",
  "lagoon",
  "periwinkle",
  "mulberry",
];

export const DEFAULT_ACCENT_THEME: AccentTheme = "garnet";

/** The accent of each colourway, for the picker's swatches. */
export const ACCENT_SWATCHES: Record<AccentTheme, string> = {
  garnet: "#8e2445",
  lagoon: "#1e6e73",
  periwinkle: "#4b5caf",
  mulberry: "#6a2678",
};

/**
 * Cache of the `accent_theme` setting. Every window shares one origin, so
 * `public/theme-init.js` can read it before first paint; keep the key and the
 * theme list in sync with that file.
 */
const STORAGE_KEY = "typist.accent_theme";

/** Emitted by `change_accent_theme_setting` to every window. */
const CHANGED_EVENT = "accent-theme-changed";

export const isAccentTheme = (value: unknown): value is AccentTheme =>
  typeof value === "string" &&
  (ACCENT_THEMES as readonly string[]).includes(value);

const readCachedTheme = (): AccentTheme => {
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (isAccentTheme(saved)) return saved;
  } catch {
    // Storage unavailable: use the default.
  }
  return DEFAULT_ACCENT_THEME;
};

/** Switch this window to `theme` and remember it for the next launch. */
export const applyAccentTheme = (theme: AccentTheme): void => {
  document.documentElement.dataset.theme = theme;
  try {
    window.localStorage.setItem(STORAGE_KEY, theme);
  } catch {
    // Storage unavailable: the theme still applies to this window.
  }
};

let initialised = false;

/**
 * Keep this window on the saved colourway: apply the cached value straight
 * away, reconcile with the real setting, then follow changes live. Call once
 * from each window's entry point, before rendering.
 */
export const initAccentTheme = (): void => {
  if (initialised) return;
  initialised = true;

  // Normally a no-op: theme-init.js has already set the attribute.
  document.documentElement.dataset.theme = readCachedTheme();

  commands
    .getAppSettings()
    .then((result) => {
      if (result.status === "ok") {
        const saved = result.data.accent_theme;
        applyAccentTheme(isAccentTheme(saved) ? saved : DEFAULT_ACCENT_THEME);
      }
    })
    .catch((error) => console.warn("Failed to load the colour theme:", error));

  listen<string>(CHANGED_EVENT, (event) => {
    if (isAccentTheme(event.payload)) applyAccentTheme(event.payload);
  }).catch((error) =>
    console.warn("Failed to listen for colour theme changes:", error),
  );

  // Another window wrote the cache (covers a missed event).
  window.addEventListener("storage", (event) => {
    if (event.key === STORAGE_KEY && isAccentTheme(event.newValue)) {
      document.documentElement.dataset.theme = event.newValue;
    }
  });
};
