import { AnimatePresence, motion } from "motion/react";
import { useCallback, useEffect, useMemo, useState } from "react";
import Eye from "../components/Eye";
import { api, on } from "../lib/api";
import { tint, useNihil } from "../lib/mode";
import type { StorageCat, StorageDrive, StorageGame, StorageItem, StorageProgress, StorageScan } from "../lib/types";
import "./storage.css";

/**
 * File sizes (Settings → Custom functions): what takes up space on the
 * owner's drives. The scan runs in Rust (storage.rs); this view shows Elise
 * searching, then the results by category, with the installed games found
 * through their launchers. Read-only: Elise never deletes, moves or
 * uninstalls anything (the owner's rule); each item only has "Show in folder",
 * so any cleaning up is done by the owner, outside Elise.
 */

const CAT: Record<StorageCat, { label: string; color: string }> = {
  games: { label: "Games", color: "#b44cff" },
  videos: { label: "Videos", color: "#ff4f6d" },
  images: { label: "Images", color: "#22b8cf" },
  music: { label: "Music", color: "#4cd6a0" },
  archives: { label: "Archives", color: "#f2a93b" },
  installers: { label: "Installers", color: "#ff8a3d" },
  documents: { label: "Documents", color: "#5b6cff" },
  development: { label: "Development", color: "#38bdf8" },
  apps: { label: "Apps", color: "#9a8db3" },
  caches: { label: "Caches and temp", color: "#c9c6d8" },
  system: { label: "Windows", color: "#6b5f84" },
  other: { label: "Other", color: "#4a4060" },
};

type Tab = "overview" | "games" | "files" | "folders" | StorageCat;

export function fmtSize(b: number): string {
  if (b >= 1e12) return `${(b / 1e12).toFixed(2)} TB`;
  if (b >= 1e9) return `${(b / 1e9).toFixed(1)} GB`;
  if (b >= 1e6) return `${Math.round(b / 1e6)} MB`;
  if (b >= 1e3) return `${Math.round(b / 1e3)} KB`;
  return `${b} B`;
}

const fmtDate = (unix: number) => new Date(unix * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
function ago(unix: number): string {
  const days = Math.floor((Date.now() / 1000 - unix) / 86400);
  if (days < 1) return "today";
  if (days < 31) return `${days} day${days === 1 ? "" : "s"} ago`;
  const m = Math.floor(days / 30.4);
  if (m < 12) return `${m} month${m === 1 ? "" : "s"} ago`;
  const y = Math.floor(days / 365);
  return `${y} year${y === 1 ? "" : "s"} ago`;
}
const folderOf = (p: string) => p.slice(0, Math.max(0, p.lastIndexOf("\\"))) || p;

interface Props {
  onClose: () => void;
  onError: (msg: string) => void;
}

export default function StorageView({ onClose, onError }: Props) {
  const nihil = useNihil();
  const [drives, setDrives] = useState<StorageDrive[]>([]);
  const [picked, setPicked] = useState<string[]>([]);
  const [result, setResult] = useState<StorageScan | null>(null);
  const [scanning, setScanning] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [progress, setProgress] = useState<StorageProgress | null>(null);
  const [tab, setTab] = useState<Tab>("overview");
  const [open, setOpen] = useState<string | null>(null);

  const start = useCallback(
    (letters: string[]) => {
      if (!letters.length) {
        onError("Pick at least one drive.");
        return;
      }
      setScanning(true);
      setProgress(null);
      setOpen(null);
      api.storageScan(letters).catch((e) => {
        setScanning(false);
        onError(String(e));
      });
    },
    [onError],
  );

  // Drives and the last scan; the first time, scan the fixed drives right away.
  useEffect(() => {
    Promise.all([api.storageDrives(), api.storageLast()])
      .then(([d, last]) => {
        setDrives(d);
        const fixed = d.filter((x) => !x.removable).map((x) => x.letter);
        setPicked(last?.scanned?.length ? last.scanned.filter((l) => d.some((x) => x.letter === l)) : fixed);
        setLoaded(true);
        if (last) setResult(last);
        else start(fixed);
      })
      .catch((e) => onError(String(e)));
  }, [onError, start]);

  useEffect(() => {
    const offs = [
      on<StorageProgress>("storage-progress", setProgress),
      on<{ result?: StorageScan; error?: string }>("storage-done", (d) => {
        setScanning(false);
        if (d.result) {
          setResult(d.result);
          setTab("overview");
        } else if (d.error && d.error !== "Scan stopped.") onError(d.error);
      }),
    ];
    return () => offs.forEach((f) => f());
  }, [onError]);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (open) setOpen(null);
      else onClose();
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [open, onClose]);

  const cats = useMemo(() => (result?.categories ?? []).filter((c) => c.size > 0), [result]);
  const maxCat = Math.max(1, ...cats.map((c) => c.size));
  const color = (c: StorageCat) => (nihil ? tint(CAT[c].color) : CAT[c].color);

  // ---------------- rows ----------------

  const itemRow = (it: StorageItem, max: number) => {
    const isOpen = open === it.path;
    return (
      <div key={it.path} className={`stor__row ${isOpen ? "stor__row--open" : ""}`}>
        <button className="stor__line" onClick={() => setOpen(isOpen ? null : it.path)}>
          <span className="stor__name">
            <span>{it.name}</span>
            <small>{folderOf(it.path)}</small>
          </span>
          <span className="stor__bar">
            <i style={{ width: `${Math.max(2, (it.size / max) * 100)}%`, background: color(it.category) }} />
          </span>
          <span className="stor__size">{fmtSize(it.size)}</span>
        </button>
        <AnimatePresence initial={false}>
          {isOpen && (
            <motion.div className="stor__detail" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.2 }}>
              <div className="stor__label">Location</div>
              <div className="stor__path">{it.path}</div>
              <div className="stor__meta">
                {CAT[it.category].label}
                {it.modified ? ` · last changed ${fmtDate(it.modified)} (${ago(it.modified)})` : ""}
              </div>
              <div className="stor__actions">
                <button className="btn" onClick={() => api.storageShow(it.path).catch((e) => onError(String(e)))}>
                  Show in folder
                </button>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    );
  };

  const gameRow = (g: StorageGame, max: number) => {
    const isOpen = open === g.path;
    return (
      <div key={g.path} className={`stor__row ${isOpen ? "stor__row--open" : ""}`}>
        <button className="stor__line" onClick={() => setOpen(isOpen ? null : g.path)}>
          <span className="stor__name">
            <span>{g.name}</span>
            <small>
              {g.launcher}
              {g.lastPlayed ? ` · played ${ago(g.lastPlayed)}` : ""}
            </small>
          </span>
          <span className="stor__bar">
            <i style={{ width: `${Math.max(2, (g.size / max) * 100)}%`, background: color("games") }} />
          </span>
          <span className="stor__size">{fmtSize(g.size)}</span>
        </button>
        <AnimatePresence initial={false}>
          {isOpen && (
            <motion.div className="stor__detail" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.2 }}>
              <div className="stor__label">Location</div>
              <div className="stor__path">{g.path}</div>
              <div className="stor__meta">
                {g.launcher}
                {g.lastPlayed ? ` · last played ${fmtDate(g.lastPlayed)}` : ""}
              </div>
              <div className="stor__actions">
                <button className="btn" onClick={() => api.storageShow(g.path).catch((e) => onError(String(e)))}>
                  Show in folder
                </button>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    );
  };

  // ---------------- tabs ----------------

  const body = () => {
    if (!result) return null;
    if (tab === "overview") {
      const scannedDrives = result.drives.filter((d) => result.scanned.includes(d.letter));
      return (
        <div className="stor__overview">
          <section>
            <h4>Drives</h4>
            {scannedDrives.map((d) => (
              <div key={d.letter} className="stor__drive">
                <div className="stor__drive-head">
                  <b>{d.letter}:</b>
                  <span>
                    {fmtSize(d.total - d.free)} used of {fmtSize(d.total)} · {fmtSize(d.free)} free
                  </span>
                </div>
                <div className="stor__drive-bar">
                  <i style={{ width: `${((d.total - d.free) / d.total) * 100}%` }} />
                </div>
              </div>
            ))}
          </section>
          <section>
            <h4>By category</h4>
            {cats.map((c) => (
              <button key={c.category} className="stor__cat" onClick={() => setTab(c.category === "games" ? "games" : c.category)}>
                <span className="stor__cat-name">
                  <i style={{ background: color(c.category) }} />
                  {CAT[c.category].label}
                </span>
                <span className="stor__bar">
                  <i style={{ width: `${Math.max(1.5, (c.size / maxCat) * 100)}%`, background: color(c.category) }} />
                </span>
                <span className="stor__size">{fmtSize(c.size)}</span>
              </button>
            ))}
          </section>
          {result.hints.length > 0 && (
            <section>
              <h4>Worth a look</h4>
              {result.hints.map((h) => (
                <button key={h.text} className="stor__tip" onClick={() => h.category && setTab(h.category)}>
                  {h.text} ›
                </button>
              ))}
            </section>
          )}
        </div>
      );
    }
    if (tab === "games") {
      const max = Math.max(1, ...result.games.map((g) => g.size));
      return result.games.length ? (
        <div className="stor__list">{result.games.map((g) => gameRow(g, max))}</div>
      ) : (
        <p className="stor__empty">No games from Steam, Epic, Riot, EA, Ubisoft, GOG or Xbox on the scanned drives.</p>
      );
    }
    const items = tab === "files" ? result.biggestFiles : tab === "folders" ? result.biggestFolders : result.byCategory[tab] ?? [];
    const max = Math.max(1, ...items.map((i) => i.size));
    return items.length ? (
      <div className="stor__list">
        {tab === "folders" && <p className="stor__intro">Where the space really is: a folder that's almost all one subfolder shows that subfolder instead.</p>}
        {tab !== "files" && tab !== "folders" && <p className="stor__intro">The biggest files in {CAT[tab].label.toLowerCase()} (5 MB and up).</p>}
        {items.map((i) => itemRow(i, max))}
      </div>
    ) : (
      <p className="stor__empty">Nothing of 5 MB or more here.</p>
    );
  };

  const tabs: { key: Tab; label: string }[] = result
    ? [
        { key: "overview", label: "Overview" },
        ...(result.games.length ? [{ key: "games" as Tab, label: `Games · ${result.games.length}` }] : []),
        { key: "files", label: "Biggest files" },
        { key: "folders", label: "Biggest folders" },
        ...cats.filter((c) => c.category !== "games").map((c) => ({ key: c.category as Tab, label: CAT[c.category].label })),
      ]
    : [];

  return (
    <motion.div className="stor" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.3 }}>
      <div className="stor__head">
        <button className="btn ghost stor__back" onClick={onClose} title="Back to the calendar (Esc)">
          ‹ Calendar
        </button>
        <div className="stor__title">
          <h2>File sizes</h2>
          {result && !scanning && (
            <span>
              {result.scanned.map((l) => `${l}:`).join(" ")} · {result.files.toLocaleString("en-US")} files · {fmtSize(result.bytes)} · scanned {ago(result.finishedAt)}
            </span>
          )}
        </div>
        {loaded && !scanning && (
          <div className="stor__drives">
            {drives.map((d) => (
              <button
                key={d.letter}
                className={`stor__chip ${picked.includes(d.letter) ? "stor__chip--on" : ""}`}
                onClick={() => setPicked((p) => (p.includes(d.letter) ? p.filter((x) => x !== d.letter) : [...p, d.letter].sort()))}
                title={`${fmtSize(d.total - d.free)} used of ${fmtSize(d.total)}`}
              >
                {d.letter}:
              </button>
            ))}
            <button className="btn primary" onClick={() => start(picked)}>
              {result ? "Scan again" : "Scan"}
            </button>
          </div>
        )}
      </div>

      <AnimatePresence mode="wait">
        {scanning ? (
          <motion.div key="scan" className="stor__searching" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.3 }}>
            <Eye state="thinking" size={190} />
            <div className="stor__searching-text">
              Elise is searching<span className="stor__dots" />
            </div>
            <div className="stor__count">
              {progress ? `${progress.drive} · ${progress.files.toLocaleString("en-US")} files · ${fmtSize(progress.bytes)}` : "Getting started"}
            </div>
            <button className="btn ghost" onClick={() => api.storageCancel().then(() => setScanning(false))}>
              Stop
            </button>
          </motion.div>
        ) : result ? (
          <motion.div key="res" className="stor__results" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.3 }}>
            <div className="stor__tabs">
              {tabs.map((t) => (
                <button
                  key={t.key}
                  className={`stor__tab ${tab === t.key ? "stor__tab--on" : ""}`}
                  onClick={() => {
                    setTab(t.key);
                    setOpen(null);
                  }}
                >
                  {t.label}
                </button>
              ))}
            </div>
            <div className="stor__body">{body()}</div>
          </motion.div>
        ) : null}
      </AnimatePresence>

    </motion.div>
  );
}
