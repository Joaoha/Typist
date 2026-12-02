// Runs before first paint in every window (main, overlay, scratchpad,
// transform picker, snip, screenshot editor, call prompt) so the saved
// colourway is applied without a flash.
// The value is a cache of the `accent_theme` setting, written by
// src/lib/theme.ts; keep the key and the list in sync with that file.
(function () {
  var themes = ["garnet", "lagoon", "periwinkle", "mulberry"];
  var theme = "garnet";
  try {
    var saved = window.localStorage.getItem("typist.accent_theme");
    if (saved && themes.indexOf(saved) !== -1) theme = saved;
  } catch (e) {
    // Storage unavailable: keep the default.
  }
  document.documentElement.setAttribute("data-theme", theme);
})();
