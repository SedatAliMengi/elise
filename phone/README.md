# Elise on the phone

Elise's own screens for a phone. The phone has a full copy of the calendar, checklists, projects and
products, works on that copy with or without internet, and reminds with ordinary notifications. When
phone and laptop are on the same Wi-Fi (or joined by the cable) they update each other by themselves:
within seconds with the app open, about every 15 minutes with it closed. No account, no cloud.

If both sides changed the same thing while apart, the newer change wins; of a product note both texts stay.

Everything for the phone is in this folder, except the part that has to live inside Elise:
`src-tauri/src/phone.rs` (pairing and the cable), `phone_lan.rs` (Wi-Fi), `phone_sync.rs` (what an exchange does),
their tests, and the switch in `src/calendar/PhoneSettings.tsx`. The eye, the event editor and the colours are the laptop's own
(imported from `src/`), so a change there shows up here too.

## Try it on this PC

    npm run phone

Then open http://localhost:14780 and type the practice code `123456`. It runs on made-up data in
memory; the real calendar is never opened.

## The Android app

    npm run build:phone
    node phone/android/build.mjs

makes `installer/Elise-phone.apk`: this page inside a small app (needs Android Studio's SDK, nothing else).

## Do phone and laptop agree?

    node phone/test/same.mjs [seed]
    node phone/test/sealed.mjs

The first makes hundreds of random changes on both sides and compares events, repeats, reminder times and lists:
run it after any change to `recur.rs`, `events.rs`, `src/recur.ts` or `src/model.ts`. The second lets the app's own
Wi-Fi code talk to the laptop's. Both use made-up data.

## How it is kept safe

- Everything is closed until "Use Elise on my phone" is switched on.
- One phone at a time, paired over the cable with a six-digit code (once, five minutes, five tries).
- The cable door listens on 127.0.0.1 only. The Wi-Fi door is open to the network, but every message is sealed
  (AES-256-GCM) with a secret only the paired phone has, which is never sent. Anyone else gets no answer.
- The phone can see and edit the calendar, checklists, projects, products and the yearly list. It can't
  talk to Elise (so it never costs anything), reach files, settings or the API key, or remove projects
  or products.

## Files

| File | What it is |
|---|---|
| `src/PhoneApp.tsx` | Pairing, the two tabs, asking the laptop for news while open |
| `src/CalendarTab.tsx`, `src/Editor.tsx`, `src/YearList.tsx` | Week, month, year, search, the editor, the yearly checklist |
| `src/ProjectsTab.tsx`, `src/Tasks.tsx` | Checklists, projects, products |
| `src/api.ts` | What the screens ask for and do |
| `src/store.ts` | The phone's copy, the changes the laptop hasn't got yet, the exchange |
| `src/model.ts`, `src/recur.ts` | What each change does; repeats and reminder times (same rules as the laptop's) |
| `android/src` | The app: keeps the data, finds the laptop, updates with the app closed, shows reminders |
| `src/back.ts` | The phone's Back button closes what is open |
| `try.mjs` | The practice run above |
