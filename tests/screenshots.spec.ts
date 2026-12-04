import { test, expect, type Locator, type Page } from "@playwright/test";
import {
  installTauriMock,
  mockCalls,
  mockEmit,
  type MockEditor,
  type MockMeeting,
  type TauriMockOptions,
} from "./support/tauriMock";

/**
 * Meeting screenshots: picking the area in the snip overlay, giving the
 * screenshot a title and annotations in the editor (straight after the
 * capture, and again later from the timeline), and the title showing where
 * the meeting is read.
 *
 * The overlay and the editor are their own windows in the app, so here each
 * is a page of its own with its own stand-in backend. Where the real backend
 * links two windows with an event, the test passes that event on.
 */

const MEETING: MockMeeting = {
  id: 1,
  title: "Release planning and Intune rollout",
  started_at: 1_764_212_400,
  duration_secs: 24 * 60 + 10,
  segments: [
    { start_ms: 18_000, text: "Thanks for joining. Two things today." },
    { start_ms: 222_000, text: "I'm sharing the rollout board now." },
  ],
  notes: [{ id: 1, text: "Release Thursday night.", offset_seconds: 80 }],
  screenshots: [
    {
      id: 1,
      title: "Rollout board",
      caption: "Pilot group only",
      offset_seconds: 231,
    },
    { id: 2, caption: null, offset_seconds: 513 },
  ],
};

/** The editor's picture: 800 x 500 image pixels. */
const IMAGE = { width: 800, height: 500 };

const STORED_ANNOTATIONS = JSON.stringify({
  version: 1,
  shapes: [
    {
      id: "a1",
      type: "arrow",
      color: "#e5484d",
      size: 3,
      x1: 100,
      y1: 100,
      x2: 300,
      y2: 100,
    },
    {
      id: "b1",
      type: "box",
      color: "#0090ff",
      size: 2,
      x: 400,
      y: 200,
      width: 200,
      height: 150,
    },
  ],
});

type SavedShape = Record<string, unknown> & { id: string; type: string };

const shapesOf = (annotations: unknown): SavedShape[] =>
  (JSON.parse(String(annotations)) as { shapes: SavedShape[] }).shapes;

/**
 * Check a saved shape's numbers, give or take a pixel: a pointer position
 * may be rounded to a whole pixel on its way to the page.
 */
const expectNear = (shape: SavedShape, expected: Record<string, number>) => {
  for (const [key, value] of Object.entries(expected)) {
    const actual = shape[key];
    expect(typeof actual, `${shape.type}.${key}`).toBe("number");
    expect(
      Math.abs((actual as number) - value),
      `${shape.type}.${key} is ${String(actual)}, expected about ${value}`,
    ).toBeLessThanOrEqual(1.5);
  }
};

/** Width and height of a PNG, from its header. */
const pngSize = (base64: unknown): { width: number; height: number } => {
  const bytes = Buffer.from(String(base64), "base64");
  expect(bytes.subarray(1, 4).toString("latin1")).toBe("PNG");
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
};

const openEditor = async (
  page: Page,
  editor: MockEditor,
  options: TauriMockOptions = {},
) => {
  await installTauriMock(page, { meetings: [MEETING], editor, ...options });
  await page.setViewportSize({ width: 900, height: 680 });
  await page.goto("/src/screenshot-editor/index.html");
  await expect(page.getByTestId("annotation-canvas")).toBeVisible();
};

/** A point on the canvas given in image pixels, as page coordinates. */
const at = async (canvas: Locator, x: number, y: number) => {
  const box = await canvas.boundingBox();
  if (!box) throw new Error("the canvas is not on screen");
  return {
    x: box.x + (x * box.width) / IMAGE.width,
    y: box.y + (y * box.height) / IMAGE.height,
  };
};

const drag = async (
  page: Page,
  canvas: Locator,
  from: [number, number],
  to: [number, number],
) => {
  const start = await at(canvas, ...from);
  const end = await at(canvas, ...to);
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move((start.x + end.x) / 2, (start.y + end.y) / 2);
  await page.mouse.move(end.x, end.y);
  await page.mouse.up();
};

const openLive = async (page: Page) => {
  await installTauriMock(page, {
    meetings: [MEETING],
    recordingMeetingId: MEETING.id,
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await page.getByTestId("nav-meetings").click();
  await expect(page.getByTestId("live-status")).toContainText("Recording");
};

const openDetail = async (page: Page, options: TauriMockOptions = {}) => {
  await installTauriMock(page, { meetings: [MEETING], ...options });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await page.getByTestId("nav-meetings").click();
  await page.getByTestId("meeting-row").first().click();
  await expect(page.getByTestId("page-title")).toHaveText(MEETING.title);
};

test.describe("Snip overlay", () => {
  const FRAME = { session_id: 7, width: 2560, height: 1600 };

  const openSnip = async (page: Page) => {
    await installTauriMock(page, {
      meetings: [MEETING],
      recordingMeetingId: MEETING.id,
      snipFrame: FRAME,
    });
    // A 2560 x 1600 screen at 200%: 1280 x 800 CSS pixels.
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto("/src/snip/index.html");
    await expect(page.getByTestId("snip-overlay")).toBeVisible();
  };

  test("dragging picks the area, reported with the size it was shown at", async ({
    page,
  }) => {
    await openSnip(page);
    await expect(page.getByTestId("snip-hint")).toContainText(
      "Drag to select an area",
    );

    await page.mouse.move(200, 150);
    await page.mouse.down();
    await page.mouse.move(400, 300);
    await page.mouse.move(600, 450);
    // The readout is in the screen's own pixels, not the window's.
    await expect(page.getByTestId("snip-selection")).toContainText("800 × 600");
    await expect(page.getByTestId("snip-hint")).toHaveCount(0);
    await page.mouse.up();

    await expect(page.getByTestId("snip-overlay")).toHaveCount(0);
    const finished = await mockCalls(page, "finish_snip");
    expect(finished).toHaveLength(1);
    expect(finished[0].args).toEqual({
      sessionId: 7,
      selection: {
        x: 200,
        y: 150,
        width: 400,
        height: 300,
        view_width: 1280,
        view_height: 800,
      },
    });
    expect(await mockCalls(page, "cancel_snip")).toHaveLength(0);
  });

  test("a drag from the bottom right works, and a click is not a selection", async ({
    page,
  }) => {
    await openSnip(page);

    await page.mouse.click(300, 300);
    await expect(page.getByTestId("snip-overlay")).toBeVisible();
    expect(await mockCalls(page, "finish_snip")).toHaveLength(0);

    await page.mouse.move(900, 700);
    await page.mouse.down();
    await page.mouse.move(500, 400);
    await page.mouse.up();
    const finished = await mockCalls(page, "finish_snip");
    expect(finished).toHaveLength(1);
    expect(finished[0].args.selection).toMatchObject({
      x: 500,
      y: 400,
      width: 400,
      height: 300,
    });
  });

  test("a refused selection keeps the overlay open for another try", async ({
    page,
  }) => {
    await openSnip(page);

    // The stand-in backend refuses anything under 8 pixels, as the real
    // one refuses a region that is too small in the image.
    await page.mouse.move(100, 100);
    await page.mouse.down();
    await page.mouse.move(106, 300);
    await page.mouse.up();
    await expect(page.getByTestId("snip-error")).toContainText(
      "The selection is too small",
    );
    await expect(page.getByTestId("snip-overlay")).toBeVisible();

    await page.mouse.move(100, 100);
    await page.mouse.down();
    await page.mouse.move(400, 300);
    await page.mouse.up();
    await expect(page.getByTestId("snip-overlay")).toHaveCount(0);
    expect(await mockCalls(page, "finish_snip")).toHaveLength(2);
  });

  test("Escape cancels and Enter keeps the whole screen", async ({ page }) => {
    await openSnip(page);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("snip-overlay")).toHaveCount(0);
    expect((await mockCalls(page, "cancel_snip"))[0].args).toEqual({
      sessionId: 7,
    });
    expect(await mockCalls(page, "finish_snip")).toHaveLength(0);

    await openSnip(page);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("snip-overlay")).toHaveCount(0);
    expect((await mockCalls(page, "finish_snip"))[0].args).toEqual({
      sessionId: 7,
      selection: null,
    });
  });

  test("with no snip waiting the window shows nothing", async ({ page }) => {
    await installTauriMock(page, { meetings: [MEETING] });
    await page.goto("/src/snip/index.html");
    await expect
      .poll(async () => (await mockCalls(page, "get_snip_frame")).length)
      .toBeGreaterThan(0);
    await expect(page.getByTestId("snip-overlay")).toHaveCount(0);
  });
});

test.describe("Screenshot editor", () => {
  test("straight after a capture: name it, draw on it, save", async ({
    page,
  }) => {
    await openEditor(page, { assetId: 2, ...IMAGE, fresh: true });

    // The title is the first thing asked for.
    const title = page.getByTestId("screenshot-title-input");
    await expect(title).toBeFocused();
    await expect(title).toHaveValue("");
    await expect(page.getByTestId("annotation-count")).toHaveText(
      "0 annotations",
    );
    await title.fill("Open issues before go-live");

    const canvas = page.getByTestId("annotation-canvas");
    await page.getByTestId("tool-arrow").click();
    await expect(page.getByTestId("tool-arrow")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await drag(page, canvas, [100, 100], [300, 200]);
    await page.getByTestId("tool-box").click();
    await drag(page, canvas, [600, 400], [400, 250]);
    await page.getByTestId("tool-pen").click();
    await drag(page, canvas, [50, 400], [150, 450]);
    await page.getByTestId("tool-highlighter").click();
    await drag(page, canvas, [200, 50], [500, 50]);
    await page.getByTestId("tool-text").click();
    const spot = await at(canvas, 420, 120);
    await page.mouse.click(spot.x, spot.y);
    const text = page.getByTestId("annotation-text-input");
    await expect(text).toBeFocused();
    await text.fill("Blocked on the printer fix");
    await text.press("Enter");
    await expect(text).toHaveCount(0);
    await expect(canvas).toHaveAttribute("data-shape-count", "5");
    await expect(page.getByTestId("annotation-count")).toHaveText(
      "5 annotations",
    );

    await page.getByTestId("screenshot-save").click();
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);

    const saves = await mockCalls(page, "save_screenshot_edit");
    expect(saves).toHaveLength(1);
    const saved = saves[0].args;
    expect(saved.assetId).toBe(2);
    expect(saved.title).toBe("Open issues before go-live");
    // The drawing is stored as data, in the picture's own pixels.
    const shapes = shapesOf(saved.annotations);
    expect(shapes.map((s) => s.type)).toEqual([
      "arrow",
      "box",
      "pen",
      "highlighter",
      "text",
    ]);
    expectNear(shapes[0], { x1: 100, y1: 100, x2: 300, y2: 200 });
    // Drawn from the bottom right, stored from the top left.
    expectNear(shapes[1], { x: 400, y: 250, width: 200, height: 150 });
    expect(shapes[3].color).toBe("#ffc53d");
    expect(shapes[4].text).toBe("Blocked on the printer fix");
    expectNear(shapes[4], { x: 420, y: 120 });
    // The flattened copy is a PNG of exactly the original's size.
    expect(pngSize(saved.renderedBase64)).toEqual(IMAGE);
  });

  test("the title alone is saved with Enter, without a flattened copy", async ({
    page,
  }) => {
    await openEditor(page, { assetId: 2, ...IMAGE, fresh: true });
    const title = page.getByTestId("screenshot-title-input");
    await title.fill("  Pricing table  ");
    await title.press("Enter");
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);
    expect((await mockCalls(page, "save_screenshot_edit"))[0].args).toEqual({
      assetId: 2,
      title: "Pricing table",
      annotations: null,
      renderedBase64: null,
    });
  });

  test("closing without a change saves nothing", async ({ page }) => {
    await openEditor(page, { assetId: 1, ...IMAGE });
    await expect(page.getByTestId("screenshot-title-input")).toHaveValue(
      "Rollout board",
    );
    await page.keyboard.press("Escape");
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);
    expect(await mockCalls(page, "save_screenshot_edit")).toHaveLength(0);
  });

  test("reopened later, earlier annotations can be moved, recoloured and removed", async ({
    page,
  }) => {
    await openEditor(page, {
      assetId: 1,
      ...IMAGE,
      annotations: STORED_ANNOTATIONS,
    });
    const canvas = page.getByTestId("annotation-canvas");
    await expect(canvas).toHaveAttribute("data-shape-count", "2");
    // Reopened on a drawing, the tool that edits it is ready.
    await expect(page.getByTestId("tool-select")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(page.getByTestId("annotation-delete")).toBeDisabled();

    // Move the arrow 100 right and 50 down.
    await drag(page, canvas, [200, 100], [300, 150]);
    await expect(canvas).toHaveAttribute("data-selected", "a1");
    // Recolour it while it is selected.
    await page.getByTestId("ink-colour").nth(2).click();

    // Select the box by its outline and remove it.
    const edge = await at(canvas, 400, 275);
    await page.mouse.click(edge.x, edge.y);
    await expect(canvas).toHaveAttribute("data-selected", "b1");
    await page.keyboard.press("Delete");
    await expect(canvas).toHaveAttribute("data-shape-count", "1");

    // Undo brings the box back; redo removes it again.
    await page.getByTestId("annotation-undo").click();
    await expect(canvas).toHaveAttribute("data-shape-count", "2");
    await page.getByTestId("annotation-redo").click();
    await expect(canvas).toHaveAttribute("data-shape-count", "1");

    await page.getByTestId("screenshot-save").click();
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);
    const saved = (await mockCalls(page, "save_screenshot_edit"))[0].args;
    expect(saved.title).toBe("Rollout board");
    const shapes = shapesOf(saved.annotations);
    expect(shapes).toHaveLength(1);
    expect(shapes[0]).toMatchObject({
      id: "a1",
      type: "arrow",
      color: "#30a46c",
    });
    // Moved 100 right and 50 down from where it was stored.
    expectNear(shapes[0], { x1: 200, y1: 150, x2: 400, y2: 150 });
    expect(pngSize(saved.renderedBase64)).toEqual(IMAGE);
  });

  test("removing every annotation goes back to the original picture", async ({
    page,
  }) => {
    await openEditor(page, {
      assetId: 1,
      ...IMAGE,
      annotations: STORED_ANNOTATIONS,
    });
    await page.getByTestId("annotation-clear").click();
    await expect(page.getByTestId("annotation-count")).toHaveText(
      "0 annotations",
    );
    await page.getByTestId("screenshot-save").click();
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);
    expect((await mockCalls(page, "save_screenshot_edit"))[0].args).toEqual({
      assetId: 1,
      title: "Rollout board",
      annotations: null,
      renderedBase64: null,
    });
  });

  test("the window's close button saves first, and delete asks first", async ({
    page,
  }) => {
    await openEditor(page, { assetId: 2, ...IMAGE, fresh: true });
    await page.getByTestId("screenshot-title-input").fill("Named on the way");
    // What the backend sends when the title bar's close button is pressed.
    // (Repeated until the window has started listening.)
    await expect(async () => {
      await mockEmit(page, "screenshot-editor-close-requested", null);
      expect(
        (await mockCalls(page, "close_screenshot_editor")).length,
      ).toBeGreaterThan(0);
    }).toPass();
    expect((await mockCalls(page, "save_screenshot_edit"))[0].args.title).toBe(
      "Named on the way",
    );

    await openEditor(page, { assetId: 2, ...IMAGE, fresh: true });
    await page.getByTestId("screenshot-discard").click();
    expect(await mockCalls(page, "delete_meeting_asset")).toHaveLength(0);
    await page.getByTestId("screenshot-discard-confirm").click();
    await expect
      .poll(() => mockCalls(page, "close_screenshot_editor"))
      .toHaveLength(1);
    expect((await mockCalls(page, "delete_meeting_asset"))[0].args).toEqual({
      assetId: 2,
    });
    expect(await mockCalls(page, "save_screenshot_edit")).toHaveLength(0);
  });
});

test.describe("Screenshots in a meeting", () => {
  test("the Screenshot button opens the snip, and the result lands in the timeline with its title", async ({
    page,
    context,
  }) => {
    await openLive(page);
    const mine = page.locator(
      "[data-testid='timeline-row'][data-kind='asset']",
    );
    await expect(mine).toHaveCount(2);

    // 1. The button asks for a region; nothing is captured yet.
    await page.getByTestId("live-screenshot").click();
    await expect
      .poll(() => mockCalls(page, "capture_meeting_screenshot"))
      .toHaveLength(1);
    expect(
      (await mockCalls(page, "capture_meeting_screenshot"))[0].args,
    ).toEqual({ target: "region", caption: null });
    await expect(mine).toHaveCount(2);

    // 2. The overlay window: drag the area.
    const snip = await context.newPage();
    await installTauriMock(snip, {
      meetings: [MEETING],
      recordingMeetingId: MEETING.id,
      snipFrame: { session_id: 3, width: 1920, height: 1080 },
    });
    await snip.setViewportSize({ width: 1280, height: 720 });
    await snip.goto("/src/snip/index.html");
    await expect(snip.getByTestId("snip-overlay")).toBeVisible();
    await snip.mouse.move(100, 100);
    await snip.mouse.down();
    await snip.mouse.move(700, 500);
    await snip.mouse.up();
    await expect(snip.getByTestId("snip-overlay")).toHaveCount(0);
    expect(await mockCalls(snip, "finish_snip")).toHaveLength(1);
    await snip.close();

    // The backend announces the new screenshot to the meeting window.
    const captured = {
      id: 50,
      meeting_id: MEETING.id,
      kind: "screenshot",
      file_path: "/meetings/1/50.png",
      mime: "image/png",
      title: null,
      caption: null,
      annotated: false,
      offset_seconds: 900,
      created_at: MEETING.started_at,
    };
    await mockEmit(page, "meeting-asset-added", captured);
    await expect(mine).toHaveCount(3);
    await expect(mine.last().getByTestId("screenshot-title")).toHaveCount(0);

    // 3. The editor window, opened straight after: title it and annotate.
    const editor = await context.newPage();
    await installTauriMock(editor, {
      meetings: [
        {
          ...MEETING,
          screenshots: [{ id: 50, caption: null, offset_seconds: 900 }],
        },
      ],
      editor: { assetId: 50, ...IMAGE, fresh: true },
    });
    await editor.setViewportSize({ width: 900, height: 680 });
    await editor.goto("/src/screenshot-editor/index.html");
    const title = editor.getByTestId("screenshot-title-input");
    await expect(title).toBeFocused();
    await title.fill("Pilot results by site");
    await editor.getByTestId("tool-box").click();
    await drag(
      editor,
      editor.getByTestId("annotation-canvas"),
      [100, 100],
      [400, 300],
    );
    await editor.getByTestId("screenshot-save").click();
    await expect
      .poll(() => mockCalls(editor, "close_screenshot_editor"))
      .toHaveLength(1);
    const saved = (await mockCalls(editor, "save_screenshot_edit"))[0].args;
    expect(saved).toMatchObject({
      assetId: 50,
      title: "Pilot results by site",
    });
    expect(shapesOf(saved.annotations)).toHaveLength(1);
    await editor.close();

    // 4. The backend announces the edit; the timeline shows the title and
    // loads the annotated picture.
    const thumbnailsBefore = (
      await mockCalls(page, "read_meeting_asset_thumbnail")
    ).length;
    await mockEmit(page, "meeting-asset-updated", {
      ...captured,
      title: saved.title,
      annotated: true,
      file_path: "/meetings/1/50.annotated-1.png",
    });
    await expect(mine.last().getByTestId("screenshot-title")).toHaveText(
      "Pilot results by site",
    );
    await expect
      .poll(
        async () =>
          (await mockCalls(page, "read_meeting_asset_thumbnail")).length,
      )
      .toBe(thumbnailsBefore + 1);
  });

  test("the whole screen and the active window can still be captured", async ({
    page,
  }) => {
    await openLive(page);
    const mine = page.locator(
      "[data-testid='timeline-row'][data-kind='asset']",
    );
    await expect(mine).toHaveCount(2);

    await page.getByTestId("live-capture-screen").click();
    await expect(mine).toHaveCount(3);
    await page.getByTestId("live-capture-window").click();
    await expect(mine).toHaveCount(4);
    const calls = await mockCalls(page, "capture_meeting_screenshot");
    expect(calls.map((call) => call.args.target)).toEqual([
      "screen",
      "active_window",
    ]);
  });

  test("the timeline shows each title, and opens the editor on a screenshot", async ({
    page,
  }) => {
    await openDetail(page);
    const shots = page
      .getByTestId("meeting-timeline")
      .locator("[data-testid='timeline-row'][data-kind='asset']");
    await expect(shots).toHaveCount(2);
    await expect(shots.first().getByTestId("screenshot-title")).toHaveText(
      "Rollout board",
    );
    await expect(shots.first()).toContainText("Pilot group only");
    await expect(shots.last().getByTestId("screenshot-title")).toHaveCount(0);

    // Annotate later, from the timeline.
    await shots.last().getByTestId("screenshot-annotate").click();
    await expect
      .poll(() => mockCalls(page, "open_screenshot_editor"))
      .toHaveLength(1);
    expect((await mockCalls(page, "open_screenshot_editor"))[0].args).toEqual({
      assetId: 2,
    });

    // What the editor saved arrives as an event.
    await mockEmit(page, "meeting-asset-updated", {
      id: 2,
      meeting_id: 1,
      kind: "screenshot",
      file_path: "/meetings/1/2.annotated-1.png",
      mime: "image/png",
      title: "Open issues before go-live",
      caption: null,
      annotated: true,
      offset_seconds: 513,
      created_at: MEETING.started_at,
    });
    await expect(shots.last().getByTestId("screenshot-title")).toHaveText(
      "Open issues before go-live",
    );

    // Deleted from the editor: it leaves the timeline and the count.
    await mockEmit(page, "meeting-asset-removed", { id: 2, meeting_id: 1 });
    await expect(shots).toHaveCount(1);
    await expect(page.getByTestId("meeting-meta")).toContainText(
      "1 screenshot",
    );
  });

  test("a title can be set from the open screenshot, which also leads to the editor", async ({
    page,
  }) => {
    await openDetail(page);
    const shots = page
      .getByTestId("meeting-timeline")
      .locator("[data-testid='timeline-row'][data-kind='asset']");
    await shots.last().getByTestId("screenshot-thumbnail").click();

    await page.getByTestId("lightbox-edit").click();
    const input = page.getByTestId("lightbox-title-input");
    await expect(input).toBeFocused();
    await input.fill("Open issues");
    await input.press("Enter");
    await expect(page.getByTestId("lightbox-title")).toHaveText("Open issues");
    expect(
      (await mockCalls(page, "update_meeting_asset_title"))[0].args,
    ).toEqual({ assetId: 2, title: "Open issues" });
    // The caption was not touched, so it is not written.
    expect(await mockCalls(page, "update_meeting_asset_caption")).toHaveLength(
      0,
    );

    await page.getByTestId("lightbox-annotate").click();
    await expect(page.getByTestId("lightbox-annotate")).toHaveCount(0);
    expect((await mockCalls(page, "open_screenshot_editor"))[0].args).toEqual({
      assetId: 2,
    });
    await expect(shots.last().getByTestId("screenshot-title")).toHaveText(
      "Open issues",
    );
  });

  test("a titled, annotated screenshot is part of what is sent", async ({
    page,
  }) => {
    await openDetail(page, {
      brandName: "Agent X",
      paired: true,
      projects: [{ id: "intune", name: "Intune rollout" }],
      lastProjectId: "intune",
    });
    // Title it the quick way, so the backend holds the title before the send.
    const shots = page
      .getByTestId("meeting-timeline")
      .locator("[data-testid='timeline-row'][data-kind='asset']");
    await shots.last().getByTestId("screenshot-thumbnail").click();
    await page.getByTestId("lightbox-edit").click();
    await page.getByTestId("lightbox-title-input").fill("Open issues");
    await page.getByTestId("lightbox-save").click();
    await expect(page.getByTestId("lightbox-title")).toHaveText("Open issues");
    await page.keyboard.press("Escape");

    await page.getByTestId("meeting-send").click();
    await expect(page.getByTestId("send-prompt-screenshots")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await page.getByTestId("send-prompt-send").click();
    await expect
      .poll(() => mockCalls(page, "agent_system_send"))
      .toHaveLength(1);
    // The window sends the meeting's id and what to include; the backend
    // builds the Markdown and the images (with each title) from its store,
    // which the Rust tests cover. The title was stored before the send.
    expect(
      (await mockCalls(page, "update_meeting_asset_title"))[0].args,
    ).toEqual({ assetId: 2, title: "Open issues" });
    expect((await mockCalls(page, "agent_system_send"))[0].args).toMatchObject({
      kind: "meeting",
      localId: 1,
      projectId: "intune",
    });
  });
});
