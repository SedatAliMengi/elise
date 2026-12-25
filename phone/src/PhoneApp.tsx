import { addMonths, startOfMonth } from "date-fns";
import { AnimatePresence, motion } from "motion/react";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import Eye from "../../src/components/Eye";
import { fromNaive, toNaive } from "../../src/lib/dates";
import { requestMode } from "../../src/lib/mode";
import type { EyeState } from "../../src/lib/types";
import { api, type ElisePrefs, isOffline, isPaired, pair, say, watchPairing } from "./api";
import CalendarTab from "./CalendarTab";
import ProjectsTab from "./ProjectsTab";

type Tab = "calendar" | "projects";
const TABS: [Tab, string][] = [
  ["projects", "Projects"],
  ["calendar", "Calendar"],
];
/** How often to ask the laptop whether something changed there. */
const ASK_EVERY = 4000;

interface Shared {
  prefs: ElisePrefs;
  /** The laptop's clock: event times are its wall-clock times. */
  now: Date;
  /** Changes when the data did: reload. */
  rev: string;
  /** After a change made here. */
  refresh: () => void;
  /** A sentence at the bottom of the screen (errors). */
  tell: (e: unknown) => void;
}
const Ctx = createContext<Shared | null>(null);
export const useElise = () => useContext(Ctx)!;

export default function PhoneApp() {
  const [paired, setPaired] = useState(isPaired);
  useEffect(() => watchPairing(setPaired), []);
  return paired ? <Connected /> : <Pair />;
}

function Pair() {
  const [code, setCode] = useState("");
  const [msg, setMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true);
    setMsg("");
    try {
      await pair(code);
    } catch (e) {
      setMsg(say(e));
      setCode("");
      setBusy(false);
    }
  };
  return (
    <main className="pair">
      <Eye state="idle" size={190} />
      <h1>Elise</h1>
      <p>On your laptop, open Elise → Settings → Phone, press “Connect a phone”, and type the code here.</p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          go();
        }}
      >
        <input
          className="input pair__code"
          inputMode="numeric"
          autoComplete="one-time-code"
          aria-label="Six-digit code"
          placeholder="000000"
          maxLength={6}
          value={code}
          onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
        />
        <button className="btn primary" disabled={code.length !== 6 || busy}>
          Connect
        </button>
      </form>
      <p className="pair__msg" role="alert">
        {msg}
      </p>
    </main>
  );
}

function Connected() {
  const [tab, setTab] = useState<Tab>("projects");
  const [prefs, setPrefs] = useState<ElisePrefs | null>(api.lastState);
  const [offline, setOffline] = useState(false);
  /** Goes up when the laptop comes back: what was shown meanwhile may be old. */
  const [back, setBack] = useState(0);
  const was = useRef(false);
  const [eye, setEye] = useState<EyeState>("appearing");
  const [note, setNote] = useState("");
  const noteTimer = useRef(0);

  const refresh = useCallback(() => {
    api
      .state()
      .then((s) => {
        if (was.current) setBack((n) => n + 1);
        was.current = false;
        setOffline(false);
        // Re-render only for news: a change, or a new minute.
        setPrefs((p) => (p && JSON.stringify({ ...p, now: "" }) === JSON.stringify({ ...s, now: "" }) && p.now.slice(0, 16) === s.now.slice(0, 16) ? p : s));
      })
      .catch((e) => {
        if (!isOffline(e)) return;
        was.current = true;
        setOffline(true);
        setPrefs((p) => {
          const s = p && { ...p, now: toNaive(new Date()) };
          return s && p.now.slice(0, 16) === s.now.slice(0, 16) ? p : s;
        });
      });
  }, []);

  useEffect(() => {
    const ask = () => document.visibilityState === "visible" && refresh();
    ask();
    const t = window.setInterval(ask, ASK_EVERY);
    document.addEventListener("visibilitychange", ask);
    const wake = window.setTimeout(() => setEye((s) => (s === "appearing" ? "idle" : s)), 900);
    return () => {
      clearInterval(t);
      clearTimeout(wake);
      document.removeEventListener("visibilitychange", ask);
    };
  }, [refresh]);

  // Nihil is switched on the laptop, by typing it to her; the phone follows.
  const nihil = prefs?.nihil;
  useEffect(() => {
    if (nihil !== undefined) requestMode(nihil);
  }, [nihil]);

  // The months around now, so the calendar can be read without the laptop.
  const rev = prefs?.rev;
  useEffect(() => {
    if (rev === undefined || offline) return;
    const m = startOfMonth(new Date());
    api.listOccurrences(toNaive(addMonths(m, -2)), toNaive(addMonths(m, 7))).catch(() => {});
  }, [rev, back, offline]);

  const tell = useCallback((e: unknown) => {
    setNote(say(e));
    clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(""), 5000);
  }, []);

  const shared = useMemo(() => prefs && { prefs, now: fromNaive(prefs.now), rev: `${prefs.rev}/${back}`, refresh, tell }, [prefs, back, refresh, tell]);

  return (
    <div className="phone">
      <header className="top">
        <Eye state={eye} size={96} title="Elise" />
      </header>
      {offline && (
        <p className="offline" role="status">
          Your laptop is out of reach. Ideas and notes you write now are kept here and sent when it’s back.
        </p>
      )}
      {shared && (
        <Ctx.Provider value={shared}>
          {/* Both stay loaded, so switching is instant and a half-typed line isn't lost. */}
          <main hidden={tab !== "calendar"}>
            <CalendarTab />
          </main>
          <main hidden={tab !== "projects"}>
            <ProjectsTab />
          </main>
        </Ctx.Provider>
      )}
      {!shared && !offline && <main className="wait">Waking Elise…</main>}
      {!shared && offline && <main />}
      <AnimatePresence>
        {note && (
          <motion.p className="tell" role="alert" initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} onClick={() => setNote("")}>
            {note}
          </motion.p>
        )}
      </AnimatePresence>
      <nav className="tabs">
        {TABS.map(([t, label]) => (
          <button key={t} className={tab === t ? "on" : ""} aria-current={tab === t ? "page" : undefined} onClick={() => setTab(t)}>
            {label}
          </button>
        ))}
      </nav>
    </div>
  );
}
