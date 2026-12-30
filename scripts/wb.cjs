#!/usr/bin/env node
const { spawnSync } = require("node:child_process");
const { existsSync } = require("node:fs");
const { join } = require("node:path");

const root = join(__dirname, "..");
const target = join(root, "target");
const wb = join(target, "release", "wb");

function run(command, args, cwd) {
  const result = spawnSync(command, args, { cwd, stdio: "inherit" });
  if (result.error) {
    console.error(command === "cargo" && result.error.code === "ENOENT"
      ? "Install Rust 1.95 or newer to build Woodbin, or run brew install mattenarle10/tap/woodbin."
      : result.error.message);
    process.exit(1);
  }
  if (result.status !== 0) process.exit(result.status ?? 1);
}

if (!existsSync(wb)) {
  console.error("Building Woodbin for the first run…");
  run("cargo", ["build", "--locked", "--release", "--bin", "wb", "--target-dir", target], root);
}
run(wb, process.argv.slice(2), process.cwd());
