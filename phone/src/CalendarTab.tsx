import { addDays, addMonths, addWeeks, addYears, endOfYear, format, isSameDay, isSameMonth, set, startOfDay, startOfMonth, startOfYear } from "date-fns";
import { useEffect, useMemo, useState } from "react";
import { colorOf, hydrate, type Occ, occKey, occursOn } from "../../src/calendar/util";
import { fmtTime, fromNaive, monthGrid, toNaive, weekdayLabels, weekDays } from "../../src/lib/dates";
import type { CalEvent } from "../../src/lib/types";
import { api } from "./api";
import { useEditor } from "./Editor";
import { useElise } from "./PhoneApp";
import YearList from "./YearList";

type View = "week" | "month" | "year";

export default function CalendarTab() {
  const { now, prefs, rev, tell } = useElise();
  const monday = prefs.weekStartsMonday;
  const [view, setView] = useState<View>("month");
  /** The chosen day; the week, month or year around it is on screen. */
  const [day, setDay] = useState(() => startOfDay(now));
  const [occs, setOccs] = useState<Occ[]>([]);
  /** Out of reach, and these days were never looked at: "nothing planned" would be a lie. */
  const [unknown, setUnknown] = useState(false);
  const [find, setFind] = useState<string | null>(null);
  const { open, openEvent, create, editor } = useEditor();

  const [from, to] = useMemo(() => {
    if (view === "year") return [startOfYear(day), addDays(endOfYear(day), 1)];
    const d = view === "week" ? weekDays(day, monday) : monthGrid(day, monday);
    return [d[0], addDays(d[d.length - 1], 1)];
  }, [view, day, monday]);
  const [a, b] = [toNaive(from), toNaive(startOfDay(to))];
  useEffect(() => {
    let old = false;
    api
      .listOccurrences(a, b)
      .then((l) => {
        if (old) return;
        setOccs(l.map(hydrate));
        setUnknown(false);
      })
      .catch((e) => {
        if (old) return;
        setOccs([]);
        setUnknown(true);
        tell(e);
      });
    return () => {
      old = true;
    };
  }, [a, b, rev, tell]);

  const step = (n: number) => setDay((d) => (view === "week" ? addWeeks(d, n) : view === "month" ? addMonths(d, n) : addYears(d, n)));
  const week = weekDays(day, monday);
  const title =
    view === "year" ? format(day, "yyyy") : view === "month" ? format(day, "MMMM yyyy") : `${format(week[0], "d MMM")} – ${format(week[6], "d MMM")}`;
  const on = (d: Date) => occs.filter((o) => occursOn(o, d));

  /** A new event on that day: the next full hour today, 9 o'clock on any other day. */
  const add = (d: Date) => create(set(d, { hours: isSameDay(d, now) ? Math.min(23, now.getHours() + 1) : 9, minutes: 0, seconds: 0, milliseconds: 0 }));

  const agenda = (d: Date) =>
    on(d).map((o) => (
      <button key={occKey(o)} className="ev" style={{ "--c": colorOf(o.event) } as React.CSSProperties} onClick={() => open(o)}>
        <span className="ev__name">
          {o.event.title}
          {o.event.location && <small>{o.event.location}</small>}
        </span>
        <span className="ev__when">
          {o.event.allDay ? "All day" : fmtTime(o.s, prefs.time24h)}
          {!o.event.allDay && o.e > o.s && <small>{fmtTime(o.e, prefs.time24h)}</small>}
        </span>
      </button>
    ));

  return (
    <>
      <div className="bar">
        <div className="seg" role="group" aria-label="View">
          {(["week", "month", "year"] as View[]).map((v) => (
            <button key={v} className={view === v ? "on" : ""} aria-pressed={view === v} onClick={() => setView(v)}>
              {v[0].toUpperCase() + v.slice(1)}
            </button>
          ))}
        </div>
        <button className="btn" onClick={() => setFind(find === null ? "" : null)}>
          {find === null ? "Search" : "Close"}
        </button>
      </div>
      {find !== null ? (
        <Find query={find} onQuery={setFind} onOpen={openEvent} />
      ) : (
        <div className="scroll">
          <div className="move">
            <button className="btn icon" aria-label="Earlier" onClick={() => step(-1)}>
              ‹
            </button>
            <button className="move__title" onClick={() => setDay(startOfDay(now))} title="Back to today">
              {title}
            </button>
            <button className="btn icon" aria-label="Later" onClick={() => step(1)}>
              ›
            </button>
          </div>

          {view === "month" && (
            <>
              <div className="grid grid--head">
                {weekdayLabels(monday, "narrow").map((w, i) => (
                  <span key={i}>{w}</span>
                ))}
              </div>
              <div className="grid">
                {monthGrid(day, monday).map((d) => {
                  const list = on(d);
                  return (
                    <button
                      key={d.getTime()}
                      className={`cell ${isSameMonth(d, day) ? "" : "out"} ${isSameDay(d, day) ? "sel" : ""} ${isSameDay(d, now) ? "today" : ""}`}
                      aria-label={`${format(d, "EEEE d MMMM")}, ${list.length} event${list.length === 1 ? "" : "s"}`}
                      onClick={() => setDay(d)}
                    >
                      {format(d, "d")}
                      <span className="cell__dots">
                        {list.slice(0, 3).map((o) => (
                          <i key={occKey(o)} style={{ background: colorOf(o.event) }} />
                        ))}
                      </span>
                    </button>
                  );
                })}
              </div>
              <h2>{format(day, "EEEE d MMMM")}</h2>
              {agenda(day)}
              {on(day).length === 0 && <p className="none">{unknown ? "I can’t show this month until your laptop is back." : "Nothing planned."}</p>}
              <button className="btn primary wide" onClick={() => add(day)}>
                Add event
              </button>
            </>
          )}

          {view === "week" &&
            week.map((d) => (
              <section key={d.getTime()} className={`wday ${isSameDay(d, now) ? "today" : ""}`}>
                <h2>
                  {format(d, "EEEE d")}
                  <button className="btn icon" aria-label={`Add event on ${format(d, "EEEE d MMMM")}`} onClick={() => add(d)}>
                    +
                  </button>
                </h2>
                {agenda(d)}
              </section>
            ))}

          {view === "year" && (
            <>
              <YearList year={day.getFullYear()} />
              <div className="months">
                {Array.from({ length: 12 }, (_, m) => new Date(day.getFullYear(), m, 1)).map((m) => (
                  <Mini
                    key={m.getTime()}
                    month={m}
                    monday={monday}
                    now={now}
                    occs={occs}
                    onOpen={() => {
                      setDay(isSameMonth(m, now) ? startOfDay(now) : m);
                      setView("month");
                    }}
                  />
                ))}
              </div>
            </>
          )}
        </div>
      )}
      {editor}
    </>
  );
}

function Mini({ month, monday, now, occs, onOpen }: { month: Date; monday: boolean; now: Date; occs: Occ[]; onOpen: () => void }) {
  const next = addMonths(month, 1);
  const busy = useMemo(() => {
    const days = new Set<number>();
    for (const o of occs) {
      if (o.s >= next || o.e < month) continue;
      const end = o.e > o.s ? o.e : addDays(startOfDay(o.s), 1);
      for (let d = o.s < month ? month : startOfDay(o.s); d < end && d < next; d = addDays(d, 1)) days.add(d.getDate());
    }
    return days;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [occs, month.getTime()]);
  return (
    <button className={`mini ${isSameMonth(month, now) ? "today" : ""}`} onClick={onOpen} aria-label={format(month, "MMMM yyyy")}>
      <b>{format(month, "MMM")}</b>
      <span className="mini__grid">
        {monthGrid(startOfMonth(month), monday).map((d) => (
          <i key={d.getTime()} className={`${isSameMonth(d, month) && busy.has(d.getDate()) ? "has" : ""} ${isSameDay(d, now) && isSameMonth(d, month) ? "now" : ""}`}>
            {isSameMonth(d, month) ? d.getDate() : ""}
          </i>
        ))}
      </span>
    </button>
  );
}

function Find({ query, onQuery, onOpen }: { query: string; onQuery: (q: string) => void; onOpen: (e: CalEvent) => void }) {
  const { rev, tell } = useElise();
  const [found, setFound] = useState<CalEvent[]>([]);
  useEffect(() => {
    let old = false;
    const t = window.setTimeout(
      () =>
        api
          .searchEvents(query)
          .then((l) => !old && setFound(l))
          .catch(tell),
      200,
    );
    return () => {
      old = true;
      clearTimeout(t);
    };
  }, [query, rev, tell]);
  return (
    <div className="scroll">
      <input className="input" autoFocus placeholder="Search events" aria-label="Search events" value={query} onChange={(e) => onQuery(e.target.value)} />
      {query.trim() && found.length === 0 && <p className="none">Nothing found.</p>}
      {found.map((e) => (
        <button key={e.id} className="ev" style={{ "--c": colorOf(e) } as React.CSSProperties} onClick={() => onOpen(e)}>
          <span className="ev__name">{e.title}</span>
          <span className="ev__when">
            {format(fromNaive(e.start), "d MMM yyyy")}
            {e.recurrence && <small>repeats {e.recurrence.freq}</small>}
          </span>
        </button>
      ))}
    </div>
  );
}
