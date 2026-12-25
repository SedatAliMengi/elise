# Elise on the phone

The phone page: Elise's own screens for a phone. The phone opens the Elise that is running
on the laptop, so there is one calendar and one set of checklists and nothing to sync.

Everything for the phone is in this folder, except the part that has to live inside Elise:
`src-tauri/src/phone.rs`, the door it talks to (tests in `phone_tests.rs`), and the switch in
`src/calendar/PhoneSettings.tsx`. The eye, the event editor and the colours are the laptop's own
(imported from `src/`), so a change there shows up here too.

## Try it on this PC

    npm run phone

Then open http://localhost:14780 and type the practice code `123456`. It runs on made-up data in
memory; the real calendar is never opened.

## The Android app

    npm run build:phone
    node phone/android/build.mjs

makes `installer/Elise-phone.apk`: this page inside a small app (needs Android Studio's SDK, nothing else). Without the
laptop it shows what it last saw, and keeps new ideas and product notes to send later. Away from the laptop it needs a
private link between the two devices; the laptop's address on it goes in `phone/android/laptop.txt`, which stays out of git.

## How it is kept safe

- The door listens on 127.0.0.1 only, and is closed until "Use Elise on my phone" is switched on.
- One phone at a time, paired with a six-digit code (once, five minutes, five tries).
- The phone can see and edit the calendar, checklists, projects, products and the yearly list. It can't
  talk to Elise (so it never costs anything), reach files, settings or the API key, or remove projects
  or products.

## Files

| File | What it is |
|---|---|
| `src/PhoneApp.tsx` | Pairing, the two tabs, asking the laptop for news every 4 seconds |
| `src/CalendarTab.tsx`, `src/Editor.tsx`, `src/YearList.tsx` | Week, month, year, search, the editor, the yearly checklist |
| `src/ProjectsTab.tsx`, `src/Tasks.tsx` | Checklists, projects, products |
| `src/api.ts` | The line to the door |
| `src/offline.ts` | The copy on the phone, and what waits to be sent |
| `src/back.ts` | The phone's Back button closes what is open |
| `try.mjs` | The practice run above |
