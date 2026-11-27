// scripts/tauri-brand.ts — Run a Tauri command for one Typist brand.
//
// Usage: bun scripts/tauri-brand.ts <agent-purple|agentx> [tauri args...]
//   e.g. bun scripts/tauri-brand.ts agentx build
//
// The brand selects two things:
//   1. A Tauri config overlay (src-tauri/tauri.<brand>.conf.json) merged over
//      tauri.conf.json: product name, bundle identifier and icons.
//   2. TYPIST_BRAND, read by the Rust backend at compile time (option_env!)
//      for the default Agent System server and its display name. Set
//      TYPIST_API_BASE as well to point a build at another deployment.
//
// Extra `--config` arguments (signing, versioning) can follow and are merged
// after the brand overlay.

import { spawnSync } from "child_process";
import { existsSync } from "fs";
import { join, resolve } from "path";

const BRANDS = ["agent-purple", "agentx"] as const;
type Brand = (typeof BRANDS)[number];

const root = resolve(import.meta.dirname, "..");
const [brandArg, ...tauriArgs] = process.argv.slice(2);

if (!BRANDS.includes(brandArg as Brand)) {
  console.error(
    `Usage: bun scripts/tauri-brand.ts <${BRANDS.join("|")}> [tauri args...]`,
  );
  process.exit(2);
}
const brand = brandArg as Brand;

const overlay = join("src-tauri", `tauri.${brand}.conf.json`);
if (!existsSync(join(root, overlay))) {
  console.error(`Missing brand config overlay: ${overlay}`);
  process.exit(2);
}

const args = tauriArgs.length > 0 ? tauriArgs : ["build"];
const result = spawnSync(
  "bun",
  ["run", "tauri", args[0], "--config", overlay, ...args.slice(1)],
  {
    cwd: root,
    stdio: "inherit",
    shell: process.platform === "win32",
    env: { ...process.env, TYPIST_BRAND: brand },
  },
);
process.exit(result.status ?? 1);
