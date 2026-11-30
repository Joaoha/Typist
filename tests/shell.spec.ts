import { test, expect } from "@playwright/test";
import { installTauriMock, mockCalls } from "./support/tauriMock";

/**
 * The app shell, rendered in a browser against a stand-in for the Tauri
 * bridge: every section uses the one page frame, the sidebar is grouped as
 * designed, and the colour theme follows the saved setting.
 */

const MAIN_SECTIONS = [
  "home",
  "meetings",
  "scratchpad",
  "insights",
  "dictionary",
  "snippets",
  "style",
  "transforms",
  "settings",
];

test.describe("App shell", () => {
  test("every section starts its title and content in the same place", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.setViewportSize({ width: 1120, height: 760 });
    await page.goto("/");

    const origins: Record<
      string,
      { x: number; y: number; column: number; left: number }
    > = {};
    for (const section of MAIN_SECTIONS) {
      await page.getByTestId(`nav-${section}`).click();
      await expect(page.getByTestId(`nav-${section}`)).toHaveAttribute(
        "data-active",
        "true",
      );
      const title = page.getByTestId("page-title");
      await expect(title).toHaveCount(1);
      await expect(title).not.toBeEmpty();
      const box = await title.boundingBox();
      const column = await page
        .getByTestId("page")
        .locator("header")
        .boundingBox();
      expect(box).not.toBeNull();
      expect(column).not.toBeNull();
      origins[section] = {
        x: box!.x,
        y: box!.y,
        column: column!.width,
        left: column!.x,
      };
    }

    const reference = origins.home;
    for (const section of MAIN_SECTIONS) {
      expect(origins[section].x, `${section} title x`).toBeCloseTo(
        reference.x,
        1,
      );
      expect(origins[section].y, `${section} title y`).toBeCloseTo(
        reference.y,
        1,
      );
      expect(origins[section].column, `${section} column width`).toBeCloseTo(
        reference.column,
        1,
      );
      expect(origins[section].left, `${section} column left`).toBeCloseTo(
        reference.left,
        1,
      );
    }

    // The title bar is a row above the shell: it takes its own height and
    // nothing else. The column still starts 40px in from the 224px sidebar,
    // and the title hangs 26px below the bar.
    const bar = await page.getByTestId("title-bar").boundingBox();
    expect(bar).toEqual({ x: 0, y: 0, width: 1120, height: 32 });
    expect(reference.left).toBeCloseTo(224 + 40, 1);
    expect(reference.y).toBeCloseTo(32 + 26, 1);
    const sidebar = await page.getByRole("navigation").boundingBox();
    expect(sidebar).toMatchObject({ x: 0, y: 32, width: 224 });
  });

  test("the title bar drags the window and carries working controls", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.setViewportSize({ width: 1120, height: 760 });
    await page.goto("/");
    await expect(page.getByTestId("nav-home")).toBeVisible();

    // The whole bar is the drag region (Tauri moves the window from the
    // element carrying this attribute, and maximises it on a double click).
    const drag = page.getByTestId("title-bar-drag");
    await expect(drag).toHaveAttribute("data-tauri-drag-region", "true");
    expect(await drag.boundingBox()).toEqual({
      x: 0,
      y: 0,
      width: 1120,
      height: 32,
    });
    // Nothing but the controls sits in the pointer's way.
    const hit = await page.evaluate(() =>
      [20, 300, 900].map((x) =>
        document.elementFromPoint(x, 16)?.getAttribute("data-testid"),
      ),
    );
    expect(hit).toEqual(["title-bar-drag", "title-bar-drag", "title-bar-drag"]);

    // With the sidebar showing, the wordmark is in the sidebar, not the bar.
    const bar = page.getByTestId("title-bar");
    await expect(bar.getByText("Typist")).toBeHidden();

    const controls = page.getByRole("group", { name: "Window controls" });
    const minimise = controls.getByRole("button", { name: "Minimise" });
    const maximise = controls.getByRole("button", { name: "Maximise" });
    const close = controls.getByRole("button", { name: "Close" });
    // They sit in the top right corner, close last.
    const closeBox = await close.boundingBox();
    expect(closeBox).toEqual({ x: 1120 - 46, y: 0, width: 46, height: 32 });

    await minimise.click();
    await maximise.click();
    await close.click();
    expect(await mockCalls(page, "plugin:window|minimize")).toHaveLength(1);
    expect(await mockCalls(page, "plugin:window|toggle_maximize")).toHaveLength(
      1,
    );
    // Close asks the window to close; the backend decides between hiding to
    // the tray and quitting, as it did for the native button.
    expect(await mockCalls(page, "plugin:window|close")).toHaveLength(1);
    expect(await mockCalls(page, "plugin:window|destroy")).toHaveLength(0);

    // Reachable from the keyboard, with a visible focus ring.
    await minimise.focus();
    await page.keyboard.press("Tab");
    await expect(maximise).toBeFocused();
    const outline = await maximise.evaluate(
      (element) => getComputedStyle(element).outlineStyle,
    );
    expect(outline).toBe("solid");
    await page.keyboard.press("Enter");
    expect(await mockCalls(page, "plugin:window|toggle_maximize")).toHaveLength(
      2,
    );
  });

  test("the maximise control offers Restore on a maximised window", async ({
    page,
  }) => {
    await installTauriMock(page, {
      responses: { "plugin:window|is_maximized": true },
    });
    await page.goto("/");

    const controls = page.getByRole("group", { name: "Window controls" });
    await expect(
      controls.getByRole("button", { name: "Restore" }),
    ).toBeVisible();
    await expect(
      controls.getByRole("button", { name: "Maximise" }),
    ).toHaveCount(0);
  });

  test("screens without a sidebar keep the title bar, with the name in it", async ({
    page,
  }) => {
    // No models yet, so the app opens on first-run setup.
    await installTauriMock(page, {
      responses: { has_any_models_available: false },
    });
    await page.goto("/");

    const bar = page.getByTestId("title-bar");
    await expect(bar).toBeVisible();
    await expect(bar.getByText("Typist")).toBeVisible();
    await expect(page.getByTestId("title-bar-close")).toBeVisible();
    await expect(page.getByRole("navigation")).toHaveCount(0);
    // The screen fills what is left under the bar, without scrolling the window.
    const overflow = await page.evaluate(
      () => document.documentElement.scrollHeight - window.innerHeight,
    );
    expect(overflow).toBe(0);
  });

  test("the sidebar groups the writing tools and keeps Settings last", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    // The sidebar renders once the start-up checks have answered.
    await expect(page.getByTestId("nav-home")).toBeVisible();

    const items = await page
      .getByRole("navigation")
      .locator("[data-testid^='nav-']")
      .evaluateAll((nodes) =>
        nodes.map((node) => node.getAttribute("data-testid")),
      );
    expect(items).toEqual([
      "nav-home",
      "nav-meetings",
      "nav-scratchpad",
      "nav-insights",
      "nav-dictionary",
      "nav-snippets",
      "nav-style",
      "nav-transforms",
      "nav-settings",
    ]);
    // Nothing to connect to in an unbranded build: no connection row and no
    // edition line under the wordmark.
    await expect(page.getByTestId("nav-connection")).toHaveCount(0);
    await expect(page.getByTestId("lockup-host")).toHaveCount(0);
  });

  test("a branded, connected build shows the edition and the account", async ({
    page,
  }) => {
    await installTauriMock(page, { brandName: "Agent Purple", paired: true });
    await page.goto("/");

    const sidebar = page.getByRole("navigation");
    await expect(sidebar).toContainText("for Agent Purple");
    const connection = page.getByTestId("nav-connection");
    await expect(connection).toContainText("Agent Purple");
    await expect(connection).toContainText("sam@example.com");
    // The state is a badge, not a coloured dot.
    await expect(page.getByTestId("connection-badge")).toHaveText("Connected");

    await connection.click();
    await expect(page.getByTestId("settings-tab-agentSystem")).toHaveAttribute(
      "aria-selected",
      "true",
    );
  });

  test("settings tabs are a sub-navigation and stay reachable", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await page.getByTestId("nav-settings").click();

    for (const tab of [
      "general",
      "models",
      "advanced",
      "history",
      "about",
      "agentSystem",
    ]) {
      await page.getByTestId(`settings-tab-${tab}`).click();
      await expect(page.getByTestId(`settings-tab-${tab}`)).toHaveAttribute(
        "aria-selected",
        "true",
      );
      await expect(page.getByTestId("page-title")).toHaveText("Settings");
    }
  });

  test("the saved colour theme is applied and can be changed", async ({
    page,
  }) => {
    await installTauriMock(page, { accentTheme: "lagoon" });
    await page.goto("/");

    const root = page.locator("html");
    await expect(root).toHaveAttribute("data-theme", "lagoon");

    await page.getByTestId("nav-settings").click();
    await page.getByTestId("settings-tab-general").click();
    await expect(page.getByTestId("accent-theme-lagoon")).toHaveAttribute(
      "aria-checked",
      "true",
    );

    await page.getByTestId("accent-theme-mulberry").click();
    await expect(root).toHaveAttribute("data-theme", "mulberry");
    const accent = await root.evaluate((element) =>
      getComputedStyle(element).getPropertyValue("--accent").trim(),
    );
    expect(accent.toLowerCase()).toBe("#6a2678");

    // The choice is cached so the next window paints with it straight away.
    const cached = await page.evaluate(() =>
      window.localStorage.getItem("typist.accent_theme"),
    );
    expect(cached).toBe("mulberry");
  });
});
