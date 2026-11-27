import type { Page } from "@playwright/test";

/**
 * A small stand-in for the Tauri IPC bridge, so the real frontend can render
 * in a plain browser. Commands listed in `responses` resolve with canned
 * data; anything else rejects the way a missing backend would, which the app
 * already handles.
 */
export type TauriMockOptions = {
  /** `accent_theme` returned by `get_app_settings`. */
  accentTheme?: string;
  /** Agent System edition name; null or omitted is an unbranded build. */
  brandName?: string | null;
  /** Whether this device is connected to Agent System. */
  paired?: boolean;
  /** Extra or replacement command responses, keyed by command name. */
  responses?: Record<string, unknown>;
};

export const installTauriMock = async (
  page: Page,
  options: TauriMockOptions = {},
): Promise<void> => {
  await page.addInitScript((opts) => {
    const settings = {
      bindings: {},
      push_to_talk: true,
      audio_feedback: false,
      debug_mode: false,
      post_process_enabled: false,
      app_language: "en",
      accent_theme: opts.accentTheme ?? "garnet",
    };
    const server = opts.brandName ? "https://agent.example.com" : null;
    const agentSystemStatus = {
      brand_name: opts.brandName ?? null,
      default_server_url: server,
      server_url: server,
      server_url_overridden: false,
      paired: opts.paired ?? false,
      user: opts.paired
        ? { display_name: "Sam Example", email: "sam@example.com" }
        : null,
      device_name: null,
      paired_at: null,
      last_project_id: null,
      blocked_by_policy: false,
    };
    const responses: Record<string, unknown> = {
      get_app_settings: settings,
      get_default_settings: settings,
      has_any_models_available: true,
      get_windows_microphone_permission_status: {
        supported: false,
        overall_access: "allowed",
      },
      get_history_entries: { entries: [], has_more: false },
      list_meetings: [],
      get_meeting_status: {
        state: "idle",
        meeting_id: null,
        started_at: null,
        elapsed_secs: 0,
        system_audio: false,
        segments_transcribed: 0,
      },
      is_system_audio_capture_supported: false,
      agent_system_get_status: agentSystemStatus,
      agent_system_get_sent_items: [],
      agent_system_list_projects: [],
      get_available_models: [],
      get_transforms: [],
      "plugin:app|version": "0.0.0",
      "plugin:os|locale": "en-AU",
      ...(opts.responses ?? {}),
    };

    let nextId = 1;
    const callbacks = new Map<number, (payload: unknown) => void>();
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const target = window as any;
    target.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { windowLabel: "main", label: "main" },
      },
      transformCallback: (callback: (payload: unknown) => void) => {
        const id = nextId++;
        callbacks.set(id, callback);
        return id;
      },
      unregisterCallback: (id: number) => callbacks.delete(id),
      convertFileSrc: (path: string) => path,
      invoke: async (cmd: string) => {
        // Real IPC answers on a later task, never synchronously.
        await new Promise((resolve) => setTimeout(resolve, 1));
        if (cmd === "plugin:event|listen") return nextId++;
        if (cmd.startsWith("plugin:event|")) return null;
        if (cmd in responses) return responses[cmd];
        throw `not mocked: ${cmd}`;
      },
    };
    target.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener: () => {},
    };
    target.__TAURI_OS_PLUGIN_INTERNALS__ = {
      platform: "windows",
      os_type: "windows",
      family: "windows",
      arch: "x86_64",
      version: "10.0.0",
      eol: "\r\n",
      exe_extension: "exe",
    };
  }, options);
};
