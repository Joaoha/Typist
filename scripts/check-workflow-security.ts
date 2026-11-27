// Guards the CI trust boundary (see docs/security/ci.md):
// - no workflow uses `secrets: inherit`
// - every third-party action is pinned to a full commit SHA
// - only release.yml may request signed builds, and release.yml must refuse
//   to run from anything but main
// - build.yml keeps its "refuse to sign untrusted code" guard
// Run: bun scripts/check-workflow-security.ts
import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(__dirname, "..", ".github", "workflows");
const problems: string[] = [];

for (const name of fs.readdirSync(dir).filter((f) => f.endsWith(".yml"))) {
  const text = fs.readFileSync(path.join(dir, name), "utf8");
  const lines = text.split("\n");

  lines.forEach((line, i) => {
    const code = line.replace(/#.*$/, "");
    if (/secrets:\s*inherit/.test(code)) {
      problems.push(`${name}:${i + 1}: uses secrets: inherit`);
    }
    // Anchor on the YAML key so `statuses: read` is not mistaken for `uses:`.
    const uses = code.match(/^\s*(?:-\s+)?uses:\s*([^\s]+)/);
    if (uses && !uses[1].startsWith("./")) {
      if (!/@[0-9a-f]{40}$/.test(uses[1])) {
        problems.push(
          `${name}:${i + 1}: action not pinned to a SHA: ${uses[1]}`,
        );
      }
    }
    if (/sign-binaries:\s*true/.test(code) && name !== "release.yml") {
      problems.push(`${name}:${i + 1}: only release.yml may sign builds`);
    }
  });

  if (
    name === "release.yml" &&
    !text.includes("github.ref == 'refs/heads/main'")
  ) {
    problems.push("release.yml: must be restricted to refs/heads/main");
  }
  if (name === "build.yml" && !text.includes("Refuse to sign untrusted code")) {
    problems.push("build.yml: missing the signing guard step");
  }
  // Signed builds must never restore a cache an untrusted build could write.
  if (name === "build.yml") {
    if (/cache:\s*true|use-cache:\s*true/.test(text)) {
      problems.push("build.yml: caches must be disabled for signed builds");
    }
    const rustCache = text.indexOf("swatinem/rust-cache");
    const gate = text.lastIndexOf(
      "if: ${{ !inputs.sign-binaries }}",
      rustCache,
    );
    if (rustCache !== -1 && (gate === -1 || rustCache - gate > 200)) {
      problems.push("build.yml: rust-cache must be skipped for signed builds");
    }
    if (text.includes("trusted-signing-cli*")) {
      problems.push("build.yml: do not cache the signing tool");
    }
  }
}

if (problems.length > 0) {
  console.error("Workflow security check failed:\n  " + problems.join("\n  "));
  process.exit(1);
}
console.log("Workflow security check passed");
