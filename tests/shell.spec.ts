import { test, expect } from "@playwright/test";
import { installTauriMock } from "./support/tauriMock";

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

    const origins: Record<string, { x: number; y: number; column: number }> =
      {};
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
      origins[section] = { x: box!.x, y: box!.y, column: column!.width };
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
    }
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
