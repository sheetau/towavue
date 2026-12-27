import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { basePath } from "../src/site/config.mjs";

const cli = fileURLToPath(import.meta.resolve("next/dist/bin/next"));
const dev = spawn(process.execPath, [cli, "dev", ...process.argv.slice(2)], {
  stdio: ["inherit", "pipe", "inherit"],
});

// Keep the host, protocol and actual port selected by Next, including port retries.
const lines = createInterface({ input: dev.stdout, crlfDelay: Infinity });
lines.on("line", line => {
  console.log(line.replace(/^(\s*- (?:Local|Network):\s+https?:\/\/[^/\s]+:\d+)$/, (_, url) => url + basePath + "/"));
});

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => dev.kill(signal));
}
dev.on("close", code => { process.exitCode = code ?? 1; });
