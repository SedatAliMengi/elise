// Builds the Android app:  node phone/android/build.mjs   ->  installer/Elise-phone.apk
// Uses the Android SDK and Android Studio's Java directly; no Gradle, nothing downloaded.
//   --test   a build that can be inspected from the PC, into the build folder only
// laptop.txt (never in git) holds the laptop's address on the private link.
import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const root = join(here, "..", "..");
const out = join(here, "build");
const test = process.argv.includes("--test");
const sdk = process.env.ANDROID_HOME ?? join(process.env.LOCALAPPDATA, "Android", "Sdk");
const jdk = process.env.JAVA_HOME_ANDROID ?? "C:\\Program Files\\Android\\Android Studio\\jbr";
const tools = join(sdk, "build-tools", "36.0.0");
const platform = join(sdk, "platforms", "android-36", "android.jar");
const run = (cmd, args, cwd = here) => {
  const r = spawnSync(cmd, args, { cwd, stdio: ["ignore", "inherit", "inherit"], env: { ...process.env, JAVA_HOME: jdk } });
  if (r.error || r.status) {
    console.error(`failed: ${cmd}`, r.error ?? "");
    process.exit(1);
  }
};
const java = (jar, main, args) => run(join(jdk, "bin", "java.exe"), ["-cp", join(tools, "lib", jar), main, ...args]);

const page = join(root, "dist", "phone");
if (!existsSync(join(page, "index.html"))) {
  console.error("Build the page first: npm run build:phone");
  process.exit(1);
}
const file = join(here, "laptop.txt");
const laptop = existsSync(file) ? readFileSync(file, "utf8").trim() : "";
if (laptop && !/^100\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(laptop)) {
  console.error("laptop.txt must be a private-link address like 100.x.y.z");
  process.exit(1);
}

rmSync(out, { recursive: true, force: true });
for (const d of ["classes", "dex", "assets/page", "gen"]) mkdirSync(join(out, d), { recursive: true });
cpSync(page, join(out, "assets", "page"), { recursive: true });
cpSync(join(here, "res"), join(out, "res"), { recursive: true });
mkdirSync(join(out, "res", "mipmap-xxxhdpi"), { recursive: true });
copyFileSync(join(here, "..", "public", "icon-512.png"), join(out, "res", "mipmap-xxxhdpi", "icon_art.png"));
writeFileSync(join(out, "res", "values", "laptop.xml"), `<resources><string name="laptop" translatable="false">${laptop}</string></resources>`);

// A newer build must have a higher number than the installed one: minutes since 2026.
const code = Math.floor((Date.now() - Date.UTC(2026, 0, 1)) / 60000);
const aapt = join(tools, "aapt2.exe");
run(aapt, ["compile", "--dir", join(out, "res"), "-o", join(out, "res.zip")]);
run(aapt, ["link", "-I", platform, "--manifest", "AndroidManifest.xml", "--java", join(out, "gen"), "--custom-package", "com.enigma.elise",
  "--min-sdk-version", "29", "--target-sdk-version", "35", "--version-code", String(code), "--version-name", "0.1.0", ...(test ? ["--debug-mode"] : []),
  "-o", join(out, "bare.apk"), join(out, "res.zip")]);
const src = (d) => readdirSync(d, { recursive: true }).filter((f) => f.endsWith(".java")).map((f) => join(d, f));
run(join(jdk, "bin", "javac.exe"), ["-Xlint:all,-options,-serial", "-source", "17", "-target", "17", "-classpath", platform, "-d", join(out, "classes"), ...src(join(here, "src")), ...src(join(out, "gen"))]);
const classes = readdirSync(join(out, "classes"), { recursive: true }).filter((f) => f.endsWith(".class")).map((f) => join(out, "classes", f));
java("d8.jar", "com.android.tools.r8.D8", ["--release", "--min-api", "29", "--lib", platform, "--output", join(out, "dex"), ...classes]);
// jar, not aapt2 -A: on Windows that one writes backslashes, and the app finds none of its files.
run(join(jdk, "bin", "jar.exe"), ["uf", join(out, "bare.apk"), "-C", join(out, "dex"), "classes.dex", "-C", out, "assets"]);
run(join(tools, "zipalign.exe"), ["-f", "-p", "4", join(out, "bare.apk"), join(out, "Elise-phone.apk")]);
// This PC's own Android test key: updates install over each other as long as it stays the same.
java("apksigner.jar", "com.android.apksigner.ApkSignerTool", ["sign", "--ks", join(homedir(), ".android", "debug.keystore"), "--ks-pass", "pass:android", "--ks-key-alias", "androiddebugkey", join(out, "Elise-phone.apk")]);
if (test) console.log(`TEST BUILD ${join(out, "Elise-phone.apk")}`);
else {
  copyFileSync(join(out, "Elise-phone.apk"), join(root, "installer", "Elise-phone.apk"));
  console.log("DONE installer/Elise-phone.apk", laptop ? "(private link + cable)" : "(cable only: no laptop.txt)");
}
