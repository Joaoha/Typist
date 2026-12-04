// scripts/generate-icons.mjs — Rebuild every icon the app ships from the mark.
//
// Usage: bun scripts/generate-icons.mjs   (or: node scripts/generate-icons.mjs)
//
// The one source is src-tauri/icons/source/typist-mark.svg (the same drawing
// as src/components/brand/Mark.tsx). From it this script writes:
//
//   src-tauri/icons/                 the default (Garnet) app icon set
//   src-tauri/icons/<edition>/       the edition sets named in EDITIONS
//   src-tauri/resources/*.png        the tray icons
//
// Rasterising is done by `tauri icon`, so nothing beyond the repo's own
// dev dependencies is needed. Two things are done by hand here because
// `tauri icon` only scales one drawing:
//
//   - At 16, 24 and 32 px the mark's 4/48 bars fall between pixels and turn to
//     mush, so those sizes use a simplified drawing on a whole-pixel grid
//     (SMALL_16 and SMALL_24 below). icon.ico and icon.icns are assembled here
//     so they can carry those drawings at the small sizes.
//   - Tray icons are the glyph alone, drawn on a 16 px grid and exported at
//     64 px (4x, so Windows scales it down cleanly to 16 and 32).

import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const iconsDir = join(root, "src-tauri", "icons");
const resourcesDir = join(root, "src-tauri", "resources");
const sourcePath = join(iconsDir, "source", "typist-mark.svg");

// Accents are the light-mode values in src/styles/tokens.css.
const GARNET = "#8e2445";
const MULBERRY = "#6a2678";
// The recording state colour (tokens.css --recording), dark and light mode.
const RECORDING_ON_DARK = "#e5566f";
const RECORDING_ON_LIGHT = "#c2334d";
// Tray glyph colours: white on a dark taskbar, ink on a light one.
const ON_DARK = "#ffffff";
const ON_LIGHT = "#1c1a1e";

/** Edition icon sets: folder under src-tauri/icons and tile colour. */
const EDITIONS = [
  { dir: "agentx", accent: GARNET },
  { dir: "agent-purple", accent: MULBERRY },
];

// ---------------------------------------------------------------------------
// Drawings
// ---------------------------------------------------------------------------

const source = readFileSync(sourcePath, "utf8");
const sourceAccent = source.match(
  /id="tile"[^>]*fill="(#[0-9a-fA-F]{6})"/,
)?.[1];
const sourceGlyph = source.match(/<g id="glyph"[\s\S]*?<\/g>/)?.[0];
if (!sourceAccent || !sourceGlyph) {
  throw new Error(`Could not find the tile and glyph in ${sourcePath}`);
}

/** The full mark, edge to edge, with the tile in `accent`. */
const fullMark = (accent) => source.replaceAll(sourceAccent, accent);

/**
 * The full mark inside the margin macOS expects of an app icon (the tile is
 * 824 of 1024, as in Apple's icon grid).
 */
const macMark = (accent) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">` +
  `<g transform="translate(100 100) scale(${824 / 48})">` +
  `<rect width="48" height="48" rx="13" fill="${accent}"/>${sourceGlyph}</g></svg>`;

const rect = ([x, y, w, h, opacity = 1], rx = 0) =>
  `<rect x="${x}" y="${y}" width="${w}" height="${h}"${rx ? ` rx="${rx}"` : ""}${
    opacity === 1 ? "" : ` opacity="${opacity}"`
  }/>`;

const svg = (grid, body) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${grid} ${grid}" width="${grid * 16}" height="${grid * 16}">${body}</svg>`;

/** A rounded square as a path, for cutting shapes out of it (even-odd). */
const tilePath = (size, r) =>
  `M${r} 0H${size - r}A${r} ${r} 0 0 1 ${size} ${r}V${size - r}A${r} ${r} 0 0 1 ${size - r} ${size}H${r}A${r} ${r} 0 0 1 0 ${size - r}V${r}A${r} ${r} 0 0 1 ${r} 0Z`;
const rectPath = ([x, y, w, h]) => `M${x} ${y}h${w}v${h}h${-w}Z`;

// Hand-tuned small marks. Every edge sits on a pixel of the named grid; the
// level bars are a little stronger than in the full mark so they survive.
// Each entry is [x, y, width, height, opacity]. Shapes must not overlap: the
// cut-out version below relies on it.
const SMALL_16 = {
  grid: 16,
  radius: 4,
  bars: [
    [3, 6, 1, 4, 0.7],
    [5, 4, 1, 8, 0.7],
    [7, 5, 1, 6, 0.7],
  ],
  // "Speech has become text": the bars settle into a dotted line.
  dots: [
    [3, 7, 1, 2, 0.7],
    [5, 7, 1, 2, 0.7],
    [7, 7, 1, 2, 0.7],
  ],
  caret: [
    [11, 4, 1, 8],
    [10, 3, 3, 1],
    [10, 12, 3, 1],
  ],
};
const SMALL_24 = {
  grid: 24,
  radius: 6,
  bars: [
    [4, 9, 2, 6, 0.65],
    [8, 6, 2, 12, 0.65],
    [12, 8, 2, 8, 0.65],
  ],
  caret: [
    [17, 6, 2, 12],
    [15, 4, 6, 2],
    [15, 18, 6, 2],
  ],
};

/** A small mark: tile in `accent`, white glyph. */
const smallMark = (shape, accent, left = shape.bars) =>
  svg(
    shape.grid,
    `<rect width="${shape.grid}" height="${shape.grid}" rx="${shape.radius}" fill="${accent}"/>` +
      `<g fill="#fff">${[...left, ...shape.caret].map((r) => rect(r)).join("")}</g>`,
  );

/**
 * A small mark with the glyph cut out of the tile rather than painted on it.
 * macOS shows tray icons as templates (alpha only), where a painted glyph
 * would vanish into a solid square.
 */
const cutOutMark = (shape, colour) =>
  svg(
    shape.grid,
    `<path fill="${colour}" fill-rule="evenodd" d="${tilePath(shape.grid, shape.radius)}${[
      ...shape.bars,
      ...shape.caret,
    ]
      .map(rectPath)
      .join("")}"/>`,
  );

// The tray glyph has no tile, so it can use the whole 16 px square.
const TRAY_CARET = [
  [12, 1, 2, 14],
  [10, 1, 6, 2],
  [10, 13, 6, 2],
];
const TRAY_BARS = [
  [0, 5, 2, 6, 0.6],
  [3, 2, 2, 12, 0.6],
  [6, 4, 2, 8, 0.6],
];
const TRAY_DOTS = [
  [0, 7, 2, 2],
  [3, 7, 2, 2],
  [6, 7, 2, 2],
];
const trayGlyph = (left, colour) =>
  svg(
    16,
    `<g fill="${colour}">${left.map((r) => rect(r, 0.5)).join("")}${TRAY_CARET.map((r) => rect(r, 0.5)).join("")}</g>`,
  );

// ---------------------------------------------------------------------------
// Rasterising and containers
// ---------------------------------------------------------------------------

const work = mkdtempSync(join(tmpdir(), "typist-icons-"));
let renderCount = 0;

const tauriBin = join(
  root,
  "node_modules",
  ".bin",
  process.platform === "win32" ? "tauri.exe" : "tauri",
);

const tauriIcon = (args) => {
  const result = spawnSync(tauriBin, ["icon", ...args], {
    cwd: root,
    encoding: "utf8",
  });
  if (result.status !== 0) {
    throw new Error(`tauri icon failed:\n${result.stderr || result.stdout}`);
  }
};

/** Render an SVG string at each size; returns size -> PNG bytes. */
const render = (markup, sizes) => {
  const dir = join(work, `render-${renderCount++}`);
  mkdirSync(dir);
  const file = join(dir, "in.svg");
  writeFileSync(file, markup);
  tauriIcon([file, "--output", dir, "--png", sizes.join(",")]);
  return Object.fromEntries(
    sizes.map((size) => [size, readFileSync(join(dir, `${size}x${size}.png`))]),
  );
};

/** A Windows .ico whose entries are PNGs (as `tauri icon` writes them). */
const ico = (pngs) => {
  const entries = Object.entries(pngs).map(([size, data]) => ({
    size: Number(size),
    data,
  }));
  const header = Buffer.alloc(6 + 16 * entries.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  let offset = header.length;
  entries.forEach(({ size, data }, i) => {
    const at = 6 + 16 * i;
    header[at] = size >= 256 ? 0 : size;
    header[at + 1] = size >= 256 ? 0 : size;
    header.writeUInt16LE(1, at + 4);
    header.writeUInt16LE(32, at + 6);
    header.writeUInt32LE(data.length, at + 8);
    header.writeUInt32LE(offset, at + 12);
    offset += data.length;
  });
  return Buffer.concat([header, ...entries.map((e) => e.data)]);
};

/** A macOS .icns with PNG entries, the layout `iconutil` produces. */
const icns = (entries) => {
  const chunks = entries.map(([type, data]) => {
    const head = Buffer.alloc(8);
    head.write(type, 0, "ascii");
    head.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([head, data]);
  });
  const body = Buffer.concat(chunks);
  const head = Buffer.alloc(8);
  head.write("icns", 0, "ascii");
  head.writeUInt32BE(body.length + 8, 4);
  return Buffer.concat([head, body]);
};

const written = [];
const write = (path, data) => {
  writeFileSync(path, data);
  written.push(relative(root, path));
};

const walk = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? walk(path) : [path];
  });

// ---------------------------------------------------------------------------
// App icon sets
// ---------------------------------------------------------------------------

const buildIco = (accent, large) =>
  ico({
    16: render(smallMark(SMALL_16, accent), [16])[16],
    24: render(smallMark(SMALL_24, accent), [24])[24],
    32: render(smallMark(SMALL_16, accent), [32])[32],
    48: large[48],
    64: large[64],
    256: large[256],
  });

const buildIcns = (accent) => {
  const small = render(smallMark(SMALL_16, accent), [16, 32]);
  const mac = render(macMark(accent), [64, 128, 256, 512, 1024]);
  return icns([
    ["icp4", small[16]],
    ["icp5", small[32]],
    ["ic11", small[32]],
    ["ic12", mac[64]],
    ["ic07", mac[128]],
    ["ic13", mac[256]],
    ["ic08", mac[256]],
    ["ic14", mac[512]],
    ["ic09", mac[512]],
    ["ic10", mac[1024]],
  ]);
};

try {
  // Default set: let `tauri icon` write everything it knows about, then keep
  // the files this repo ships and replace the ones that need the small mark.
  const fullDir = join(work, "full");
  mkdirSync(fullDir);
  const fullSvg = join(work, "full.svg");
  writeFileSync(fullSvg, fullMark(GARNET));
  tauriIcon([fullSvg, "--output", fullDir, "--ios-color", GARNET]);
  for (const file of walk(fullDir)) {
    const target = join(iconsDir, relative(fullDir, file));
    if (existsSync(target)) {
      copyFileSync(file, target);
      written.push(relative(root, target));
    }
  }

  const sets = [{ dir: "", accent: GARNET }, ...EDITIONS];
  for (const { dir, accent } of sets) {
    const out = join(iconsDir, dir);
    const large = render(fullMark(accent), [48, 64, 128, 256, 512]);
    const small32 = render(smallMark(SMALL_16, accent), [32])[32];
    write(join(out, "32x32.png"), small32);
    write(join(out, "128x128.png"), large[128]);
    write(join(out, "128x128@2x.png"), large[256]);
    write(join(out, "icon.ico"), buildIco(accent, large));
    write(join(out, "icon.icns"), buildIcns(accent));
    if (dir === "") {
      write(join(out, "logo.png"), large[512]);
      // The coloured tray icon (Linux) when idle is the app icon itself.
      write(join(resourcesDir, "typist.png"), large[256]);
    }
  }

  // Tray icons. See get_icon_path in src-tauri/src/tray.rs: the plain names
  // sit on a dark taskbar, the *_dark names on a light one, and the three
  // coloured ones are used on Linux.
  const tray = {
    "tray_idle.png": trayGlyph(TRAY_BARS, ON_DARK),
    "tray_idle_dark.png": trayGlyph(TRAY_BARS, ON_LIGHT),
    "tray_recording.png": cutOutMark(SMALL_16, RECORDING_ON_DARK),
    "tray_recording_dark.png": cutOutMark(SMALL_16, RECORDING_ON_LIGHT),
    "tray_transcribing.png": trayGlyph(TRAY_DOTS, ON_DARK),
    "tray_transcribing_dark.png": trayGlyph(TRAY_DOTS, ON_LIGHT),
    "recording.png": smallMark(SMALL_16, RECORDING_ON_LIGHT),
    "transcribing.png": smallMark(SMALL_16, GARNET, SMALL_16.dots),
  };
  for (const [name, markup] of Object.entries(tray)) {
    write(join(resourcesDir, name), render(markup, [64])[64]);
  }

  console.log(`Wrote ${written.length} files:`);
  for (const file of written.sort()) console.log(`  ${file}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
