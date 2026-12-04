import { useEffect, useRef } from "react";

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

const focusableIn = (root: HTMLElement): HTMLElement[] =>
  Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (element) => element.getClientRects().length > 0,
  );

/**
 * Keyboard behaviour of a modal dialog. While mounted: focus moves into the
 * dialog (to `[data-autofocus]`, else its first control), Tab and Shift+Tab
 * stay inside it, and Escape calls `onEscape`. When it unmounts, focus goes
 * back to where it was.
 */
export const useDialogFocus = <T extends HTMLElement>(onEscape: () => void) => {
  const ref = useRef<T>(null);
  const escape = useRef(onEscape);
  escape.current = onEscape;

  useEffect(() => {
    const root = ref.current;
    if (!root) return;
    const previous = document.activeElement as HTMLElement | null;
    const first =
      root.querySelector<HTMLElement>("[data-autofocus]") ??
      focusableIn(root)[0] ??
      root;
    first.focus();

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        escape.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusableIn(root);
      if (items.length === 0) {
        event.preventDefault();
        root.focus();
        return;
      }
      const active = document.activeElement as HTMLElement | null;
      const index = active ? items.indexOf(active) : -1;
      const outside = !active || !root.contains(active);
      if (event.shiftKey && (outside || index <= 0)) {
        event.preventDefault();
        items[items.length - 1].focus();
      } else if (!event.shiftKey && (outside || index === items.length - 1)) {
        event.preventDefault();
        items[0].focus();
      }
    };
    // Capture on the document so the trap also holds when focus has slipped
    // out of the dialog (a click on the backdrop, a control that went away).
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown, true);
      if (previous && document.contains(previous)) previous.focus();
    };
  }, []);

  return ref;
};
