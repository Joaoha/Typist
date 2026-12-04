import { test, expect, type Page } from "@playwright/test";
import { installTauriMock, mockCalls } from "./support/tauriMock";

/**
 * The auto-record prompt window: Typist's own "Record this call?" popup in
 * the corner of the screen, in place of the system message box.
 */

const PROMPT = { id: 3, app: "Microsoft Teams", remaining_secs: 30 };

const openPrompt = async (page: Page) => {
  await installTauriMock(page, {
    responses: { get_call_prompt: PROMPT, answer_call_prompt: null },
  });
  await page.setViewportSize({ width: 360, height: 150 });
  await page.goto("/src/call-prompt/index.html");
  await expect(page.getByTestId("call-prompt")).toContainText(
    "A Microsoft Teams call is in progress.",
  );
};

test.describe("Call prompt", () => {
  test("names the app, counts down, and Record starts the meeting", async ({
    page,
  }) => {
    await openPrompt(page);
    const prompt = page.getByTestId("call-prompt");
    await expect(prompt).toContainText("Call detected");
    await expect(prompt).toContainText(/Dismissing in \d+ s/);

    await page.getByTestId("call-prompt-record").click();
    await expect
      .poll(() => mockCalls(page, "answer_call_prompt"))
      .toHaveLength(1);
    expect((await mockCalls(page, "answer_call_prompt"))[0].args).toEqual({
      id: 3,
      record: true,
    });
    // Answered once: the buttons stand down.
    await expect(page.getByTestId("call-prompt-record")).toBeDisabled();
  });

  test("Enter records and Escape dismisses", async ({ page }) => {
    await openPrompt(page);
    await page.keyboard.press("Escape");
    await expect
      .poll(() => mockCalls(page, "answer_call_prompt"))
      .toHaveLength(1);
    expect((await mockCalls(page, "answer_call_prompt"))[0].args).toEqual({
      id: 3,
      record: false,
    });

    await openPrompt(page);
    await page.keyboard.press("Enter");
    await expect
      .poll(() => mockCalls(page, "answer_call_prompt"))
      .toHaveLength(1);
    expect((await mockCalls(page, "answer_call_prompt"))[0].args).toEqual({
      id: 3,
      record: true,
    });
  });

  test("Dismiss leaves the call unrecorded", async ({ page }) => {
    await openPrompt(page);
    await page.getByTestId("call-prompt-dismiss").click();
    await expect
      .poll(() => mockCalls(page, "answer_call_prompt"))
      .toHaveLength(1);
    expect((await mockCalls(page, "answer_call_prompt"))[0].args).toEqual({
      id: 3,
      record: false,
    });
  });
});
