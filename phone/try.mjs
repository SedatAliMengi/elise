// The phone version on made-up data, for trying it on this PC:
//   node phone/try.mjs   ->  http://localhost:14780  (code 123456)
//   --port=14900 while the real Elise is running and has the usual one
// Builds the page, then runs the practice server from src-tauri/src/phone_tests.rs.
// The real calendar is never opened.
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const run = (cmd) => {
  const r = spawnSync(cmd, { cwd: root, stdio: "inherit", shell: true });
  if (r.status) process.exit(r.status);
};
if (!process.argv.includes("--no-build")) run("npm run build:phone");
const port = process.argv.find((a) => a.startsWith("--port="))?.slice(7) ?? "14780";
const server = spawn("cargo", ["test", "--lib", "phone_practice", "--", "--ignored", "--nocapture"], { cwd: `${root}/src-tauri`, stdio: "inherit", env: { ...process.env, ELISE_PRACTICE_PORT: port } });
server.on("exit", (code) => process.exit(code ?? 0));
for (const s of ["SIGINT", "SIGTERM"]) process.on(s, () => server.kill());
