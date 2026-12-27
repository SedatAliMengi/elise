// The app's side of the Wi-Fi conversation (Sealed.java) against the laptop's (phone_lan.rs):
//   node phone/test/sealed.mjs
// Made-up data, on this PC only.
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const jdk = process.env.JAVA_HOME_ANDROID ?? "C:\\Program Files\\Android\\Android Studio\\jbr";
const out = `${root}/phone/android/build-talk`;
mkdirSync(out, { recursive: true });
const c = spawnSync(`${jdk}\\bin\\javac.exe`, ["-d", out, `${root}/phone/android/src/com/enigma/elise/Sealed.java`, `${root}/phone/test/Talk.java`], { stdio: "inherit" });
if (c.status) process.exit(1);

const PORT = 14894;
const server = spawn("cargo", ["test", "--offline", "--lib", "phone_practice", "--", "--ignored", "--nocapture"], { cwd: `${root}/src-tauri`, env: { ...process.env, ELISE_PRACTICE_PORT: String(PORT) } });
process.on("exit", () => {
  server.kill();
  rmSync(out, { recursive: true, force: true });
});
await new Promise((ok) => server.stdout.on("data", (d) => String(d).includes("READY") && ok()));
const r = await fetch(`http://localhost:${PORT}/api/pair`, { method: "POST", body: JSON.stringify({ code: "123456" }) });
const key = (await r.json()).result;
// A long note with every kind of letter, there and back.
const text = `Şeker, çay 📞 ${"ğ".repeat(280)}`;
const ops = [{ op: crypto.randomUUID(), at: 5, name: "task_add", args: { id: crypto.randomUUID(), projectId: "normal", text } }];
const t = spawnSync(`${jdk}\\bin\\java.exe`, ["-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-cp", out, "com.enigma.elise.Talk", String(PORT + 1), key, JSON.stringify({ rev: null, ops }).replace(/[\u0080-\uffff]/g, (ch) => `\\u${ch.charCodeAt(0).toString(16).padStart(4, "0")}`)], { encoding: "utf8" });
const [mine, stranger] = t.stdout.trim().split(/\r?\n/);
const ok = mine?.startsWith("found {") && mine.includes(text) && JSON.parse(mine.slice(6)).ok && stranger === "silent refused";
console.log(ok ? "OK the phone's app and the laptop understand each other; a stranger gets nothing" : `FAILED\n${mine?.slice(0, 300)}\n${stranger}\n${t.stderr.slice(0, 800)}`);
process.exit(ok ? 0 : 1);
