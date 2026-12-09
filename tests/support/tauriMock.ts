import type { Page } from "@playwright/test";

/** A finished (or running) meeting held by the mocked backend. */
export type MockMeeting = {
  id: number;
  title: string;
  /** Unix seconds. */
  started_at: number;
  duration_secs: number;
  summary?: string | null;
  /** `speaker` is `"you"` or `"others"` when system audio was recorded. */
  segments?: { start_ms: number; text: string; speaker?: string | null }[];
  /** Names already given to the `you` / `others` speakers. */
  speakerNames?: { you?: string | null; others?: string | null };
  /** Invitees of the matched calendar event. */
  attendees?: {
    name: string;
    email?: string | null;
    response?: string | null;
    is_self?: boolean;
  }[];
  notes?: { id: number; text: string; offset_seconds: number }[];
  screenshots?: {
    id: number;
    title?: string | null;
    caption: string | null;
    offset_seconds: number;
    annotated?: boolean;
  }[];
};

/** The frozen screen the snip overlay window is given to select from. */
export type MockSnipFrame = {
  session_id: number;
  /** Size of the captured screen in its own pixels. */
  width: number;
  height: number;
};

/** What the screenshot editor window opens on. */
export type MockEditor = {
  /** Id of a screenshot in `meetings`. */
  assetId: number;
  /** Size of the original image in pixels. */
  width: number;
  height: number;
  /** Stored annotations (JSON), when it was annotated before. */
  annotations?: string | null;
  /** True when it opens straight after the capture. */
  fresh?: boolean;
};

export type MockProject = {
  id: string;
  name: string;
  project_knowledge_enabled?: boolean;
};

/** The after-meeting question, as `agent_system_get_send_prompt` returns it. */
export type MockSendPrompt = {
  meeting_id: number;
  title: string;
  duration_secs: number;
  note_count: number;
  screenshot_count: number;
};

/** A remembered voice (as `list_remembered_voices` returns it). */
export type MockRememberedVoice = {
  id: number;
  name: string;
  email?: string | null;
  meeting_count?: number;
};

/** One recorded IPC call. */
export type MockCall = { cmd: string; args: Record<string, unknown> };

/**
 * A small stand-in for the Tauri IPC bridge, so the real frontend can render
 * in a plain browser. Meetings, notes and the Agent System send flow are
 * answered from a little in-memory state; commands listed in `responses`
 * resolve with canned data; anything else rejects the way a missing backend
 * would, which the app already handles.
 */
export type TauriMockOptions = {
  /** `accent_theme` returned by `get_app_settings`. */
  accentTheme?: string;
  /** Agent System edition name; null or omitted is an unbranded build. */
  brandName?: string | null;
  /** Whether this device is connected to Agent System. */
  paired?: boolean;
  /** Meetings the backend holds, in any order. */
  meetings?: MockMeeting[];
  /** Id of a meeting in `meetings` that is being recorded right now. */
  recordingMeetingId?: number;
  /** Projects the paired account can send to. */
  projects?: MockProject[];
  /** The project used for the last send. */
  lastProjectId?: string | null;
  /** A send prompt already waiting when the app starts. */
  pendingPrompt?: MockSendPrompt | null;
  /** How many `agent_system_send` calls fail before one succeeds. */
  sendFailures?: number;
  /** The snip waiting for a region (for the snip overlay window). */
  snipFrame?: MockSnipFrame | null;
  /** The screenshot the editor window shows (for the editor window). */
  editor?: MockEditor | null;
  /** "Tell voices apart on calls" is on. */
  voiceSpeakers?: boolean;
  /** The voice model is already downloaded. */
  voiceModelDownloaded?: boolean;
  /** Voices remembered from speakers the user named. */
  rememberedVoices?: MockRememberedVoice[];
  /** Extra or replacement command responses, keyed by command name. */
  responses?: Record<string, unknown>;
  /** The operating system the app reports (default Windows). */
  os?: "windows" | "macos" | "linux";
};

export const installTauriMock = async (
  page: Page,
  options: TauriMockOptions = {},
): Promise<void> => {
  await page.addInitScript((opts) => {
    const settings: Record<string, unknown> = {
      bindings: {},
      push_to_talk: true,
      audio_feedback: false,
      debug_mode: false,
      post_process_enabled: false,
      app_language: "en",
      accent_theme: opts.accentTheme ?? "garnet",
      agent_system_after_meeting: "ask",
      meeting_screenshot_target: "region",
      meeting_screenshot_editor: true,
      meeting_voice_speakers: opts.voiceSpeakers ?? false,
      meeting_teams_captions: true,
    };
    let voiceModelDownloaded = opts.voiceModelDownloaded ?? false;
    let rememberedVoices = (opts.rememberedVoices ?? []).map((v) => ({
      id: v.id,
      name: v.name,
      email: v.email ?? null,
      created_at: 1_764_000_000,
      updated_at: 1_764_000_000,
      meeting_count: v.meeting_count ?? 1,
    }));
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
      last_project_id: opts.lastProjectId ?? null,
      blocked_by_policy: false,
    };

    // In-memory backend state for meetings and the send flow. Like the
    // backend, each capture channel gets a speaker row its segments point at.
    let nextSegmentId = 1;
    const speakerId = (meetingId: number, key: string) =>
      meetingId * 100 + (key === "you" ? 1 : 2);
    const meetings = (opts.meetings ?? []).map((m) => ({
      id: m.id,
      title: m.title,
      started_at: m.started_at,
      duration_secs: m.duration_secs,
      system_audio: (m.segments ?? []).some((s) => s.speaker),
      summary: m.summary ?? null,
      calendar_event_title: m.attendees?.length ? m.title : null,
      speakers: ["you", "others"]
        .filter((key) => (m.segments ?? []).some((s) => s.speaker === key))
        .map((key) => {
          const name =
            m.speakerNames?.[key as "you" | "others"]?.trim() || null;
          return {
            id: speakerId(m.id, key),
            meeting_id: m.id,
            key,
            display_name: name,
            source: name ? "calendar" : key === "you" ? "self" : "system",
            email: null as string | null,
          };
        }),
      attendees: (m.attendees ?? []).map((a, i) => ({
        id: m.id * 100 + i,
        meeting_id: m.id,
        name: a.name,
        email: a.email ?? null,
        is_organizer: i === 0,
        response: a.response ?? null,
        is_self: a.is_self ?? false,
      })),
      segments: (m.segments ?? []).map((s) => ({
        id: nextSegmentId++,
        meeting_id: m.id,
        start_ms: s.start_ms,
        end_ms: s.start_ms + 5000,
        text: s.text,
        speaker: s.speaker ?? null,
        speaker_id: s.speaker ? speakerId(m.id, s.speaker) : null,
      })),
      notes: (m.notes ?? []).map((n) => ({
        id: n.id,
        meeting_id: m.id,
        text: n.text,
        offset_seconds: n.offset_seconds,
        created_at: m.started_at,
        updated_at: m.started_at,
      })),
      assets: (m.screenshots ?? []).map((a) => ({
        id: a.id,
        meeting_id: m.id,
        kind: "screenshot",
        file_path: `/meetings/${m.id}/${a.id}.png`,
        mime: "image/png",
        title: a.title ?? null,
        caption: a.caption,
        annotated: a.annotated ?? false,
        offset_seconds: a.offset_seconds,
        created_at: m.started_at,
      })),
    }));
    const projects = (opts.projects ?? []).map((p) => ({
      id: p.id,
      name: p.name,
      project_knowledge_enabled: p.project_knowledge_enabled ?? false,
    }));
    const sentItems: Record<string, unknown>[] = [];
    let pendingPrompt = opts.pendingPrompt ?? null;
    let sendFailures = opts.sendFailures ?? 0;
    let nextNoteId = 1000;
    let nextAssetId = 2000;
    let saveCount = 0;
    let snipFrame = opts.snipFrame ?? null;
    let editor = opts.editor ?? null;
    const recordingId = opts.recordingMeetingId ?? null;
    const recording = meetings.find((m) => m.id === recordingId);

    // A 1x1 PNG stands in for every screenshot.
    const PIXEL =
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    const responses: Record<string, unknown> = {
      get_app_settings: settings,
      get_default_settings: settings,
      has_any_models_available: true,
      get_windows_microphone_permission_status: {
        supported: false,
        overall_access: "allowed",
      },
      get_history_entries: { entries: [], has_more: false },
      get_meeting_status: recording
        ? {
            state: "recording",
            meeting_id: recording.id,
            started_at: null,
            elapsed_secs: recording.duration_secs,
            system_audio: true,
            segments_transcribed: recording.segments.length,
          }
        : {
            state: "idle",
            meeting_id: null,
            started_at: null,
            elapsed_secs: 0,
            system_audio: false,
            segments_transcribed: 0,
          },
      is_system_audio_capture_supported: false,
      agent_system_get_status: agentSystemStatus,
      agent_system_list_projects: projects,
      get_available_models: [],
      get_transforms: [],
      "plugin:app|version": "0.0.0",
      "plugin:os|locale": "en-AU",
      // The title bar's window controls.
      "plugin:window|is_maximized": false,
      "plugin:window|minimize": null,
      "plugin:window|toggle_maximize": null,
      "plugin:window|close": null,
      // Confirmations are the app's own dialog; nothing should reach the
      // native one, but answer "no" if it does.
      "plugin:dialog|ask": false,
      "plugin:dialog|message": "No",
      ...(opts.responses ?? {}),
    };

    type Args = Record<string, unknown>;
    const findMeeting = (id: unknown) => meetings.find((m) => m.id === id);
    const people = (m: (typeof meetings)[number]) => ({
      meeting_id: m.id,
      title: m.title,
      calendar_event_title: m.calendar_event_title,
      speakers: m.speakers,
      attendees: m.attendees,
    });
    const findNote = (id: unknown) => {
      for (const meeting of meetings) {
        const note = meeting.notes.find((n) => n.id === id);
        if (note) return { meeting, note };
      }
      return null;
    };
    const findAsset = (id: unknown) => {
      for (const meeting of meetings) {
        const asset = meeting.assets.find((a) => a.id === id);
        if (asset) return { meeting, asset };
      }
      throw "asset not found";
    };
    const assetData = (id: unknown) => ({
      asset: findAsset(id).asset,
      data_base64: PIXEL,
    });
    const newAsset = (meeting: (typeof meetings)[number]) => {
      const id = nextAssetId++;
      const asset = {
        id,
        meeting_id: meeting.id,
        kind: "screenshot",
        file_path: `/meetings/${meeting.id}/${id}.png`,
        mime: "image/png",
        title: null as string | null,
        caption: null as string | null,
        annotated: false,
        offset_seconds: meeting.duration_secs,
        created_at: meeting.started_at,
      };
      meeting.assets.push(asset);
      emit("meeting-asset-added", asset);
      return asset;
    };

    const handlers: Record<string, (args: Args) => unknown> = {
      list_meetings: () =>
        [...meetings]
          .sort((a, b) => b.started_at - a.started_at)
          .map((m) => ({
            id: m.id,
            title: m.title,
            started_at: m.started_at,
            duration_secs: m.duration_secs,
            preview: m.segments
              .slice(0, 3)
              .map((s) => s.text)
              .join(" "),
            has_summary: Boolean(m.summary),
            note_count: m.notes.length,
            screenshot_count: m.assets.length,
          })),
      get_meeting: ({ id }) => {
        const m = findMeeting(id);
        if (!m) return null;
        return {
          id: m.id,
          title: m.title,
          started_at: m.started_at,
          duration_secs: m.duration_secs,
          system_audio: m.system_audio,
          segments: m.segments,
          summary: m.summary,
          calendar_event_title: m.calendar_event_title,
          speakers: m.speakers,
          attendees: m.attendees,
        };
      },
      get_meeting_people: ({ meetingId }) => {
        const m = findMeeting(meetingId);
        if (!m) throw "meeting not found";
        return people(m);
      },
      rename_meeting_speaker: ({ speakerId: id, name, email }) => {
        const m = meetings.find((x) => x.speakers.some((s) => s.id === id));
        const speaker = m?.speakers.find((s) => s.id === id);
        if (!m || !speaker) throw "speaker not found";
        const clean = typeof name === "string" ? name.trim() : "";
        speaker.display_name = clean || null;
        speaker.email = clean && typeof email === "string" ? email : null;
        speaker.source = clean
          ? "user"
          : speaker.key === "you"
            ? "self"
            : "system";
        const result = people(m);
        emit("meeting-people-changed", result);
        return result;
      },
      list_meeting_assets: ({ meetingId }) =>
        findMeeting(meetingId)?.assets ?? [],
      read_meeting_asset: ({ assetId }) => assetData(assetId),
      read_meeting_asset_thumbnail: ({ assetId }) => assetData(assetId),
      // Like the backend: a region opens the snip overlay and answers with
      // nothing; the screen and the window are captured straight away.
      capture_meeting_screenshot: ({ target }) => {
        if (!recording) throw "Screenshots can only be taken while recording";
        const chosen = target ?? settings.meeting_screenshot_target;
        if (chosen === "region") return null;
        return newAsset(recording);
      },
      update_meeting_asset_title: ({ assetId, title }) => {
        const { asset } = findAsset(assetId);
        asset.title = typeof title === "string" ? title.trim() || null : null;
        emit("meeting-asset-updated", asset);
        return asset;
      },
      update_meeting_asset_caption: ({ assetId, caption }) => {
        const { asset } = findAsset(assetId);
        asset.caption =
          typeof caption === "string" ? caption.trim() || null : null;
        emit("meeting-asset-updated", asset);
        return null;
      },
      delete_meeting_asset: ({ assetId }) => {
        const { meeting, asset } = findAsset(assetId);
        meeting.assets = meeting.assets.filter((a) => a.id !== asset.id);
        emit("meeting-asset-removed", {
          id: asset.id,
          meeting_id: meeting.id,
        });
        return null;
      },
      open_screenshot_editor: ({ assetId }) => {
        findAsset(assetId);
        return null;
      },
      change_meeting_screenshot_target_setting: ({ target }) => {
        settings.meeting_screenshot_target = target;
        return null;
      },
      change_meeting_screenshot_editor_setting: ({ enabled }) => {
        settings.meeting_screenshot_editor = enabled;
        return null;
      },
      // Telling voices apart: the setting, the voice model and the
      // remembered voices.
      change_meeting_voice_speakers_setting: ({ enabled }) => {
        settings.meeting_voice_speakers = enabled;
        return null;
      },
      get_model_info: ({ modelId }) =>
        modelId === "voice-campplus-en"
          ? {
              id: modelId,
              name: "Voice recognition (CAM++)",
              is_downloaded: voiceModelDownloaded,
              is_downloading: false,
              engine_type: "SpeakerEmbedding",
            }
          : null,
      download_model: async ({ modelId }) => {
        const total = 29_596_979;
        emit("model-download-progress", {
          model_id: modelId,
          downloaded: total / 2,
          total,
          percentage: 50,
        });
        await new Promise((resolve) => setTimeout(resolve, 300));
        if (modelId === "voice-campplus-en") voiceModelDownloaded = true;
        emit("model-download-complete", modelId);
        return null;
      },
      list_remembered_voices: () => rememberedVoices,
      delete_remembered_voice: ({ id }) => {
        rememberedVoices = rememberedVoices.filter((v) => v.id !== id);
        return null;
      },
      change_meeting_teams_captions_setting: ({ enabled }) => {
        settings.meeting_teams_captions = enabled;
        return null;
      },
      // No Teams call until a test emits `meeting-captions-status`.
      get_meeting_captions_status: () => ({
        meeting_id: null,
        teams_call: false,
        captions_found: false,
        show_hint: false,
      }),
      // The snip overlay window.
      get_snip_frame: () =>
        snipFrame ? { ...snipFrame, data_base64: PIXEL } : null,
      finish_snip: ({ sessionId, selection }) => {
        if (!snipFrame || snipFrame.session_id !== sessionId) {
          throw "This screenshot is no longer waiting for a selection";
        }
        const picked = selection as { width: number; height: number } | null;
        if (picked && (picked.width < 8 || picked.height < 8)) {
          throw "The selection is too small";
        }
        snipFrame = null;
        return newAsset(recording ?? meetings[0]);
      },
      cancel_snip: () => {
        snipFrame = null;
        return null;
      },
      // The screenshot editor window.
      get_screenshot_editor: () => {
        if (!editor) return null;
        return {
          asset: findAsset(editor.assetId).asset,
          original_base64: PIXEL,
          width: editor.width,
          height: editor.height,
          annotations: editor.annotations ?? null,
          fresh: editor.fresh ?? false,
        };
      },
      save_screenshot_edit: ({
        assetId,
        title,
        annotations,
        renderedBase64,
      }) => {
        const { meeting, asset } = findAsset(assetId);
        if (annotations && !renderedBase64) {
          throw "Annotations and the annotated image must be saved together";
        }
        asset.title = typeof title === "string" ? title.trim() || null : null;
        asset.annotated = Boolean(annotations);
        // Each annotated save is a new file, as in the backend.
        asset.file_path = annotations
          ? `/meetings/${meeting.id}/${asset.id}.annotated-${++saveCount}.png`
          : `/meetings/${meeting.id}/${asset.id}.png`;
        if (editor && editor.assetId === assetId) {
          editor = { ...editor, annotations: (annotations as string) ?? null };
        }
        emit("meeting-asset-updated", asset);
        return asset;
      },
      close_screenshot_editor: () => {
        editor = null;
        return null;
      },
      list_meeting_notes: ({ meetingId }) =>
        findMeeting(meetingId)?.notes ?? [],
      add_meeting_note: ({ meetingId, text, offsetSeconds }) => {
        const m = findMeeting(meetingId);
        if (!m) throw "meeting not found";
        if (typeof text !== "string" || text.trim() === "") throw "empty note";
        const note = {
          id: nextNoteId++,
          meeting_id: m.id,
          text: text.trim(),
          // Like the backend: no offset means "now" while recording, and
          // the end of the meeting afterwards.
          offset_seconds:
            typeof offsetSeconds === "number" ? offsetSeconds : m.duration_secs,
          created_at: m.started_at,
          updated_at: m.started_at,
        };
        m.notes.push(note);
        emit("meeting-note-added", note);
        return note;
      },
      update_meeting_note: ({ noteId, text }) => {
        const found = findNote(noteId);
        if (!found) throw "note not found";
        found.note.text = String(text).trim();
        return found.note;
      },
      delete_meeting_note: ({ noteId }) => {
        const found = findNote(noteId);
        if (!found) throw "note not found";
        found.meeting.notes = found.meeting.notes.filter(
          (n) => n.id !== noteId,
        );
        return null;
      },
      agent_system_get_sent_items: () => sentItems,
      agent_system_get_send_prompt: () =>
        settings.agent_system_after_meeting === "ask" ? pendingPrompt : null,
      agent_system_dismiss_send_prompt: ({ meetingId }) => {
        if (pendingPrompt?.meeting_id === meetingId) pendingPrompt = null;
        return null;
      },
      agent_system_send: ({ kind, localId, projectId }) => {
        if (sendFailures > 0) {
          // A failed send keeps the prompt, as the backend does.
          sendFailures -= 1;
          throw "network";
        }
        const project = projects.find((p) => p.id === projectId);
        if (!project) throw "project_not_found";
        const item = {
          kind,
          local_id: localId,
          project_id: projectId,
          transcript_id: `t-${localId}`,
          url: `https://agent.example.com/projects/${projectId}/transcripts/t-${localId}`,
          status: "stored",
          project_knowledge: project.project_knowledge_enabled,
          sent_at: 0,
        };
        sentItems.push(item);
        agentSystemStatus.last_project_id = projectId as string;
        if (kind === "meeting" && pendingPrompt?.meeting_id === localId) {
          pendingPrompt = null;
        }
        return item;
      },
      change_agent_system_after_meeting_setting: ({ mode }) => {
        settings.agent_system_after_meeting = mode;
        if (mode === "never") pendingPrompt = null;
        return null;
      },
    };

    let nextId = 1;
    const callbacks = new Map<number, (payload: unknown) => void>();
    const listeners = new Map<string, number[]>();
    const calls: { cmd: string; args: Args }[] = [];

    /** Deliver a backend event to every `listen`er, as Tauri would. */
    function emit(event: string, payload: unknown) {
      for (const handler of listeners.get(event) ?? []) {
        callbacks.get(handler)?.({ event, id: handler, payload });
      }
    }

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
      invoke: async (cmd: string, args: Args = {}) => {
        if (!cmd.startsWith("plugin:event|")) calls.push({ cmd, args });
        // Real IPC answers on a later task, never synchronously.
        await new Promise((resolve) => setTimeout(resolve, 1));
        if (cmd === "plugin:event|listen") {
          const event = String(args.event);
          const handler = Number(args.handler);
          listeners.set(event, [...(listeners.get(event) ?? []), handler]);
          return handler;
        }
        if (cmd === "plugin:event|unlisten") {
          const event = String(args.event);
          listeners.set(
            event,
            (listeners.get(event) ?? []).filter((id) => id !== args.eventId),
          );
          return null;
        }
        if (cmd.startsWith("plugin:event|")) return null;
        if (cmd in responses) return responses[cmd];
        if (cmd in handlers) return handlers[cmd](args);
        throw `not mocked: ${cmd}`;
      },
    };
    target.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener: () => {},
    };
    const os = opts.os ?? "windows";
    target.__TAURI_OS_PLUGIN_INTERNALS__ =
      os === "windows"
        ? {
            platform: "windows",
            os_type: "windows",
            family: "windows",
            arch: "x86_64",
            version: "10.0.0",
            eol: "\r\n",
            exe_extension: "exe",
          }
        : {
            platform: os,
            os_type: os,
            family: "unix",
            arch: os === "macos" ? "aarch64" : "x86_64",
            version: os === "macos" ? "15.0.0" : "6.8.0",
            eol: "\n",
            exe_extension: "",
          };
    // For the tests: what the app asked the backend, and a way to make the
    // backend speak first.
    target.__TAURI_MOCK__ = {
      calls,
      emit,
      setPendingPrompt: (prompt: typeof pendingPrompt) => {
        pendingPrompt = prompt;
      },
    };
  }, options);
};

/** Every call the app made to `cmd`, oldest first. */
export const mockCalls = (page: Page, cmd: string): Promise<MockCall[]> =>
  page.evaluate(
    (name) =>
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      ((window as any).__TAURI_MOCK__.calls as MockCall[]).filter(
        (call) => call.cmd === name,
      ),
    cmd,
  );

/** Emit a backend event (e.g. `agent-system-send-prompt`) to the app. */
export const mockEmit = (
  page: Page,
  event: string,
  payload: unknown,
): Promise<void> =>
  page.evaluate(
    ([name, data]) => {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const mock = (window as any).__TAURI_MOCK__;
      // The backend records the question before it announces it.
      if (name === "agent-system-send-prompt") mock.setPendingPrompt(data);
      mock.emit(name, data);
    },
    [event, payload] as const,
  );
