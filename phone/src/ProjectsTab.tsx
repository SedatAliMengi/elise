import { AnimatePresence, motion } from "motion/react";
import { useCallback, useEffect, useRef, useState } from "react";
import { tint } from "../../src/lib/mode";
import type { Product, ProductStatus, Project, ProjectsBoard, ProjectStatus, ProjectTask } from "../../src/lib/types";
import { columnsOf } from "../../src/projects/arrange";
import { api } from "./api";
import { useBack } from "./back";
import { useElise } from "./PhoneApp";
import Tasks from "./Tasks";

const NORMAL = "normal";
const ELISE = "elise";
const FOLDS = "elise-phone-folds";
const TAGS: [ProjectStatus | null, string][] = [
  [null, "No tag"],
  ["for_now", "Finished for now"],
  ["done", "Fully finished"],
];
const PRODUCT_TAGS: [ProductStatus, string][] = [
  ["not_ready", "Not Ready"],
  ["live", "Live"],
];

const readFolds = (): string[] => {
  try {
    return JSON.parse(localStorage.getItem(FOLDS) ?? "[]");
  } catch {
    return [];
  }
};
const col = (c: string) => ({ "--c": tint(c) }) as React.CSSProperties;

export default function ProjectsTab() {
  const { rev, refresh, tell } = useElise();
  const [board, setBoard] = useState<ProjectsBoard | null>(null);
  const [folds, setFolds] = useState(readFolds);
  const [openId, setOpenId] = useState<string | null>(null);
  const [product, setProduct] = useState<string | null>(null);
  useBack(product !== null, () => setProduct(null));

  const load = useCallback(() => {
    api.projectsGet().then(setBoard).catch(tell);
  }, [tell]);
  useEffect(load, [load, rev]);

  /** The screen changes at once; if Elise says no, say so and show the truth. */
  const run = async (p: Promise<unknown>) => {
    try {
      await p;
      refresh();
      return true;
    } catch (e) {
      tell(e);
      load();
      return false;
    }
  };
  const addAndLoad = async (p: Promise<unknown>) => {
    const ok = await run(p);
    load();
    return ok;
  };

  if (!board) return <div className="scroll" />;

  const mapTasks = (f: (t: ProjectTask) => ProjectTask | null) => {
    const m = (l: ProjectTask[]) => l.map(f).filter((t): t is ProjectTask => !!t);
    setBoard({ ...board, elise: m(board.elise), normal: m(board.normal), projects: board.projects.map((p) => ({ ...p, tasks: m(p.tasks) })) });
  };
  const list = (id: string, tasks: ProjectTask[]) => (
    <Tasks
      tasks={tasks}
      placeholder="Add an idea"
      onAdd={(text) => addAndLoad(api.taskAdd(id, text))}
      onTick={(t) => {
        mapTasks((x) => (x.id === t.id ? { ...x, done: !t.done } : x));
        run(api.taskSetDone(t.id, !t.done));
      }}
      onText={(t, text) => {
        mapTasks((x) => (x.id === t.id ? { ...x, text } : x));
        run(api.taskSetText(t.id, text));
      }}
      onRemove={(t) => {
        mapTasks((x) => (x.id === t.id ? null : x));
        run(api.taskRemove(t.id));
      }}
    />
  );
  const count = (tasks: ProjectTask[]) => tasks.length > 0 && <em>{`${tasks.filter((t) => t.done).length}/${tasks.length}`}</em>;

  const card = (p: Project) => {
    const open = openId === p.id;
    return (
      <article key={p.id} className={`card ${p.status ?? ""}`} style={col(p.color)}>
        <button className="card__head" aria-expanded={open} onClick={() => setOpenId(open ? null : p.id)}>
          <span>{p.name}</span>
          {p.status && <small>{TAGS.find(([s]) => s === p.status)![1]}</small>}
          {count(p.tasks)}
        </button>
        {open && (
          <>
            {list(p.id, p.tasks)}
            <div className="seg" role="group" aria-label="Tag">
              {TAGS.map(([s, label]) => (
                <button
                  key={label}
                  className={p.status === s ? "on" : ""}
                  aria-pressed={p.status === s}
                  onClick={() => {
                    setBoard({ ...board, projects: board.projects.map((x) => (x.id === p.id ? { ...x, status: s } : x)) });
                    run(api.projectSetStatus(p.id, s));
                  }}
                >
                  {label}
                </button>
              ))}
            </div>
          </>
        )}
      </article>
    );
  };

  const fold = (id: string) => {
    const next = folds.includes(id) ? folds.filter((f) => f !== id) : [...folds, id];
    setFolds(next);
    localStorage.setItem(FOLDS, JSON.stringify(next));
  };
  const byId = new Map(board.projects.map((p) => [p.id, p]));
  const shown = board.products.find((p) => p.id === product);

  return (
    <>
      <div className="scroll">
        <details className="card" open>
          <summary>
            <span>Normal Checklist</span>
            {count(board.normal)}
          </summary>
          {list(NORMAL, board.normal)}
        </details>
        <details className="card">
          <summary>
            <span>Elise's own list</span>
            {count(board.elise)}
          </summary>
          {list(ELISE, board.elise)}
        </details>

        <h2>Projects</h2>
        {/* The laptop's four columns, one after the other. */}
        {columnsOf(board)
          .flat()
          .map((e) => {
            if (!e.group) return byId.has(e.id) ? card(byId.get(e.id)!) : null;
            const g = board.groups.find((x) => x.id === e.id)!;
            const folded = folds.includes(g.id);
            return (
              <section key={g.id} className="group" style={col(g.color)}>
                <button className="group__head" aria-expanded={!folded} onClick={() => fold(g.id)}>
                  <span>{g.name}</span>
                  <em>{e.items.length}</em>
                </button>
                {!folded && e.items.map((id) => byId.has(id) && card(byId.get(id)!))}
              </section>
            );
          })}
        <NewOne label="New project" onAdd={(n) => addAndLoad(api.projectAdd(n))} />

        <h2>Products</h2>
        {board.products.map((p) => (
          <button key={p.id} className={`card card__head product ${p.status}`} onClick={() => setProduct(p.id)}>
            <span>
              {p.name}
              {p.note && <small className="peek">{p.note.split("\n")[0]}</small>}
            </span>
            <em>{PRODUCT_TAGS.find(([s]) => s === p.status)![1]}</em>
          </button>
        ))}
        <NewOne label="New product" onAdd={(n) => addAndLoad(api.productAdd(n))} />
      </div>
      <AnimatePresence>
        {shown && (
          <ProductSheet
            key={shown.id}
            product={shown}
            onClose={() => setProduct(null)}
            onChange={(patch, save) => {
              setBoard((b) => b && { ...b, products: b.products.map((x) => (x.id === shown.id ? { ...x, ...patch } : x)) });
              return run(save);
            }}
          />
        )}
      </AnimatePresence>
    </>
  );
}

function NewOne({ label, onAdd }: { label: string; onAdd: (name: string) => Promise<boolean> }) {
  const [name, setName] = useState<string | null>(null);
  if (name === null)
    return (
      <button className="btn ghost wide" onClick={() => setName("")}>
        {label}
      </button>
    );
  return (
    <form
      className="line"
      onSubmit={async (e) => {
        e.preventDefault();
        if (name.trim() && (await onAdd(name))) setName(null);
      }}
    >
      <input className="input" autoFocus maxLength={40} placeholder="Its name" aria-label={label} value={name} onChange={(e) => setName(e.target.value)} />
      <button className="btn" disabled={!name.trim()}>
        Add
      </button>
      <button type="button" className="btn ghost" onClick={() => setName(null)}>
        Cancel
      </button>
    </form>
  );
}

/** A product's tag and note. The note saves itself, also on the way out. */
function ProductSheet({ product, onClose, onChange }: { product: Product; onClose: () => void; onChange: (patch: Partial<Product>, save: Promise<unknown>) => Promise<boolean> }) {
  const [name, setName] = useState(product.name);
  const [note, setNote] = useState(product.note);
  const [state, setState] = useState("");
  const saved = useRef(product.note);
  const latest = useRef(note);
  latest.current = note;
  const timer = useRef(0);

  const flush = useRef(async () => {});
  flush.current = async () => {
    clearTimeout(timer.current);
    const n = latest.current;
    if (n === saved.current) return;
    const before = saved.current;
    saved.current = n;
    setState("Saving…");
    const ok = await onChange({ note: n }, api.productSetNote(product.id, n));
    if (!ok) saved.current = before;
    setState(ok ? "Saved" : "Not saved yet");
  };
  useEffect(() => {
    const out = () => flush.current();
    document.addEventListener("visibilitychange", out);
    return () => {
      document.removeEventListener("visibilitychange", out);
      flush.current();
    };
  }, []);

  const rename = () => {
    const n = name.trim();
    if (!n) return setName(product.name);
    if (n !== product.name) onChange({ name: n }, api.productUpdate(product.id, n, product.status));
  };

  return (
    <motion.section className="sheet" initial={{ y: "100%" }} animate={{ y: 0 }} exit={{ y: "100%" }} transition={{ duration: 0.28, ease: [0.22, 1, 0.36, 1] }}>
      <header>
        <input className="editor__title" maxLength={40} aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} onBlur={rename} />
        <button className="btn" onClick={onClose}>
          Close
        </button>
      </header>
      <div className="seg" role="group" aria-label="Tag">
        {PRODUCT_TAGS.map(([s, label]) => (
          <button key={s} className={product.status === s ? "on" : ""} aria-pressed={product.status === s} onClick={() => onChange({ status: s }, api.productUpdate(product.id, product.name, s))}>
            {label}
          </button>
        ))}
      </div>
      <textarea
        className="input"
        placeholder="Write anything about it"
        aria-label="Note"
        maxLength={20000}
        value={note}
        onChange={(e) => {
          setNote(e.target.value);
          setState("");
          clearTimeout(timer.current);
          timer.current = window.setTimeout(() => flush.current(), 700);
        }}
        onBlur={() => flush.current()}
      />
      <p className="sheet__state" role="status">
        {state}
      </p>
    </motion.section>
  );
}
