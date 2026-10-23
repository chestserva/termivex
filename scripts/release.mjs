#!/usr/bin/env node
// Terminux release: bump version -> signed NSIS build -> upload to Cloudflare R2 -> commit, tag, push.
//
//   npm run release                    # patch: 0.1.0 -> 0.1.1
//   npm run release -- minor           # 0.1.0 -> 0.2.0
//   npm run release -- 1.0.0 --notes "First stable release"
//
// Needs .env.release (gitignored): R2_ACCOUNT_ID, R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY,
// R2_PUBLIC_URL, TAURI_SIGNING_PRIVATE_KEY_PATH, TAURI_SIGNING_PRIVATE_KEY_PASSWORD
// (optional R2_BUCKET, default "terminux-releases"). Uploads use rclone.
//
// Every step must succeed before the next runs. Until the git commit, a failure restores
// the version files, so a retry produces the same version. latest.json is uploaded last,
// so installed apps never see a version whose installer isn't there yet.

import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";

const root = path.resolve(import.meta.dirname, "..");
const rel = (p) => path.join(root, p);

const VERSION_FILES = [
  "package.json",
  "package-lock.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
  "src-tauri/tauri.conf.json",
];

function fail(msg) {
  console.error(`\n✗ ${msg}`);
  process.exit(1);
}

function step(msg) {
  console.log(`\n▸ ${msg}`);
}

function run(cmd, args, opts = {}) {
  // Only npm needs a shell on Windows (npm.cmd). A shell joins args unquoted, which
  // would split `git commit -m "Release vX"` into pathspecs — so never use it for others.
  const shell = process.platform === "win32" && cmd === "npm";
  const res = spawnSync(cmd, args, { cwd: root, stdio: "inherit", shell, ...opts });
  return res.status === 0;
}

function capture(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { cwd: root, encoding: "utf8", ...opts });
  return { ok: res.status === 0, out: (res.stdout ?? "").trim(), err: (res.stderr ?? "").trim() };
}

function loadEnvFile(file) {
  if (!fs.existsSync(file)) fail(`${path.basename(file)} not found in project root.`);
  const env = {};
  for (const raw of fs.readFileSync(file, "utf8").split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith("#") || !line.includes("=")) continue;
    const i = line.indexOf("=");
    env[line.slice(0, i).trim()] = line.slice(i + 1).trim();
  }
  return env;
}

function bumpVersion(current, bump) {
  if (/^\d+\.\d+\.\d+$/.test(bump)) return bump;
  const [major, minor, patch] = current.split(".").map(Number);
  if (bump === "major") return `${major + 1}.0.0`;
  if (bump === "minor") return `${major}.${minor + 1}.0`;
  if (bump === "patch") return `${major}.${minor}.${patch + 1}`;
  fail(`Unknown version bump "${bump}". Use patch, minor, major, or X.Y.Z.`);
}

function writeJson(file, mutate) {
  const data = JSON.parse(fs.readFileSync(rel(file), "utf8"));
  mutate(data);
  fs.writeFileSync(rel(file), JSON.stringify(data, null, 2) + "\n");
}

function setVersions(version) {
  writeJson("package.json", (d) => (d.version = version));
  writeJson("package-lock.json", (d) => {
    d.version = version;
    if (d.packages?.[""]) d.packages[""].version = version;
  });
  writeJson("src-tauri/tauri.conf.json", (d) => (d.version = version));
  const cargoPath = rel("src-tauri/Cargo.toml");
  const cargo = fs.readFileSync(cargoPath, "utf8");
  // Only the [package] version (first `version = ` line), not dependency versions
  const updated = cargo.replace(/^version = "[^"]+"/m, `version = "${version}"`);
  if (updated === cargo) fail("Could not find [package] version in Cargo.toml");
  fs.writeFileSync(cargoPath, updated);
}

function restoreVersionFiles() {
  capture("git", ["checkout", "--", ...VERSION_FILES]);
  console.error("  (version files restored)");
}

// --- args -------------------------------------------------------------------
const args = process.argv.slice(2);
const notesIdx = args.indexOf("--notes");
const notesArg = notesIdx >= 0 ? args[notesIdx + 1] : undefined;
const bump = args.find((a, i) => !a.startsWith("--") && i !== notesIdx + 1) ?? "patch";

// --- preflight --------------------------------------------------------------
step("Preflight checks");
const env = loadEnvFile(rel(".env.release"));
for (const key of [
  "R2_ACCOUNT_ID",
  "R2_ACCESS_KEY_ID",
  "R2_SECRET_ACCESS_KEY",
  "R2_PUBLIC_URL",
  "TAURI_SIGNING_PRIVATE_KEY_PATH",
  "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
]) {
  if (!env[key]) fail(`${key} is missing in .env.release`);
}
const bucket = env.R2_BUCKET || "terminux-releases";
const publicUrl = env.R2_PUBLIC_URL.replace(/\/+$/, "");
if (!fs.existsSync(env.TAURI_SIGNING_PRIVATE_KEY_PATH)) {
  fail(`Signing key not found: ${env.TAURI_SIGNING_PRIVATE_KEY_PATH}`);
}
if (!capture("rclone", ["version"]).ok) fail("rclone is not installed or not on PATH.");

const status = capture("git", ["status", "--porcelain"]);
if (status.out) fail("Working tree has uncommitted changes. Commit or stash them first.");
const branch = capture("git", ["rev-parse", "--abbrev-ref", "HEAD"]).out;
if (branch !== "main") fail(`Releases are cut from main (current branch: ${branch}).`);

const current = JSON.parse(fs.readFileSync(rel("src-tauri/tauri.conf.json"), "utf8")).version;
const version = bumpVersion(current, bump);
const tag = `v${version}`;
if (capture("git", ["rev-parse", "-q", "--verify", `refs/tags/${tag}`]).ok) fail(`Tag ${tag} already exists.`);
const notes = notesArg ?? `Terminux ${tag}`;
console.log(`  ${current} -> ${version}  (bucket: ${bucket}, feed: ${publicUrl}/latest.json)`);

// --- bump + build -----------------------------------------------------------
step(`Setting version ${version}`);
setVersions(version);

step("Building signed NSIS installer");
const buildEnv = {
  ...process.env,
  TAURI_SIGNING_PRIVATE_KEY: fs.readFileSync(env.TAURI_SIGNING_PRIVATE_KEY_PATH, "utf8").trim(),
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD: env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD,
};
if (!run("npm", ["run", "tauri", "build", "--", "--bundles", "nsis"], { env: buildEnv })) {
  restoreVersionFiles();
  fail("Build failed.");
}

const bundleDir = rel("src-tauri/target/release/bundle/nsis");
const installerName = `Terminux_${version}_x64-setup.exe`;
const installerPath = path.join(bundleDir, installerName);
const sigPath = `${installerPath}.sig`;
if (!fs.existsSync(installerPath) || !fs.existsSync(sigPath)) {
  restoreVersionFiles();
  fail(`Expected ${installerName} and its .sig in ${bundleDir}`);
}

const installerUrl = `${publicUrl}/${tag}/${installerName}`;
const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature: fs.readFileSync(sigPath, "utf8").trim(),
      url: installerUrl,
    },
  },
};
const latestPath = path.join(bundleDir, "latest.json");
fs.writeFileSync(latestPath, JSON.stringify(latest, null, 2) + "\n");

// --- upload -----------------------------------------------------------------
const rcloneEnv = {
  ...process.env,
  RCLONE_CONFIG_R2_TYPE: "s3",
  RCLONE_CONFIG_R2_PROVIDER: "Cloudflare",
  RCLONE_CONFIG_R2_ACCESS_KEY_ID: env.R2_ACCESS_KEY_ID,
  RCLONE_CONFIG_R2_SECRET_ACCESS_KEY: env.R2_SECRET_ACCESS_KEY,
  RCLONE_CONFIG_R2_ENDPOINT: `https://${env.R2_ACCOUNT_ID}.r2.cloudflarestorage.com`,
  RCLONE_CONFIG_R2_NO_CHECK_BUCKET: "true",
};
const upload = (src, dest, extra = []) =>
  run("rclone", ["copyto", src, `r2:${bucket}/${dest}`, ...extra], { env: rcloneEnv });

step(`Uploading ${tag} to R2`);
if (!upload(installerPath, `${tag}/${installerName}`) || !upload(sigPath, `${tag}/${installerName}.sig`)) {
  restoreVersionFiles();
  fail("Uploading the installer failed. Nothing was published (latest.json unchanged).");
}
if (
  !upload(latestPath, "latest.json", [
    "--header-upload",
    "Cache-Control: no-cache, max-age=0",
    "--header-upload",
    "Content-Type: application/json",
  ])
) {
  restoreVersionFiles();
  fail("Uploading latest.json failed. Installed apps still see the previous version.");
}

step("Verifying the public update feed");
const feed = await fetch(`${publicUrl}/latest.json?t=${Date.now()}`, { cache: "no-store" });
const feedJson = feed.ok ? await feed.json().catch(() => null) : null;
const installerHead = await fetch(installerUrl, { method: "HEAD" });
if (feedJson?.version !== version || !installerHead.ok) {
  console.error(`  latest.json: HTTP ${feed.status}, version ${feedJson?.version ?? "?"}; installer: HTTP ${installerHead.status}`);
  fail("Public feed check failed after upload. Version files were left bumped; investigate before re-running.");
}
console.log(`  ${publicUrl}/latest.json -> ${feedJson.version}  ✓`);

// --- git ---------------------------------------------------------------------
step(`Committing and tagging ${tag}`);
if (!run("git", ["add", ...VERSION_FILES]) || !run("git", ["commit", "-m", `Release ${tag}`]) || !run("git", ["tag", "-a", tag, "-m", notes])) {
  fail(`Release is LIVE on R2, but the git commit/tag failed. Commit the version files and tag ${tag} manually.`);
}
if (!run("git", ["push", "origin", "main"]) || !run("git", ["push", "origin", tag])) {
  fail(`Release is LIVE on R2 and committed locally, but the push failed. Run: git push origin main && git push origin ${tag}`);
}

console.log(`\n✓ Released ${tag}`);
console.log(`  Installer: ${installerUrl}`);
console.log(`  Local:     ${installerPath}`);
