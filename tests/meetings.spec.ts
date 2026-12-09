import { test, expect, type Page } from "@playwright/test";
import {
  installTauriMock,
  mockCalls,
  mockEmit,
  type MockMeeting,
  type MockProject,
  type MockSendPrompt,
  type TauriMockOptions,
} from "./support/tauriMock";

/**
 * The meeting screens, rendered in a browser against a stand-in for the Tauri
 * bridge: the list, a saved meeting's timeline and notes, the live recording
 * page, and the question asked when a recording stops.
 */

const MEETING: MockMeeting = {
  id: 1,
  title: "Release planning and Intune rollout",
  started_at: 1_764_212_400,
  duration_secs: 24 * 60 + 10,
  summary:
    "The warehouse update ships Thursday night once testing finishes on Wednesday.",
  segments: [
    { start_ms: 18_000, text: "Thanks for joining. Two things today." },
    { start_ms: 64_000, text: "On the release, testing finishes Wednesday." },
    { start_ms: 222_000, text: "I'm sharing the rollout board now." },
    { start_ms: 310_000, text: "If the pilot is clean by Monday we push." },
    { start_ms: 542_000, text: "Three issues open, none blocking." },
  ],
  notes: [
    { id: 1, text: "Release Thursday night, not Friday.", offset_seconds: 80 },
    { id: 2, text: "Priya owns staff comms.", offset_seconds: 326 },
    { id: 3, text: "Follow up: label printer fix.", offset_seconds: 580 },
  ],
  screenshots: [
    { id: 1, caption: "Rollout board: pilot group", offset_seconds: 231 },
    { id: 2, caption: "Open issues before go-live", offset_seconds: 513 },
  ],
};

const OLDER: MockMeeting = {
  id: 2,
  title: "Weekly delivery stand-up",
  started_at: 1_764_109_800,
  duration_secs: 17 * 60,
  segments: [{ start_ms: 0, text: "Morning all." }],
  notes: [{ id: 9, text: "Check the courier contract.", offset_seconds: 30 }],
};

/** A call recorded with system audio: each segment knows who spoke. */
const CALL: MockMeeting = {
  id: 3,
  title: "Supplier call",
  started_at: 1_764_300_000,
  duration_secs: 2 * 60,
  segments: [
    { start_ms: 0, text: "Can you hear me?", speaker: "you" },
    { start_ms: 2_000, text: "Yes, loud and clear.", speaker: "others" },
    { start_ms: 4_000, text: "We have the quote.", speaker: "others" },
    { start_ms: 4_000, text: "Great, send it over.", speaker: "you" },
  ],
};

const PROJECTS: MockProject[] = [
  { id: "intune", name: "Intune rollout" },
  { id: "typist", name: "Typist" },
  { id: "wms", name: "Warehouse platform", project_knowledge_enabled: true },
];

const PROMPT: MockSendPrompt = {
  meeting_id: 1,
  title: MEETING.title,
  duration_secs: MEETING.duration_secs,
  note_count: 3,
  screenshot_count: 2,
};

const CONNECTED: TauriMockOptions = {
  brandName: "Agent X",
  paired: true,
  meetings: [MEETING, OLDER],
  projects: PROJECTS,
  lastProjectId: "wms",
};

const openMeetings = async (page: Page, options: TauriMockOptions) => {
  await installTauriMock(page, options);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await page.getByTestId("nav-meetings").click();
};

const openMeeting = async (page: Page, options: TauriMockOptions) => {
  await openMeetings(page, options);
  await page.getByTestId("meeting-row").first().click();
  await expect(page.getByTestId("page-title")).toHaveText(MEETING.title);
};

const timelineKinds = (page: Page) =>
  page
    .getByTestId("meeting-timeline")
    .getByTestId("timeline-row")
    .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-kind")));

/** Announce the after-meeting question until the app has opened it. */
const askToSend = async (page: Page, prompt: MockSendPrompt = PROMPT) => {
  await expect(page.getByTestId("nav-home")).toBeVisible();
  await expect(async () => {
    await mockEmit(page, "agent-system-send-prompt", prompt);
    await expect(page.getByTestId("send-prompt")).toBeVisible({
      timeout: 500,
    });
  }).toPass();
};

/** The speaker label shown on each timeline row (null when not repeated). */
const speakerLabels = (page: Page, testId: string) =>
  page
    .getByTestId(testId)
    .getByTestId("timeline-row")
    .evaluateAll((rows) =>
      rows.map((row) => {
        const label = row.querySelector("[data-testid='segment-speaker']");
        return label?.textContent ?? null;
      }),
    );

test.describe("Meetings list", () => {
  test("the header records a meeting and rows count notes and screenshots", async ({
    page,
  }) => {
    await openMeetings(page, { meetings: [MEETING, OLDER] });

    await expect(page.getByTestId("page-title")).toHaveText("Meetings");
    const record = page.getByTestId("meetings-record");
    await expect(record).toHaveText("Record meeting");
    // The one primary action sits in the page header.
    await expect(
      page.getByTestId("page").locator("header").getByTestId("meetings-record"),
    ).toHaveCount(1);

    const meta = page.getByTestId("meeting-row-meta");
    await expect(meta).toHaveCount(2);
    await expect(meta.nth(0)).toContainText("24 min · 3 notes · 2 screenshots");
    await expect(meta.nth(1)).toContainText("17 min · 1 note · 0 screenshots");
  });
});

test.describe("Meeting detail", () => {
  test("one timeline interleaves transcript, notes and screenshots by time", async ({
    page,
  }) => {
    await openMeeting(page, { meetings: [MEETING, OLDER] });

    await expect(page.getByTestId("meeting-meta")).toContainText(
      "24 min · 3 notes · 2 screenshots",
    );
    await expect(page.getByTestId("meeting-summary")).toContainText(
      "ships Thursday night",
    );
    await expect
      .poll(() => timelineKinds(page))
      .toEqual([
        "segment",
        "segment",
        "note",
        "segment",
        "asset",
        "segment",
        "note",
        "asset",
        "segment",
        "note",
      ]);
    await expect(page.getByTestId("screenshot-thumbnail")).toHaveCount(2);
  });

  test("the filter shows the transcript, or the notes and screenshots", async ({
    page,
  }) => {
    await openMeeting(page, { meetings: [MEETING, OLDER] });
    await expect.poll(() => timelineKinds(page)).toHaveLength(10);
    await expect(page.getByTestId("timeline-filter-all")).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await page.getByTestId("timeline-filter-transcript").click();
    await expect
      .poll(() => timelineKinds(page))
      .toEqual(["segment", "segment", "segment", "segment", "segment"]);
    // A note lands in the notes, so there is nowhere to type one here.
    await expect(page.getByTestId("note-input")).toHaveCount(0);

    await page.getByTestId("timeline-filter-mine").click();
    await expect
      .poll(() => timelineKinds(page))
      .toEqual(["note", "asset", "note", "asset", "note"]);
    await expect(page.getByTestId("meeting-timeline")).not.toContainText(
      "Thanks for joining",
    );

    await page.getByTestId("timeline-filter-all").click();
    await expect.poll(() => timelineKinds(page)).toHaveLength(10);
  });

  test("a note can be added after the meeting, then edited and deleted", async ({
    page,
  }) => {
    await openMeeting(page, { meetings: [MEETING, OLDER] });
    await expect.poll(() => timelineKinds(page)).toHaveLength(10);

    const input = page.getByTestId("note-input");
    await input.fill("Send the rollout plan to Priya");
    await input.press("Enter");

    const rows = page
      .getByTestId("meeting-timeline")
      .getByTestId("timeline-row");
    await expect(rows).toHaveCount(11);
    // No offset is sent: the backend puts a late note at the end.
    await expect(rows.last()).toHaveAttribute("data-kind", "note");
    await expect(rows.last()).toContainText("Send the rollout plan to Priya");
    await expect(input).toHaveValue("");
    await expect(page.getByTestId("meeting-meta")).toContainText("4 notes");
    expect(await mockCalls(page, "add_meeting_note")).toEqual([
      {
        cmd: "add_meeting_note",
        args: {
          meetingId: 1,
          text: "Send the rollout plan to Priya",
          offsetSeconds: null,
        },
      },
    ]);

    // Edit it in place.
    await rows.last().hover();
    await rows.last().getByRole("button", { name: "Edit note" }).click();
    const editor = page.getByTestId("note-edit");
    await expect(editor).toBeFocused();
    await editor.fill("Send the rollout plan to Priya by Friday");
    await editor.press("Enter");
    await expect(editor).toHaveCount(0);
    await expect(rows.last()).toContainText("by Friday");
    const updates = await mockCalls(page, "update_meeting_note");
    expect(updates).toHaveLength(1);
    expect(updates[0].args.text).toBe(
      "Send the rollout plan to Priya by Friday",
    );

    // Delete it: the app's own dialog asks first, and Escape backs out.
    await rows.last().hover();
    await rows.last().getByRole("button", { name: "Delete note" }).click();
    const confirmDialog = page.getByRole("alertdialog");
    await expect(confirmDialog).toContainText("Delete note");
    await expect(page.getByTestId("confirm-dialog-cancel")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(confirmDialog).toHaveCount(0);
    expect(await mockCalls(page, "delete_meeting_note")).toHaveLength(0);

    await rows.last().hover();
    await rows.last().getByRole("button", { name: "Delete note" }).click();
    await page.getByTestId("confirm-dialog-confirm").click();
    await expect(confirmDialog).toHaveCount(0);
    await expect(rows).toHaveCount(10);
    await expect(page.getByTestId("meeting-meta")).toContainText("3 notes");
    expect(await mockCalls(page, "delete_meeting_note")).toHaveLength(1);
  });

  test("sending from the page header shows where the meeting went", async ({
    page,
  }) => {
    await openMeeting(page, CONNECTED);

    const send = page.getByTestId("meeting-send");
    await expect(send).toHaveText("Send to Agent X");
    await send.click();
    await expect(page.getByTestId("send-prompt")).toBeVisible();
    // Asked for, not offered: there is nothing to stop asking about.
    await expect(page.getByTestId("send-prompt-never")).toHaveCount(0);

    await page.getByTestId("send-prompt-send").click();
    await page.getByTestId("send-prompt-done").click();
    await expect(page.getByTestId("send-prompt")).toHaveCount(0);
    await expect(page.getByTestId("meeting-sent")).toContainText(
      "In Warehouse platform",
    );
    await expect(page.getByTestId("meeting-send")).toHaveCount(0);
    // Closing a dialog the user opened dismisses no pending question.
    expect(
      await mockCalls(page, "agent_system_dismiss_send_prompt"),
    ).toHaveLength(0);
  });
});

test.describe("Speaker labels", () => {
  test("a call's timeline names each speaker once per turn", async ({
    page,
  }) => {
    await openMeetings(page, { meetings: [CALL] });
    await page.getByTestId("meeting-row").first().click();
    await expect(page.getByTestId("page-title")).toHaveText(CALL.title);

    await expect(
      page.getByTestId("meeting-timeline").getByTestId("timeline-row"),
    ).toHaveCount(4);
    // In time order; a second segment from the same side is not relabelled.
    await expect
      .poll(() => speakerLabels(page, "meeting-timeline"))
      .toEqual(["You", "Others", null, "You"]);
    const you = page
      .getByTestId("meeting-timeline")
      .locator("[data-speaker='you']")
      .first();
    await expect(you).toHaveClass(/text-accent-ink/);
    await expect(
      page.getByTestId("meeting-timeline").locator("[data-speaker='others']"),
    ).toHaveClass(/text-muted/);
  });

  test("a speaker named from the invite shows its name, and the header lists who else was invited", async ({
    page,
  }) => {
    const oneOnOne: MockMeeting = {
      ...CALL,
      speakerNames: { you: "Sam Example", others: "Priya Shah" },
      attendees: [
        { name: "Sam Example", email: "sam@example.com", is_self: true },
        { name: "Priya Shah", email: "priya@example.com" },
        { name: "Lee Chan", email: "lee@example.com", response: "declined" },
      ],
    };
    await openMeetings(page, { meetings: [oneOnOne] });
    await page.getByTestId("meeting-row").first().click();
    await expect
      .poll(() => speakerLabels(page, "meeting-timeline"))
      .toEqual(["Sam Example", "Priya Shah", null, "Sam Example"]);
    // The user and declined invitees are left out.
    await expect(page.getByTestId("meeting-attendees")).toHaveText(
      "With: Priya Shah",
    );
  });

  test("clicking a speaker renames every line it said", async ({ page }) => {
    const group: MockMeeting = {
      ...CALL,
      attendees: [
        { name: "Sam Example", email: "sam@example.com", is_self: true },
        { name: "Priya Shah", email: "priya@example.com" },
        { name: "Lee Chan", email: "lee@example.com" },
      ],
    };
    await openMeetings(page, { meetings: [group] });
    await page.getByTestId("meeting-row").first().click();
    await expect(page.getByTestId("meeting-attendees")).toHaveText(
      "With: Priya Shah, Lee Chan",
    );
    const timeline = page.getByTestId("meeting-timeline");

    // Pick an invitee: only the other people are offered for "Others".
    await timeline.locator("[data-speaker='others']").click();
    const picker = page.getByTestId("speaker-picker");
    await expect(picker.getByTestId("speaker-picker-attendee")).toHaveText([
      /Priya Shah/,
      /Lee Chan/,
    ]);
    await picker
      .getByTestId("speaker-picker-attendee")
      .filter({ hasText: "Lee Chan" })
      .click();
    await expect(picker).toHaveCount(0);
    await expect
      .poll(() => speakerLabels(page, "meeting-timeline"))
      .toEqual(["You", "Lee Chan", null, "You"]);
    const [picked] = await mockCalls(page, "rename_meeting_speaker");
    expect(picked.args).toEqual({
      speakerId: 302,
      name: "Lee Chan",
      email: "lee@example.com",
    });

    // Or type a name.
    await timeline.locator("[data-speaker='you']").first().click();
    await page.getByTestId("speaker-picker-input").fill("Sam");
    await page.getByTestId("speaker-picker-input").press("Enter");
    await expect
      .poll(() => speakerLabels(page, "meeting-timeline"))
      .toEqual(["Sam", "Lee Chan", null, "Sam"]);

    // And go back to the default label.
    await timeline.locator("[data-speaker='others']").click();
    await page.getByTestId("speaker-picker-reset").click();
    await expect
      .poll(() => speakerLabels(page, "meeting-timeline"))
      .toEqual(["Sam", "Others", null, "Sam"]);
  });

  test("speakers renamed during a live meeting update its transcript", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [{ ...CALL, segments: CALL.segments?.slice(0, 2) }],
      recordingMeetingId: CALL.id,
    });
    const transcript = page.getByTestId("live-transcript");
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others"]);
    // The calendar match finishing a moment after the start.
    await mockEmit(page, "meeting-people-changed", {
      meeting_id: CALL.id,
      title: "Supplier call",
      calendar_event_title: "Supplier call",
      speakers: [
        {
          id: 301,
          meeting_id: CALL.id,
          key: "you",
          display_name: "Sam Example",
          source: "self",
          email: null,
        },
        {
          id: 302,
          meeting_id: CALL.id,
          key: "others",
          display_name: "Priya Shah",
          source: "calendar",
          email: "priya@example.com",
        },
      ],
      attendees: [],
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["Sam Example", "Priya Shah"]);

    // Renaming answers with what the (mocked) backend stores, which never
    // had the calendar names above.
    await transcript.locator("[data-speaker='others']").click();
    await page.getByTestId("speaker-picker-input").fill("Priya");
    await page.getByTestId("speaker-picker-input").press("Enter");
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Priya"]);
  });

  test("a microphone-only meeting has no speaker labels", async ({ page }) => {
    await openMeeting(page, { meetings: [MEETING] });
    await expect(
      page.getByTestId("meeting-timeline").getByTestId("timeline-row"),
    ).toHaveCount(10);
    await expect(page.getByTestId("segment-speaker")).toHaveCount(0);
  });

  test("live segments from both sides show as they arrive", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [{ ...CALL, segments: CALL.segments?.slice(0, 1) }],
      recordingMeetingId: CALL.id,
    });
    const transcript = page.getByTestId("live-transcript");
    await expect(transcript.getByTestId("timeline-row")).toHaveCount(1);

    // The two sources are transcribed apart, so two segments can share a
    // start time; neither replaces the other.
    for (const [text, speaker] of [
      ["Morning, all set?", "others"],
      ["Yes, starting now.", "you"],
    ]) {
      await mockEmit(page, "meeting-segment", {
        meeting_id: CALL.id,
        start_ms: 3_000,
        end_ms: 6_000,
        text,
        speaker,
      });
    }
    await expect(transcript.getByTestId("timeline-row")).toHaveCount(3);
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others", "You"]);
  });

  test("Teams captions name live segments, with a hint while captions are off", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [{ ...CALL, segments: CALL.segments?.slice(0, 3) }],
      recordingMeetingId: CALL.id,
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others", null]);
    const hint = page.getByTestId("captions-hint");
    await expect(hint).toHaveCount(0);

    // A Teams call without its captions pane.
    const captions = (show_hint: boolean) =>
      mockEmit(page, "meeting-captions-status", {
        meeting_id: CALL.id,
        teams_call: true,
        captions_found: !show_hint,
        show_hint,
      });
    await captions(true);
    await expect(hint).toHaveText(
      "Turn on live captions in Teams to name speakers",
    );

    // Captions on: the second segment was Priya, the third stays Others.
    await captions(false);
    await expect(hint).toHaveCount(0);
    await mockEmit(page, "meeting-people-changed", {
      meeting_id: CALL.id,
      title: CALL.title,
      calendar_event_title: null,
      speakers: [
        {
          id: 301,
          meeting_id: CALL.id,
          key: "you",
          display_name: null,
          source: "self",
          email: null,
        },
        {
          id: 302,
          meeting_id: CALL.id,
          key: "others",
          display_name: null,
          source: "system",
          email: null,
        },
        {
          id: 310,
          meeting_id: CALL.id,
          key: "caption:Priya Shah",
          display_name: "Priya Shah",
          source: "captions",
          email: null,
        },
      ],
      attendees: [],
    });
    await mockEmit(page, "meeting-segment-speakers-changed", {
      meeting_id: CALL.id,
      changes: [{ segment_id: 2, speaker_id: 310 }],
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Priya Shah", "Others"]);

    // Another meeting's changes are ignored.
    await mockEmit(page, "meeting-segment-speakers-changed", {
      meeting_id: 99,
      changes: [{ segment_id: 3, speaker_id: 310 }],
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Priya Shah", "Others"]);
  });

  test("the Teams captions setting is offered on Windows", async ({ page }) => {
    await openMeetings(page, { meetings: [CALL] });
    const toggle = page.getByRole("checkbox", {
      name: "Use Teams captions to name speakers",
    });
    await expect(toggle).toBeChecked();
    await toggle.click({ force: true });
    await expect(toggle).not.toBeChecked();
    const [call] = await mockCalls(
      page,
      "change_meeting_teams_captions_setting",
    );
    expect(call.args).toEqual({ enabled: false });
  });

  const captionsToggle = (page: Page) =>
    page.getByRole("checkbox", { name: "Use Teams captions to name speakers" });
  const meetToggle = (page: Page) =>
    page.getByRole("checkbox", { name: "Google Meet (in a browser)" });

  test("macOS offers Teams captions and Google Meet", async ({ page }) => {
    await openMeetings(page, { meetings: [CALL], os: "macos" });
    await expect(captionsToggle(page)).toBeVisible();
    await expect(meetToggle(page)).toHaveCount(1);
  });

  test("Linux offers neither Teams captions nor Google Meet", async ({
    page,
  }) => {
    await openMeetings(page, { meetings: [CALL], os: "linux" });
    // The page has rendered its auto-record list before checking absences.
    await expect(
      page.getByRole("checkbox", { name: "Zoom", exact: false }).first(),
    ).toHaveCount(1);
    await expect(captionsToggle(page)).toHaveCount(0);
    await expect(meetToggle(page)).toHaveCount(0);
  });
});

test.describe("Telling voices apart", () => {
  const toggle = (page: Page) =>
    page.getByRole("checkbox", { name: "Tell voices apart on calls" });

  test("turning it on downloads the voice model once, then saves the setting", async ({
    page,
  }) => {
    await openMeetings(page, { meetings: [MEETING] });
    await expect(toggle(page)).not.toBeChecked();
    await expect(page.getByTestId("remembered-voice")).toHaveCount(0);

    await toggle(page).click({ force: true });
    await expect(
      page.getByText(/Downloading the voice model… 50%/),
    ).toBeVisible();
    await expect(toggle(page)).toBeChecked();
    expect(await mockCalls(page, "download_model")).toEqual([
      { cmd: "download_model", args: { modelId: "voice-campplus-en" } },
    ]);
    expect(
      (await mockCalls(page, "change_meeting_voice_speakers_setting")).map(
        (c) => c.args,
      ),
    ).toEqual([{ enabled: true }]);
    // Nothing remembered yet: the empty list says how voices get there.
    await expect(page.getByTestId("remembered-voices-empty")).toBeVisible();

    // Off and on again: the model is already here.
    await toggle(page).click({ force: true });
    await expect(toggle(page)).not.toBeChecked();
    await toggle(page).click({ force: true });
    await expect(toggle(page)).toBeChecked();
    expect(await mockCalls(page, "download_model")).toHaveLength(1);
  });

  test("remembered voices are listed and can be forgotten", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [MEETING],
      voiceSpeakers: true,
      voiceModelDownloaded: true,
      rememberedVoices: [
        {
          id: 7,
          name: "Priya Shah",
          email: "priya@example.com",
          meeting_count: 2,
        },
        { id: 8, name: "Lee Chan", meeting_count: 1 },
      ],
    });
    const rows = page.getByTestId("remembered-voice");
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText("Priya Shah");
    await expect(rows.nth(0)).toContainText(
      "priya@example.com · Heard in 2 meetings",
    );
    await expect(rows.nth(1)).toContainText("Heard in 1 meeting");

    await page
      .getByRole("button", { name: "Forget Priya Shah's voice" })
      .click();
    await expect(rows).toHaveCount(1);
    await expect(rows.nth(0)).toContainText("Lee Chan");
    expect(
      (await mockCalls(page, "delete_remembered_voice")).map((c) => c.args),
    ).toEqual([{ id: 7 }]);
  });

  test("a voice told apart during a call relabels its segment", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [{ ...CALL, segments: CALL.segments?.slice(0, 3) }],
      recordingMeetingId: CALL.id,
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others", null]);

    // The voice thread finds a second voice in the system audio.
    await mockEmit(page, "meeting-people-changed", {
      meeting_id: CALL.id,
      title: CALL.title,
      calendar_event_title: null,
      speakers: [
        {
          id: 301,
          meeting_id: CALL.id,
          key: "you",
          display_name: null,
          source: "self",
          email: null,
        },
        {
          id: 302,
          meeting_id: CALL.id,
          key: "others",
          display_name: null,
          source: "system",
          email: null,
        },
        {
          id: 303,
          meeting_id: CALL.id,
          key: "voice:2",
          display_name: null,
          source: "voice",
          email: null,
        },
      ],
      attendees: [],
    });
    await mockEmit(page, "meeting-segment-speaker", {
      meeting_id: CALL.id,
      segment_id: 3,
      speaker_id: 303,
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others", "Speaker 2"]);

    // Another meeting's change is ignored.
    await mockEmit(page, "meeting-segment-speaker", {
      meeting_id: 99,
      segment_id: 2,
      speaker_id: 303,
    });
    await expect
      .poll(() => speakerLabels(page, "live-transcript"))
      .toEqual(["You", "Others", "Speaker 2"]);
  });
});

test.describe("Live recording", () => {
  test("shows the transcript beside the notes, and adds a note on Enter", async ({
    page,
  }) => {
    await openMeetings(page, {
      meetings: [MEETING],
      recordingMeetingId: MEETING.id,
    });

    await expect(page.getByTestId("page-title")).toHaveText(MEETING.title);
    await expect(page.getByTestId("live-status")).toContainText("Recording");
    await expect(page.getByTestId("live-stop")).toHaveText("Stop and save");
    await expect(page.getByTestId("live-screenshot")).toBeVisible();
    await expect(page.getByTestId("live-capture-window")).toBeVisible();

    const transcript = page.getByTestId("live-transcript");
    await expect(transcript.getByTestId("timeline-row")).toHaveCount(5);
    // Notes and screenshots taken so far sit in their own column.
    const mine = page.locator(
      "[data-testid='timeline-row']:not([data-kind='segment'])",
    );
    await expect(mine).toHaveCount(5);

    const input = page.getByTestId("note-input");
    await input.fill("Ask about the label printer");
    await input.press("Enter");
    await expect(mine).toHaveCount(6);
    await expect(mine.last()).toContainText("Ask about the label printer");
    // While recording the backend stamps the time itself.
    const added = await mockCalls(page, "add_meeting_note");
    expect(added).toHaveLength(1);
    expect(added[0].args).toEqual({
      meetingId: 1,
      text: "Ask about the label printer",
      offsetSeconds: null,
    });

    // The list stays reachable, and offers the way back to the recording.
    await page.getByTestId("meeting-back").click();
    await expect(page.getByTestId("page-title")).toHaveText("Meetings");
    await expect(page.getByTestId("meetings-record")).toHaveCount(0);
    await page.getByTestId("meetings-return-to-live").click();
    await expect(page.getByTestId("live-stop")).toBeVisible();
  });
});

test.describe("After-meeting prompt", () => {
  test("the event opens it with the last project first and selected", async ({
    page,
  }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText("Send this meeting to Agent X?");
    await expect(dialog).toContainText(
      "Release planning and Intune rollout · 24 min",
    );
    const projects = page.getByTestId("send-prompt-project");
    await expect(projects).toHaveCount(3);
    await expect(projects.first()).toContainText("Warehouse platform");
    await expect(projects.first()).toContainText("Last used");
    await expect(projects.first()).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("send-prompt-send")).toHaveText(
      "Send to Warehouse platform",
    );
    await expect(page.getByTestId("send-prompt-notes")).toHaveText("3 notes");
    await expect(page.getByTestId("send-prompt-screenshots")).toHaveText(
      "2 screenshots",
    );
    // Nothing is sent by asking.
    expect(await mockCalls(page, "agent_system_send")).toHaveLength(0);
  });

  test("a question asked before the window opened is shown on start", async ({
    page,
  }) => {
    await installTauriMock(page, { ...CONNECTED, pendingPrompt: PROMPT });
    await page.goto("/");
    await expect(page.getByTestId("send-prompt")).toBeVisible();
    await expect(page.getByRole("dialog")).toContainText(
      "Send this meeting to Agent X?",
    );
  });

  test("the chosen project and the include toggles reach the send", async ({
    page,
  }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    // Find a project by name, then choose it.
    const search = page.getByTestId("send-prompt-search");
    await expect(search).toBeFocused();
    await search.fill("intune");
    const projects = page.getByTestId("send-prompt-project");
    await expect(projects).toHaveCount(1);
    await projects.first().click();
    await expect(projects.first()).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("send-prompt-send")).toHaveText(
      "Send to Intune rollout",
    );

    // Leave the screenshots out; the notes stay in.
    const screenshots = page.getByTestId("send-prompt-screenshots");
    await expect(screenshots).toHaveAttribute("aria-checked", "true");
    await screenshots.click();
    await expect(screenshots).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("send-prompt-notes")).toHaveAttribute(
      "aria-checked",
      "true",
    );

    await page.getByTestId("send-prompt-send").click();
    await expect(page.getByRole("dialog")).toContainText(
      "Sent to Intune rollout",
    );
    expect(await mockCalls(page, "agent_system_send")).toEqual([
      {
        cmd: "agent_system_send",
        args: {
          kind: "meeting",
          localId: 1,
          projectId: "intune",
          options: { include_notes: true, include_screenshots: false },
        },
      },
    ]);
    await expect(page.getByTestId("send-prompt-open")).toBeVisible();

    await page.getByTestId("send-prompt-done").click();
    await expect(page.getByTestId("send-prompt")).toHaveCount(0);
  });

  test("the keyboard can choose a project, and focus stays in the dialog", async ({
    page,
  }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    const projects = page.getByTestId("send-prompt-project");
    await expect(projects).toHaveCount(3);
    await expect(page.getByTestId("send-prompt-search")).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(projects.nth(0)).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(projects.nth(1)).toBeFocused();
    await expect(projects.nth(1)).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Tab");
    await expect(page.getByTestId("send-prompt-notes")).toBeFocused();
    await page.keyboard.press("Space");
    await expect(page.getByTestId("send-prompt-notes")).toHaveAttribute(
      "aria-checked",
      "false",
    );

    // Tabbing on never leaves the dialog for the page behind it.
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Tab");
      const inside = await page.evaluate(
        () =>
          document
            .querySelector("[role='dialog']")
            ?.contains(document.activeElement) ?? false,
      );
      expect(inside, `focus after ${i + 1} more tabs`).toBe(true);
    }
    await page.keyboard.press("Shift+Tab");
    expect(
      await page.evaluate(
        () =>
          document
            .querySelector("[role='dialog']")
            ?.contains(document.activeElement) ?? false,
      ),
    ).toBe(true);
  });

  test("Not now dismisses the question without sending", async ({ page }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    await page.getByTestId("send-prompt-not-now").click();
    await expect(page.getByTestId("send-prompt")).toHaveCount(0);
    expect(await mockCalls(page, "agent_system_dismiss_send_prompt")).toEqual([
      { cmd: "agent_system_dismiss_send_prompt", args: { meetingId: 1 } },
    ]);
    expect(await mockCalls(page, "agent_system_send")).toHaveLength(0);
    expect(
      await mockCalls(page, "change_agent_system_after_meeting_setting"),
    ).toHaveLength(0);
  });

  test("Escape is Not now", async ({ page }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    await page.keyboard.press("Escape");
    await expect(page.getByTestId("send-prompt")).toHaveCount(0);
    expect(
      await mockCalls(page, "agent_system_dismiss_send_prompt"),
    ).toHaveLength(1);
    expect(await mockCalls(page, "agent_system_send")).toHaveLength(0);
  });

  test("Don't ask again turns the question off", async ({ page }) => {
    await installTauriMock(page, CONNECTED);
    await page.goto("/");
    await askToSend(page);

    await page.getByTestId("send-prompt-never").click();
    await expect(page.getByTestId("send-prompt")).toHaveCount(0);
    expect(
      await mockCalls(page, "change_agent_system_after_meeting_setting"),
    ).toEqual([
      {
        cmd: "change_agent_system_after_meeting_setting",
        args: { mode: "never" },
      },
    ]);
    expect(await mockCalls(page, "agent_system_send")).toHaveLength(0);

    // The setting shows the choice, and can turn the question back on.
    await page.getByTestId("nav-settings").click();
    await page.getByTestId("settings-tab-agentSystem").click();
    const setting = page.getByTestId("after-meeting-setting");
    await expect(setting).toContainText("Don't ask");
    await setting.getByRole("button").first().click();
    await setting.getByRole("button", { name: "Ask where to send it" }).click();
    await expect(setting).toContainText("Ask where to send it");
    const changes = await mockCalls(
      page,
      "change_agent_system_after_meeting_setting",
    );
    expect(changes.map((call) => call.args.mode)).toEqual(["never", "ask"]);
  });

  test("a failed send keeps the dialog and can be retried", async ({
    page,
  }) => {
    await installTauriMock(page, { ...CONNECTED, sendFailures: 1 });
    await page.goto("/");
    await askToSend(page);

    await page.getByTestId("send-prompt-send").click();
    const error = page.getByTestId("send-prompt-error");
    await expect(error).toContainText("Could not reach Agent System.");
    // Still open, still on the same project, and the question still stands.
    await expect(page.getByTestId("send-prompt")).toBeVisible();
    await expect(
      page.getByTestId("send-prompt-project").first(),
    ).toHaveAttribute("aria-checked", "true");
    expect(
      await mockCalls(page, "agent_system_dismiss_send_prompt"),
    ).toHaveLength(0);
    const pending = await page.evaluate(() =>
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      (window as any).__TAURI_INTERNALS__.invoke(
        "agent_system_get_send_prompt",
      ),
    );
    expect(pending).toMatchObject({ meeting_id: 1 });

    const retry = page.getByTestId("send-prompt-send");
    await expect(retry).toHaveText("Retry");
    await retry.click();
    await expect(page.getByRole("dialog")).toContainText(
      "Sent to Warehouse platform",
    );
    await expect(error).toHaveCount(0);
    expect(await mockCalls(page, "agent_system_send")).toHaveLength(2);
  });
});
