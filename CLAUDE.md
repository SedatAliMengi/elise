# Elise — personal calendar assistant (Windows)

Spec: `docs/PRD.md` (source of truth; milestones M0–M9 + status table at the end).
Tauri 2 (Rust) + React/TS/Vite. Single user ("Enigma"), local only.

## Layout
- `src-tauri/src/`
  - `model.rs` Event/Reminder/Recurrence. **Times are local naive** (`YYYY-MM-DDTHH:MM:SS`, no zone).
  - `recur.rs` recurrence expansion + reminder fire times (unit-tested).
  - `db.rs` SQLite (`%APPDATA%\com.enigma.elise\elise.db`); upsert returns a `Change` (before/after) for undo.
  - `events.rs` create/edit/remove with scope (this / following / all) for repeating events.
  - `scheduler.rs` reminder thread: sleeps until next due (≤60 s), woken by `notify_changed`.
  - `llm.rs` command engine: Claude Messages API via raw reqwest, model `claude-haiku-4-5`, client tools
    (create/update/delete/find_events, get_briefing, find_free_time, get_projects, get_products, ask_clarification).
    `get_projects` / `get_products` are read only: commands never change the owner's task lists or products. Summary lines are built from real changes;
    for a briefing they are the agenda from `briefing.rs` (events, clashes, free time, computed locally).
  - `overlay.rs` overlay window modes Hidden / Compact (hover eye) / Expanded; geometry in physical px.
  - `projects.rs` Projects view rules (project cards + task lists, Elise's own list = list id `elise`, the Normal Checklist above her = list id `normal`, tags `for_now` / `done`; groups + four columns saved at once by `projects_arrange`, ungrouping keeps the projects); UI in `src/projects/` (`arrange.ts` = where everything stands and what a drop does, pure logic; `ProductShelf` = products: tag `not_ready` / `live` + a free note, readable (never changeable) by the connector and Elise's commands, each through a tool of its own; `GroupFrame`, `ProjectsView`, `TaskList`, `Starfield`: canvas stars, no blur)
  - Performance without the GPU: never animate inside a large filtered SVG; split moving parts into their own
    layers and animate only transform/opacity on the layer (see `SummonCircle.tsx`, and `Eye.tsx`: base / iris
    layers clipped by the eyelid via `clip-path: url(#…)` / top). Measure with a trace.
  - `connector.rs` the Claude connector's door: a hand-written HTTP server on 127.0.0.1 (random port + key in
    `%USERPROFILE%\.elise\connector.json`), `call()` runs the tools; the MCP program is `connector/elise-mcp.mjs` (Node, no
    packages; tests `node connector/test-mcp.mjs`). **Rules: task lists and products are read only through it; no file, settings or
    API-key access; every input that feeds date maths is range-checked (`llm::sane_input`) because release builds abort on panic.**
  - `phone.rs` pairing and the cable door (127.0.0.1:14780, `pair` + `sync`, also serves the page from `dist/phone` for a browser);
    `phone_lan.rs` the Wi-Fi door (0.0.0.0:14781 TCP + UDP, sealed with the pairing key, which is never sent; anything else gets silence);
    `phone_sync.rs` one exchange: applies the phone's changes in order, once each (`phone_ops`), **the newer change wins** (`touched`, filled by
    SQLite triggers), product notes keep both texts, and returns the whole state. Off by default, one phone, switch in Settings → Phone.
    **Separate from the connector:** the owner is tapping, so task lists and products can be changed; removing projects/products, files,
    settings, the API key and **typed/spoken commands** stay on the laptop (owner's choice, 2026-12-25). Every event from the phone goes through `sane_event`.
    Tests bind to 127.0.0.1 only (0.0.0.0 makes Windows ask about the firewall).
  - `storage.rs` File sizes (Settings → Custom functions): read-only scan of the drives, games found via launchers.
    **Owner's rule (2026-11-26): Elise must never delete, move or uninstall anything.** Only "Show in folder".
  - `ics.rs` calendar file import/export (Settings, folded at the bottom on purpose; one-time copy, not a sync).
  - **Nihil mode** (typing "nihil" to Elise): `lib/mode.ts` + `styles/nihil.css`. Colours are converted automatically from the existing CSS at the first switch;
    colours set in code must go through `tint()` / `isNihil()`; the eye uses the `HOLLOW` palette in `eyeArt.ts`. Setting: `nihil` in `settings.json`.
  - `checklist.rs` yearly checklist rules (this year: add/remove/tick; past: tick only; future: locked → `overlay::show_oracle`)
    and the year-end prompt (Dec 31 from the default reminder time, once per year via `meta` table; missed → first week of Jan).
  - `tray.rs`, `settings.rs` (JSON settings + API key in Windows Credential Manager via `keyring`).
  - `lib.rs` AppState, Tauri commands, setup.
- `phone/` — the phone version (README there): its own page, reusing the eye, `EventEditor` and colours from `src/`. Changing those changes the phone too.
  Try it with `npm run phone` (made-up data, code 123456; `node phone/try.mjs --port=14900` while the real Elise runs) or `preview_start` name `elise-phone`.
  **The phone has a full copy and works alone** (`store.ts` = copy + changes that wait, `model.ts` = what each change does, `recur.ts` = repeats and
  reminder times). **`recur.rs`/`events.rs` and `recur.ts`/`model.ts` are the same rules twice: after changing either, run `node phone/test/same.mjs`**
  (random changes on both sides, compared); `node phone/test/sealed.mjs` checks the Wi-Fi conversation.
  **`phone/android/` = the Android app** (`com.enigma.elise.phone`), built without Gradle: `npm run build:phone`, then `node phone/android/build.mjs` →
  `installer/Elise-phone.apk`; install with `adb install -r`. `Store` keeps the files, `Sync` + `Laptop` + `Sealed` exchange (cable first, then Wi-Fi),
  `SyncJob` does it with the app closed (~15 min, Wi-Fi only), `Reminders` = ordinary notifications, no voice. A page change needs a new app too.
  **No Tailscale** (owner, 2026-12-25), **no Google Drive, ever** (2026-12-27), no other account or extra app.
- `src/` — `main.tsx` routes `?window=overlay` to `overlay/OverlayApp`, else `calendar/CalendarApp`.
  - `components/Eye.tsx` the eye (SVG + motion); states appearing/idle/listening/thinking/speaking/error/vanishing/closed.
    The design itself (the "model") lives in `components/eyeArt.ts`: outlines traced from the owner's art, the detailed surfaces
    (steel lashes, fibres, tick ring, cut-metal star, pupil socket) and the real eyelid (`upperLidPath(k)`). The icon generator draws
    the same model (`npm run icons`). Rules: purple only in the iris, red only in the pupil, no reflection dot. **No new blur filters**,
    and the always-running eye animations step on one 12-per-second clock (see `Eye.css`): without the GPU any change repaints the whole eye.
  - `components/CommandPanel.tsx` bubble + input, used by both the overlay and the calendar title bar.
  - `lib/speech.ts` the only place that speaks (`speak()`), so voice output can be removed cleanly.

## Rules
- Hover position is owned by Rust (`on_moved`); `set_settings` ignores incoming `hoverPos`. Use `reset_hover_pos`.
- Don't put side effects inside React state updaters (no StrictMode on purpose: it double-speaks).
- Every mutation must go through `notify_changed` (refreshes windows + wakes scheduler).
- Never log or persist the API key anywhere except the keyring.
- Autostart only registers in release builds (`cfg!(debug_assertions)` guard).

## Verify
- Rust: `cd src-tauri && cargo test` (recurrence, reminders, undo, scoped edits, scheduler)
- TS: `npx tsc --noEmit` · phone page: `npm run build:phone`
- Run: `npm run tauri dev` (quit the installed Elise first: single instance) · Build installer: `npm run tauri build`
  then copy `src-tauri/target/release/bundle/nsis/*.exe` to `installer/` and delete `src-tauri/target` (user wants the folder lean).
- **Never run the installer (or the installed app) from Claude.** Claude Desktop is an MSIX app: anything it
  launches writes AppData/HKCU into `%LOCALAPPDATA%\Packages\Claude_*\LocalCache` (invisible to the user's
  real Windows: broken shortcut icon, no real Start menu/autostart). Build the installer, copy it to
  `installer/`, and ask the user to double-click `install-elise.bat` (installs + restarts Elise).
- Installed copy (real): `%LOCALAPPDATA%\Elise\elise.exe`; data in `%APPDATA%\com.enigma.elise`.
- Icons: `node scripts/make-icons.mjs` (renders the eye → `tauri icon`)
- Dev gotcha: after a Rust hot-rebuild the window can stay black (WebView2 didn't start). Kill `elise.exe`
  and rerun `npm run tauri dev`.
- WebView2 never reports hidden windows via `document.hidden`; the backend emits `main-visible` and
  suspends the hidden calendar (`webview.rs`). Don't rely on the Page Visibility API.

## Project notes (Obsidian vault)
Elise's vault is `C:\Users\Sedat\Desktop\Files\Obsidian Vaults\Elise` (Changelog, Bug Log, Open Issues,
Troubleshooting, Voice Engine, ...). **At the end of every session that changes something, update
`Current Situation.md` there** (keep its headings; plain `- ` bullets with indented details; never delete
anything in **Planned**; set `updated:` to today), and add new bugs to `Bug Log.md` / entries to `Changelog.md`.
**Owner's rule (2026-11-16, repeated 2026-11-26):** after every change, update or fix, update the vault and these
notes without being asked, and add what went wrong or almost went wrong to the vault's `Lessons.md` (read it
before starting work); **ask before every GitHub push** (never push on your own).

**Projects feature rule (owner, 2026-11-15):** Elise (the app) only READS each project vault's
`Current Situation.md` (ViEn's is `ViEn/For Elise.md`) and nothing else: no writing to any vault, no
other notes. The task list inside Elise is the owner's to design and edit; don't build it his way for him.
