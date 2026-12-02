// Builds gatehouse-mcp and copies it to where Tauri's `externalBin` expects
// it: src-tauri/binaries/gatehouse-mcp-<target-triple>.
// Usage: node scripts/build-sidecar.mjs [--release] [--target <triple>]
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, chmodSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const release = args.includes("--release");
const ti = args.indexOf("--target");
const hostTriple = /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))[1];
const triple = ti >= 0 ? args[ti + 1] : process.env.TAURI_ENV_TARGET_TRIPLE || hostTriple;

const cargoArgs = ["build", "-p", "gatehouse-mcp", "--target", triple];
if (release) cargoArgs.push("--release");
execFileSync("cargo", cargoArgs, { cwd: root, stdio: "inherit" });

const ext = triple.includes("windows") ? ".exe" : "";
const from = join(root, "target", triple, release ? "release" : "debug", `gatehouse-mcp${ext}`);
const toDir = join(root, "src-tauri", "binaries");
mkdirSync(toDir, { recursive: true });
const to = join(toDir, `gatehouse-mcp-${triple}${ext}`);
copyFileSync(from, to);
chmodSync(to, 0o755);
console.log(`sidecar: ${to}`);
