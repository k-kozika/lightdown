import { execFileSync } from "node:child_process";
import { join } from "node:path";

const release = process.argv.includes("--release");
const target = "wasm32-unknown-unknown";
const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"], {
    encoding: "utf8",
  }),
);
const binary = join(
  metadata.target_directory,
  target,
  release ? "release" : "debug",
  "lightdown_web.wasm",
);
execFileSync(
  "cargo",
  [
    "build",
    "--locked",
    "-p",
    "lightdown-web",
    "--target",
    target,
    ...(release ? ["--release"] : []),
  ],
  { stdio: "inherit" },
);
execFileSync("wasm-bindgen", ["--target", "web", "--out-dir", "wasm/pkg", binary], {
  stdio: "inherit",
});
