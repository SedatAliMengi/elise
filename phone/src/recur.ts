import type { CalEvent, Occurrence, Reminder } from "../../src/lib/types";

/**
 * Repeats and reminder times on the phone: the same rules, line by line, as
 * src-tauri/src/recur.rs. Change one and the other has to follow; the check in
 * phone/test compares them.
 *
 * Times are wall-clock without a zone. For sums they are treated as if they were
 * UTC, so a clock change in between never shifts anything.
 */
const MIN = 60_000;
export const DAY = 1440 * MIN;
const MAX_ITER = 200_000;

export const ms = (s: string) => Date.parse(s.length === 10 ? `${s}T00:00:00Z` : `${s}Z`);
export const naive = (t: number) => new Date(t).toISOString().slice(0, 19);
export const dayOf = (t: number) => Math.floor(t / DAY) * DAY;
export const dateOf = (t: number) => naive(t).slice(0, 10);
const weekday = (t: number) => (new Date(t).getUTCDay() + 6) % 7;

export function duration(ev: CalEvent): number {
  const len = ev.end ? ms(ev.end) - ms(ev.start) : 0;
  return len > 0 ? len : ev.allDay ? DAY : 0;
}

/** Start times of every occurrence overlapping `[from, to)`. */
export function starts(ev: CalEvent, from: number, to: number): number[] {
  const dur = duration(ev);
  const start = ms(ev.start);
  const overlaps = (s: number) => s < to && (s + dur > from || (dur === 0 && s >= from));
  const rec = ev.recurrence;
  if (!rec) return overlaps(start) ? [start] : [];

  const first = dayOf(start);
  const time = start - first;
  const step = Math.max(1, rec.interval ?? 1);
  const until = rec.until ? ms(rec.until) : null;
  const out: number[] = [];
  const skip = new Set(ev.exdates);
  let made = 0;
  // Without a count we may skip ahead to just before the window.
  const mayJump = rec.count == null;
  const window = dayOf(from - dur) - DAY;

  /** False: nothing more to come. */
  const emit = (d: number): boolean => {
    if (until !== null && d > until) return false;
    if (rec.count != null && made >= rec.count) return false;
    made++;
    const s = d + time;
    if (s >= to) return false;
    if (!skip.has(dateOf(d)) && overlaps(s)) out.push(s);
    return true;
  };

  if (rec.freq === "daily") {
    let k = mayJump && window > first ? Math.floor((window - first) / DAY / step) : 0;
    for (let i = 0; i < MAX_ITER && emit(first + k * step * DAY); i++) k++;
  } else if (rec.freq === "weekly") {
    const days = [...new Set(rec.byWeekday?.length ? rec.byWeekday : [weekday(first)])].sort((a, b) => a - b);
    const week0 = first - weekday(first) * DAY;
    let w = mayJump && window > week0 ? Math.floor((window - week0) / DAY / 7 / step) : 0;
    all: for (let i = 0; i < MAX_ITER; i++, w++) {
      for (const wd of days) {
        const d = week0 + (w * 7 * step + wd) * DAY;
        if (d >= first && !emit(d)) break all;
      }
    }
  } else {
    const months = rec.freq === "monthly" ? step : step * 12;
    const of = (t: number) => new Date(t).getUTCFullYear() * 12 + new Date(t).getUTCMonth();
    const base = of(first);
    const day = new Date(first).getUTCDate();
    let k = mayJump && window > first ? Math.max(0, Math.floor((of(window) - base) / months) - 1) : 0;
    for (let i = 0; i < MAX_ITER; i++) {
      const m = base + k * months;
      k++;
      const d = Date.UTC(Math.floor(m / 12), m % 12, day);
      // Months without that day (the 31st, Feb 29) are skipped.
      if (of(d) !== m) {
        if (Math.floor(m / 12) > new Date(to).getUTCFullYear() + 1) break;
        continue;
      }
      if (!emit(d)) break;
    }
  }
  return out;
}

export function occurrences(events: CalEvent[], from: string, to: string): Occurrence[] {
  const out: Occurrence[] = [];
  for (const event of [...events].sort((a, b) => (a.start < b.start ? -1 : a.start > b.start ? 1 : 0))) {
    const dur = duration(event);
    for (const s of starts(event, ms(from), ms(to))) out.push({ event, start: naive(s), end: naive(s + dur) });
  }
  return out.sort((a, b) => Number(b.event.allDay) - Number(a.event.allDay) || (a.start < b.start ? -1 : a.start > b.start ? 1 : 0));
}

const clock = (hhmm: string) => {
  const [h, m] = hhmm.split(":").map(Number);
  return (h * 60 + m) * MIN;
};

export function fireTime(r: Reminder, allDay: boolean, occ: number, defaultTime: string): number {
  if (r.at) return ms(r.at);
  const offset = Math.max(0, r.offsetMin ?? 0);
  if (r.atTime || allDay) return dayOf(occ) - Math.floor((offset + 1439) / 1440) * DAY + clock(r.atTime || defaultTime);
  return occ - offset * MIN;
}

export interface Coming {
  id: string;
  fire: string;
  title: string;
  start: string;
  allDay: boolean;
  location: string | null;
}

/** The reminders to come, the nearest first: what the phone's notifications are made of. */
export function upcoming(events: CalEvent[], defaultTime: string, now: number): Coming[] {
  const last = now + 400 * DAY;
  const found: Coming[] = [];
  for (const ev of events) {
    if (!ev.reminders.length) continue;
    const occs = starts(ev, now - DAY, last);
    for (const r of ev.reminders)
      for (const occ of r.at ? [ms(ev.start)] : occs) {
        const fire = fireTime(r, ev.allDay, occ, defaultTime);
        if (fire > now && fire <= last) found.push({ id: r.id, fire: naive(fire), title: ev.title, start: naive(occ), allDay: ev.allDay, location: ev.location ?? null });
      }
  }
  const key = (c: Coming) => `${c.fire} ${c.start} ${c.title} ${c.id}`;
  return found.sort((a, b) => (key(a) < key(b) ? -1 : 1)).slice(0, 300);
}
