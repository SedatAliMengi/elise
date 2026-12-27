import { AnimatePresence, motion } from "motion/react";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import Eye from "../../src/components/Eye";
import { requestMode } from "../../src/lib/mode";
import type { EyeState } from "../../src/lib/types";
import { say } from "./api";
import CalendarTab from "./CalendarTab";
import type { Prefs } from "./model";
import ProjectsTab from "./ProjectsTab";
import { pair, store, sync } from "./store";

type Tab = "calendar" | "projects";
const TABS: [Tab, string][] = [
  ["projects", "Projects"],
  ["calendar", "Calendar"],
];
/** How often to ask the laptop whether something changed there. */
const ASK_EVERY = 4000;
const ASK_AWAY = 15000;

interface Shared {
  prefs: Prefs;
  now: Date;
  /** Changes when the data did: reload. */
  rev: string;
  /** Exchange with the laptop now. */
  refresh: () => void;
  /** A sentence at the bottom of the screen (errors). */
  tell: (e: unknown) => void;
}
const Ctx = createContext<Shared | null>(null);
export const useElise = () => useContext(Ctx)!;

export default function PhoneApp() {
  const paired = useSyncExternalStore(store.watch, store.paired);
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
      <p>Plug the phone into your laptop. There, open Elise → Settings → Phone, press “Connect a phone”, and type the code here.</p>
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
  const version = useSyncExternalStore(store.watch, store.version);
  const [now, setNow] = useState(() => new Date());
  const [eye, setEye] = useState<EyeState>("appearing");
  const [note, setNote] = useState("");
  const noteTimer = useRef(0);
  const view = store.view();
  const near = store.near();
  const waiting = store.waiting();
  const notes = store.notes();

  // While the page is looked at, ask for news; less often with the laptop away.
  // With the app closed, the app itself does it (phone/android, SyncJob).
  useEffect(() => {
    let last = 0;
    const look = () => {
      if (document.visibilityState !== "visible") return;
      setNow((n) => (Math.floor(n.getTime() / 60000) === Math.floor(Date.now() / 60000) ? n : new Date()));
      if (Date.now() - last < (store.near() ? ASK_EVERY : ASK_AWAY) - 500) return;
      last = Date.now();
      sync();
    };
    const back = () => {
      last = 0;
      look();
    };
    look();
    const t = window.setInterval(look, ASK_EVERY);
    document.addEventListener("visibilitychange", back);
    const wake = window.setTimeout(() => setEye((s) => (s === "appearing" ? "idle" : s)), 900);
    return () => {
      clearInterval(t);
      clearTimeout(wake);
      document.removeEventListener("visibilitychange", back);
    };
  }, []);

  // Nihil is switched on the laptop, by typing it to her; the phone follows.
  const nihil = view?.prefs.nihil;
  useEffect(() => {
    if (nihil !== undefined) requestMode(nihil);
  }, [nihil]);

  const tell = useCallback((e: unknown) => {
    setNote(say(e));
    clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(""), 5000);
  }, []);

  const shared = useMemo(() => view && { prefs: view.prefs, now, rev: String(version), refresh: sync, tell }, [view, now, version, tell]);

  return (
    <div className="phone">
      <header className="top">
        <Eye state={eye} size={96} title="Elise" />
      </header>
      {near === false && view && (
        <p className="away" role="status">
          Your laptop isn’t nearby. {waiting ? `${waiting} change${waiting === 1 ? " is" : "s are"} waiting for it.` : "Everything works; it catches up later."}
        </p>
      )}
      {notes.length > 0 && (
        <div className="offline" role="alert">
          {notes.map((n, i) => (
            <p key={i}>{n}</p>
          ))}
          <button className="btn" onClick={store.clearNotes}>
            OK
          </button>
        </div>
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
      {!shared && (
        <main className="wait">
          <p>{near === false ? "I need to reach your laptop once before I can show anything. Is it on, with Elise running?" : "Waking Elise…"}</p>
        </main>
      )}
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
