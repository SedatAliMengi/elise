import { AnimatePresence, motion, useMotionValue } from "motion/react";
import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import Eye from "../components/Eye";
import { ASPECT } from "../components/eyeArt";
import { api, ELISE_LIST, NORMAL_LIST, on } from "../lib/api";
import { tint, useNihil } from "../lib/mode";
import type { EyeState, Product, Project, ProjectGroup, ProjectsBoard, ProjectStatus, ProjectTask } from "../lib/types";
import { columnAt, columnsOf, dissolve, drop, GROUP_HEAD, layoutOf, sameTarget, targetAt, withColumns, type Box, type Dragged, type Target } from "./arrange";
import GroupFrame from "./GroupFrame";
import ProductShelf, { type ProductActions } from "./ProductShelf";
import Starfield from "./Starfield";
import TaskList, { type TaskActions } from "./TaskList";
import "./projects.css";

/**
 * Projects: Elise sits in the middle of a slow starfield and every project is
 * a card wired to her. Press a card and its task list drops down under its
 * name, in front of the others; press Elise and her own list drops down under
 * the eye. Above her sits the Normal Checklist, a wider card for everyday
 * to-dos. The lists are entirely the owner's: add, tick, rename, remove,
 * reorder.
 *
 * Cards stand in columns beside her. Drag one to move it; drop it on another
 * and the two become a group. Where things stand is worked out in arrange.ts.
 * Below them, the products (ProductShelf.tsx).
 */

const EASE = [0.22, 1, 0.36, 1] as const;
const MOVE = { duration: 0.5, ease: EASE };
const OPEN_W = 380;
const HEAD_H = 50;
/** The Normal Checklist is wider than a project card, closed and open. */
const NORMAL_W = 250;
const NORMAL_OPEN_W = 480;
const NORMAL_COLOR = "#e2d4ff";
const MAX_PROJECTS = 24;
const MAX_GROUPS = 8;
export const PROJECT_COLORS = ["#b44cff", "#ff4f6d", "#22b8cf", "#f2a93b", "#4cd6a0", "#5b6cff", "#ff4f8b", "#c9c6d8"];

const STATUS: Record<ProjectStatus, string> = { for_now: "Finished for now", done: "Fully finished" };

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

interface Props {
  onClose: () => void;
  onError: (msg: string) => void;
}

/** A wire from Elise's eye to a project or a group. */
interface Wire {
  id: string;
  color: string;
  d: string;
  /** The same wire collapsed into the eye: where cards fly out from. */
  d0: string;
}

/** About how tall a list is: long tasks wrap in an open card. */
const listHeight = (tasks: ProjectTask[]) => (tasks.length === 0 ? 42 : tasks.reduce((n, t) => n + 36 + (Math.ceil(t.text.length / 42) - 1) * 18, 0));

export default function ProjectsView({ onClose, onError }: Props) {
  const boxRef = useRef<HTMLDivElement>(null);
  const nihil = useNihil();
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [board, setBoard] = useState<ProjectsBoard | null>(null);
  const boardRef = useRef(board);
  boardRef.current = board;
  /** What is open: a project's or product's id, ELISE_LIST, NORMAL_LIST, or nothing. */
  const [open, setOpen] = useState<string | null>(null);
  const [hover, setHover] = useState<string | null>(null);
  const [adding, setAdding] = useState<"project" | "group" | null>(null);
  /** A group just made, whose name is waiting to be typed. */
  const [naming, setNaming] = useState<string | null>(null);
  /** What is being dragged, and what letting go would do. */
  const [drag, setDrag] = useState<Dragged | null>(null);
  const [target, setTarget] = useState<Target | null>(null);
  const [scroll, setScroll] = useState<number[]>([0, 0, 0, 0]);
  const ghostX = useMotionValue(0);
  const ghostY = useMotionValue(0);
  const cancelDrag = useRef<(() => void) | null>(null);
  /** A drag ends with a click on the card; that one must not open it. */
  const dragged = useRef(false);
  const [newName, setNewName] = useState("");
  const [eyeState, setEyeState] = useState<EyeState>("appearing");
  /** After the entrance, moves stop being staggered. */
  const [entered, setEntered] = useState(false);

  const reload = useCallback(() => {
    api
      .projectsGet()
      .then(setBoard)
      .catch((e) => onError(String(e)));
  }, [onError]);
  useEffect(reload, [reload]);
  // Ticked or added on the phone.
  useEffect(() => on("projects-changed", reload), [reload]);

  /** Optimistic: the screen changes at once; on failure, say so and reload the truth. */
  const run = useCallback(
    (p: Promise<unknown>) => {
      p.catch((e) => {
        onError(String(e));
        reload();
      });
    },
    [onError, reload],
  );

  useEffect(() => {
    const t1 = setTimeout(() => setEyeState("idle"), 900);
    const t2 = setTimeout(() => setEntered(true), 1500);
    return () => {
      clearTimeout(t1);
      clearTimeout(t2);
    };
  }, []);

  useEffect(() => {
    const el = boxRef.current!;
    const measure = () => setSize({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (cancelDrag.current) cancelDrag.current();
      else if (adding) setAdding(null);
      else if (open) setOpen(null);
      else onClose();
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [adding, open, onClose]);

  // ----- editing -----
  const setTasks = useCallback((listId: string, fn: (t: ProjectTask[]) => ProjectTask[]) => {
    setBoard(
      (b) =>
        b &&
        (listId === ELISE_LIST
          ? { ...b, elise: fn(b.elise) }
          : listId === NORMAL_LIST
            ? { ...b, normal: fn(b.normal) }
            : { ...b, projects: b.projects.map((p) => (p.id === listId ? { ...p, tasks: fn(p.tasks) } : p)) }),
    );
  }, []);

  const actionsFor = useCallback(
    (listId: string): TaskActions => ({
      add: (text) =>
        run(api.taskAdd(listId, text).then((t) => setTasks(listId, (ts) => [...ts, t]))),
      toggle: (id, done) => {
        setTasks(listId, (ts) => ts.map((t) => (t.id === id ? { ...t, done } : t)));
        run(api.taskSetDone(id, done));
      },
      rename: (id, text) => {
        setTasks(listId, (ts) => ts.map((t) => (t.id === id ? { ...t, text } : t)));
        run(api.taskSetText(id, text));
      },
      remove: (id) => {
        setTasks(listId, (ts) => ts.filter((t) => t.id !== id));
        run(api.taskRemove(id));
      },
      reorder: (tasks, commit) => {
        setTasks(listId, () => tasks);
        if (commit) run(api.tasksReorder(listId, tasks.map((t) => t.id)));
      },
      clearDone: () => {
        setTasks(listId, (ts) => ts.filter((t) => !t.done));
        run(api.tasksClearDone(listId));
      },
    }),
    [run, setTasks],
  );

  const addProject = () => {
    const name = newName.trim();
    if (!name) return;
    setNewName("");
    setAdding(null);
    if (adding === "group") {
      const color = PROJECT_COLORS[(board?.groups.length ?? 0) % PROJECT_COLORS.length];
      run(api.projectGroupAdd(name, color).then((g) => setBoard((b) => b && { ...b, groups: [...b.groups, g] })));
      return;
    }
    run(
      api.projectAdd(name).then((p) => {
        setBoard((b) => b && { ...b, projects: [...b.projects, p] });
        setOpen(p.id);
      }),
    );
  };

  const updateProject = (p: Project, patch: Partial<Pick<Project, "name" | "color">>) => {
    const next = { ...p, ...patch };
    setBoard((b) => b && { ...b, projects: b.projects.map((x) => (x.id === p.id ? next : x)) });
    run(api.projectUpdate(p.id, next.name, next.color));
  };

  const setStatus = (p: Project, status: ProjectStatus | null) => {
    setBoard((b) => b && { ...b, projects: b.projects.map((x) => (x.id === p.id ? { ...x, status } : x)) });
    run(api.projectSetStatus(p.id, status));
  };

  const removeProject = (p: Project) => {
    setOpen(null);
    setBoard((b) => b && { ...b, projects: b.projects.filter((x) => x.id !== p.id) });
    run(api.projectRemove(p.id));
  };

  // ----- products -----
  const productActions = useMemo<ProductActions>(() => {
    const change = (id: string, patch: Partial<Product>) => setBoard((b) => b && { ...b, products: b.products.map((p) => (p.id === id ? { ...p, ...patch } : p)) });
    return {
      add: (name) =>
        run(
          api.productAdd(name).then((p) => {
            setBoard((b) => b && { ...b, products: [...b.products, p] });
            setOpen(p.id);
          }),
        ),
      update: (id, patch) => {
        const p = boardRef.current?.products.find((x) => x.id === id);
        if (!p) return;
        const next = { ...p, ...patch };
        change(id, patch);
        run(api.productUpdate(id, next.name, next.status));
      },
      setNote: (id, note) => {
        change(id, { note });
        run(api.productSetNote(id, note));
      },
      remove: (id) => {
        setOpen(null);
        setBoard((b) => b && { ...b, products: b.products.filter((p) => p.id !== id) });
        run(api.productRemove(id));
      },
      reorder: (ids, commit) => {
        setBoard((b) => b && { ...b, products: ids.flatMap((id) => b.products.find((p) => p.id === id) ?? []) });
        if (commit) run(api.productsReorder(ids));
      },
    };
  }, [run]);

  // ----- groups -----
  const updateGroup = (g: ProjectGroup, patch: Partial<Pick<ProjectGroup, "name" | "color" | "folded">>) => {
    const next = { ...g, ...patch };
    if (patch.folded && board?.projects.some((p) => p.id === open && p.groupId === g.id)) setOpen(null);
    setBoard((b) => b && { ...b, groups: b.groups.map((x) => (x.id === g.id ? next : x)) });
    run(api.projectGroupUpdate(g.id, next.name, next.color, next.folded));
  };

  /** Take a group apart. Its projects stay, in its place. */
  const ungroup = (g: ProjectGroup) => {
    if (!board) return;
    const cols = dissolve(columnsOf(board), g.id);
    setBoard(withColumns({ ...board, groups: board.groups.filter((x) => x.id !== g.id) }, cols));
    run(api.projectGroupRemove(g.id).then(() => api.projectsArrange(cols)));
  };

  const letGo = (what: Dragged, to: Target) => {
    if (!board) return;
    const cols = columnsOf(board);
    if (to.kind !== "merge") {
      const next = drop(cols, what, to);
      setBoard(withColumns(board, next));
      run(api.projectsArrange(next));
      return;
    }
    if (board.groups.length >= MAX_GROUPS) {
      onError(`At most ${MAX_GROUPS} groups.`);
      return;
    }
    const color = board.projects.find((p) => p.id === to.project)?.color ?? PROJECT_COLORS[0];
    run(
      api.projectGroupAdd("New group", color).then((g) => {
        const next = drop(cols, what, to, g.id);
        setBoard((b) => b && withColumns({ ...b, groups: [...b.groups, g] }, next));
        setNaming(g.id);
        return api.projectsArrange(next);
      }),
    );
  };
  const named = useCallback(() => setNaming(null), []);

  // ----- layout -----
  const { w, h } = size;
  const eliseOpen = open === ELISE_LIST;
  const eyeW = clamp(w * 0.1, 96, 132);
  const eyeH = eyeW * ASPECT;
  const restY = h / 2 - 6;
  const eye = { x: w / 2, y: eliseOpen ? Math.max(eyeH / 2 + 70, h * 0.19) : restY };
  const listMax = clamp(h - 262, 120, 460);
  const eliseListMax = clamp(h - (eye.y + eyeH / 2 + 62) - 150, 100, 320);
  // The Normal Checklist sits above her; open, it moves to the top and its list drops down over the middle.
  const normalOpen = open === NORMAL_LIST;
  const normal = { x: w / 2, y: normalOpen ? HEAD_H / 2 + 26 : Math.max(HEAD_H / 2 + 26, restY - eyeH / 2 - 62) };
  const normalListMax = clamp(h - (normal.y + HEAD_H / 2) - 150, 140, 420);
  const normalWire = (() => {
    const r = (v: number) => Math.round(v * 10) / 10;
    const sy = eye.y - eyeH * 0.42;
    const ty = normal.y + HEAD_H / 2;
    return `M ${r(eye.x)} ${r(sy)} C ${r(eye.x)} ${r(sy - (sy - ty) * 0.5)}, ${r(normal.x)} ${r(ty + (sy - ty) * 0.5)}, ${r(normal.x)} ${r(ty)}`;
  })();

  const folded = useMemo(() => new Set((board?.groups ?? []).filter((g) => g.folded).map((g) => g.id)), [board?.groups]);
  const layout = useMemo(
    () => layoutOf(board ? columnsOf(board) : [[], [], [], []], folded, w, h, restY, NORMAL_W, scroll),
    [board, folded, w, h, restY, scroll],
  );
  const boxOf = useMemo(() => new Map(layout.boxes.map((b) => [b.id, b])), [layout]);

  /** Where a card stands; an open one widens and grows downward, and all of it stays on screen. */
  const placeOf = (b: Box, tasks: ProjectTask[]) => {
    if (open !== b.id) return { x: b.x, y: b.y, w: b.w };
    const panelH = layout.head + 196 + Math.min(listMax, listHeight(tasks));
    return {
      x: b.right ? Math.min(b.x, w - 18 - OPEN_W) : Math.max(b.x + b.w - OPEN_W, 18),
      y: Math.max(16, Math.min(b.y, h - 14 - panelH)),
      w: OPEN_W,
    };
  };

  const wires = useMemo<Wire[]>(() => {
    if (!board) return [];
    const r = (v: number) => Math.round(v * 10) / 10;
    return layout.boxes
      .filter((b) => !b.inGroup)
      .map((b) => {
        const side = b.right ? 1 : -1;
        const x = b.right ? b.x : b.x + b.w;
        const y = b.y + (b.kind === "group" ? GROUP_HEAD : layout.head) / 2;
        const sx = eye.x + side * eyeW * 0.47;
        const sy = eye.y;
        const dx = x - sx;
        const it = b.kind === "group" ? board.groups.find((g) => g.id === b.id) : board.projects.find((p) => p.id === b.id);
        return {
          id: b.id,
          color: it?.color ?? NORMAL_COLOR,
          d: `M ${r(sx)} ${r(sy)} C ${r(sx + dx * 0.5)} ${r(sy)}, ${r(x - dx * 0.5)} ${r(y)}, ${r(x)} ${r(y)}`,
          d0: `M ${r(sx)} ${r(sy)} C ${r(sx)} ${r(sy)}, ${r(sx)} ${r(sy)}, ${r(sx)} ${r(sy)}`,
        };
      });
  }, [board, layout, eye.x, eye.y, eyeW]);
  /** The wire that lights up for a project: its own, or its group's. */
  const wireOf = (id: string | null) => (id && boxOf.get(id)?.inGroup) || id;
  const lit = [wireOf(open), wireOf(hover)];

  // ----- dragging -----
  // The pointer handlers outlive a render, so they read what is current from here.
  const live = useRef({ layout, w, restY, letGo });
  live.current = { layout, w, restY, letGo };

  const grab = (e: ReactPointerEvent, what: Dragged) => {
    if (e.button !== 0 || open) return;
    const start = { x: e.clientX, y: e.clientY };
    let moving = false;
    let to: Target | null = null;
    const move = (ev: PointerEvent) => {
      if (!moving) {
        if (Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < 6) return;
        moving = true;
        setHover(null);
        setDrag(what);
      }
      const at = boxRef.current!.getBoundingClientRect();
      const x = ev.clientX - at.left;
      const y = ev.clientY - at.top;
      ghostX.set(x);
      ghostY.set(y);
      const now = targetAt(live.current.layout, what, x, y, live.current.w, live.current.restY);
      if (!sameTarget(now, to)) setTarget(now);
      to = now;
    };
    const end = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", end);
      window.removeEventListener("blur", end);
      cancelDrag.current = null;
      if (!moving) return;
      dragged.current = true;
      setTimeout(() => (dragged.current = false), 0);
      setDrag(null);
      setTarget(null);
    };
    const up = () => {
      const drop = moving ? to : null;
      end();
      if (drop) live.current.letGo(what, drop);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", end);
    window.addEventListener("blur", end);
    cancelDrag.current = end;
  };
  useEffect(() => () => cancelDrag.current?.(), []);
  const press = (fn: () => void) => () => {
    if (!dragged.current) fn();
  };

  /** A column too long for the window scrolls under the wheel. */
  const wheel = (e: React.WheelEvent) => {
    if (open) return;
    const c = columnAt(layout, e.clientX - boxRef.current!.getBoundingClientRect().left);
    if (c.over <= 0) return;
    setScroll((s) => s.map((v, i) => (i === c.home ? clamp(Math.min(v, c.over) + e.deltaY, 0, c.over) : v)));
  };

  const dragName = drag && (drag.kind === "group" ? board?.groups.find((g) => g.id === drag.id) : board?.projects.find((p) => p.id === drag.id));
  /** Cards of a dragged group are lifted with it. */
  const lifted = (id: string, inGroup: string | null) => drag !== null && (drag.id === id || drag.id === inGroup);

  const delay = (i: number) => (entered ? 0 : 0.35 + i * 0.05);
  const openTasks = board ? board.elise.filter((t) => !t.done).length + board.normal.filter((t) => !t.done).length + board.projects.reduce((n, p) => n + p.tasks.filter((t) => !t.done).length, 0) : 0;
  const eliseDone = board?.elise.filter((t) => t.done).length ?? 0;

  return (
    <motion.div className="projects" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.35 }}>
      <Starfield />

      <div className="projects__hud">
        <button className="btn ghost projects__back" onClick={onClose} title="Back to the calendar (Esc)">
          ‹ Calendar
        </button>
        <div className="projects__title">
          <h2>Projects</h2>
          {board && (
            <span>
              {board.projects.length} {board.projects.length === 1 ? "project" : "projects"}
              {board.groups.length > 0 && ` · ${board.groups.length} ${board.groups.length === 1 ? "group" : "groups"}`} · {openTasks} open {openTasks === 1 ? "task" : "tasks"}
            </span>
          )}
        </div>
        <div className="projects__new">
          <AnimatePresence mode="wait" initial={false}>
            {adding ? (
              <motion.div key="in" className="projects__new-form" initial={{ opacity: 0, x: 14 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 14 }} transition={{ duration: 0.18 }}>
                <input
                  className="input"
                  autoFocus
                  placeholder={adding === "group" ? "Group name" : "Project name"}
                  value={newName}
                  maxLength={40}
                  onChange={(e) => setNewName(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && addProject()}
                />
                <button className="btn primary" onClick={addProject} disabled={!newName.trim()}>
                  Add
                </button>
                <button className="btn ghost icon" onClick={() => setAdding(null)} title="Cancel">
                  ✕
                </button>
              </motion.div>
            ) : (
              <motion.div key="btn" className="projects__new-form" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.12 }}>
                <button
                  className="btn ghost"
                  onClick={() => setAdding("group")}
                  disabled={!board || board.groups.length >= MAX_GROUPS}
                  title={board && board.groups.length >= MAX_GROUPS ? `At most ${MAX_GROUPS} groups` : "Add an empty group (or drop one project on another)"}
                >
                  + Group
                </button>
                <button
                  className="btn"
                  onClick={() => setAdding("project")}
                  disabled={!board || board.projects.length >= MAX_PROJECTS}
                  title={board && board.projects.length >= MAX_PROJECTS ? `At most ${MAX_PROJECTS} projects` : "Add a project"}
                >
                  + Project
                </button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      <div className={`projects__space ${drag ? "dragging" : ""}`} ref={boxRef} onWheel={wheel} onMouseDown={(e) => e.target === e.currentTarget && setOpen(null)}>
        {w > 0 && board && (
          <>
            <svg className="projects__links" width={w} height={h} aria-hidden>
              {/* the Normal Checklist's wire, straight up from her eye */}
              <g style={{ color: tint(NORMAL_COLOR) }}>
                <motion.path
                  fill="none"
                  stroke="currentColor"
                  strokeLinecap="round"
                  initial={{ d: normalWire, opacity: 0 }}
                  animate={{ d: normalWire, opacity: eliseOpen || normalOpen ? 0 : open ? 0.12 : hover === NORMAL_LIST ? 0.95 : 0.34, strokeWidth: hover === NORMAL_LIST ? 1.7 : 1 }}
                  transition={{ ...MOVE, delay: delay(0) }}
                />
              </g>
              {wires.map((s, i) => {
                const active = lit.includes(s.id);
                return (
                  <g key={s.id} style={{ color: tint(s.color) }}>
                    <motion.path
                      fill="none"
                      stroke="currentColor"
                      strokeLinecap="round"
                      initial={{ d: s.d0, opacity: 0 }}
                      animate={{ d: s.d, opacity: lifted(s.id, null) ? 0.08 : active ? 0.95 : open ? 0.12 : 0.34, strokeWidth: active ? 1.7 : 1 }}
                      transition={{ ...MOVE, delay: delay(i) }}
                    />
                    {active && !open && <motion.path className="projects__flow" fill="none" stroke="#fff" strokeLinecap="round" initial={{ d: s.d, opacity: 0 }} animate={{ d: s.d, opacity: 0.8 }} transition={MOVE} />}
                  </g>
                );
              })}
            </svg>

            {/* Elise, in the middle */}
            <motion.div
              className={`pelise ${eliseOpen ? "open" : ""}`}
              style={{ zIndex: eliseOpen ? 30 : 12 }}
              initial={{ x: eye.x, y: eye.y, opacity: 0 }}
              animate={{ x: eye.x, y: eye.y, opacity: open && !eliseOpen ? 0.5 : 1 }}
              transition={MOVE}
            >
              {nihil && (
                <svg className="pelise__rune" width={eyeW * 2.5} height={eyeW * 2.5} viewBox="-125 -125 250 250" style={{ marginLeft: -eyeW * 1.25, marginTop: -eyeW * 1.25 }} aria-hidden>
                  <circle r="120" />
                  <circle r="108" strokeDasharray="2 6" />
                  <polygon points="0,-108 93.5,54 -93.5,54" />
                  <polygon points="0,108 93.5,-54 -93.5,-54" />
                </svg>
              )}
              <div className="pelise__eye" style={{ width: eyeW, height: eyeH, marginLeft: -eyeW / 2, marginTop: -eyeH / 2 }}>
                <Eye state={eyeState} size={eyeW} onClick={() => setOpen(eliseOpen ? null : ELISE_LIST)} title="Elise's own list" />
              </div>
              <button className="pelise__label" style={{ top: eyeH / 2 + 16 }} onClick={() => setOpen(eliseOpen ? null : ELISE_LIST)}>
                <b>Elise</b>
                <span>{board.elise.length === 0 ? "her own list" : `${eliseDone}/${board.elise.length}`}</span>
              </button>
              <AnimatePresence>
                {eliseOpen && (
                  <motion.div
                    className="pelise__panel"
                    style={{ top: eyeH / 2 + 58 }}
                    initial={{ opacity: 0, y: -14, scale: 0.96 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={{ opacity: 0, y: -10, scale: 0.97, transition: { duration: 0.18 } }}
                    transition={{ ...MOVE, delay: 0.12 }}
                  >
                    <TaskList tasks={board.elise} actions={actionsFor(ELISE_LIST)} maxHeight={eliseListMax} placeholder="Add a task for yourself…" autoFocus />
                  </motion.div>
                )}
              </AnimatePresence>
            </motion.div>

            {/* the Normal Checklist, above her */}
            <NormalCard
              pos={normal}
              from={eye}
              tasks={board.normal}
              isOpen={normalOpen}
              hidden={eliseOpen}
              dim={open !== null && !normalOpen}
              delay={delay(0)}
              listMax={normalListMax}
              actions={actionsFor(NORMAL_LIST)}
              onToggle={() => setOpen(normalOpen ? null : NORMAL_LIST)}
              onHover={(on) => setHover(on ? NORMAL_LIST : (cur) => (cur === NORMAL_LIST ? null : cur))}
            />

            {/* the groups' frames, behind their projects */}
            <AnimatePresence>
              {board.groups.map((g, i) => {
                const box = boxOf.get(g.id);
                if (!box) return null;
                const mine = board.projects.filter((p) => p.groupId === g.id);
                const tasks = mine.flatMap((p) => p.tasks);
                return (
                  <GroupFrame
                    key={g.id}
                    group={g}
                    box={box}
                    from={eye}
                    count={mine.length}
                    done={tasks.filter((t) => t.done).length}
                    total={tasks.length}
                    dim={open !== null}
                    lifted={lifted(g.id, null)}
                    aimed={target?.kind === "group" && target.group === g.id}
                    delay={delay(i)}
                    naming={naming === g.id}
                    onNamed={named}
                    onGrab={(e) => grab(e, { kind: "group", id: g.id })}
                    onFold={press(() => (open ? setOpen(null) : updateGroup(g, { folded: !g.folded })))}
                    onRename={(name) => updateGroup(g, { name })}
                    onColor={() => updateGroup(g, { color: PROJECT_COLORS[(PROJECT_COLORS.indexOf(g.color) + 1) % PROJECT_COLORS.length] })}
                    onUngroup={() => ungroup(g)}
                  />
                );
              })}
            </AnimatePresence>

            {/* the projects around her */}
            <AnimatePresence>
              {board.projects.map((p, i) => {
                const box = boxOf.get(p.id);
                if (!box) return null; // inside a folded group
                const inside = target?.kind === "group" && target.before === p.id;
                return (
                  <ProjectCard
                    key={p.id}
                    project={p}
                    box={box}
                    place={placeOf(box, p.tasks)}
                    head={layout.head}
                    from={eye}
                    isOpen={open === p.id}
                    dim={open !== null && open !== p.id}
                    lifted={lifted(p.id, box.inGroup)}
                    aimed={target?.kind === "merge" && target.project === p.id ? "merge" : inside ? "before" : null}
                    delay={delay(i)}
                    listMax={listMax}
                    actions={actionsFor(p.id)}
                    onGrab={(e) => grab(e, { kind: "project", id: p.id })}
                    onToggle={press(() => setOpen(open === p.id ? null : p.id))}
                    onHover={(on) => !drag && setHover(on ? p.id : (cur) => (cur === p.id ? null : cur))}
                    onUpdate={(patch) => updateProject(p, patch)}
                    onStatus={(st) => setStatus(p, st)}
                    onRemove={() => removeProject(p)}
                  />
                );
              })}
            </AnimatePresence>

            {/* while dragging: where it would land, and the card under the pointer */}
            {target?.kind === "column" && <div className="pdrop" style={{ left: target.x, top: target.y, width: target.w }} />}
            {drag && dragName && (
              <motion.div className="pghost" style={{ x: ghostX, y: ghostY, ["--accent" as string]: tint(dragName.color) }}>
                <div style={{ width: layout.cardW }}>
                  <i />
                  <span>{dragName.name}</span>
                </div>
              </motion.div>
            )}

            {board.projects.length === 0 && (
              <motion.p className="projects__empty" initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={{ delay: 0.9 }}>
                No projects yet. Add your first one with <b>+ Project</b>.
              </motion.p>
            )}
          </>
        )}
      </div>

      {board && (
        <ProductShelf
          products={board.products}
          actions={productActions}
          openId={board.products.some((p) => p.id === open) ? open : null}
          dim={open !== null && !board.products.some((p) => p.id === open)}
          onOpen={setOpen}
        />
      )}

      <div className="projects__hint">{drag ? (target?.kind === "merge" ? "Let go to group these two" : target?.kind === "group" ? "Let go to put it in this group" : "Drop it beside a card to move it, or on a card to group them · Esc cancels") : open ? "Esc closes it" : "Press a card to open its list · drag it to move it · drop it on another to group them"}</div>
    </motion.div>
  );
}

interface NormalProps {
  pos: { x: number; y: number };
  from: { x: number; y: number };
  tasks: ProjectTask[];
  isOpen: boolean;
  /** While Elise's own list is open she moves up into this card's place. */
  hidden: boolean;
  dim: boolean;
  delay: number;
  listMax: number;
  actions: TaskActions;
  onToggle: () => void;
  onHover: (on: boolean) => void;
}

/** The Normal Checklist: everyday to-dos, a wide card above Elise. Not a project: no colour, rename, tags or delete. */
function NormalCard({ pos, from, tasks, isOpen, hidden, dim, delay, listMax, actions, onToggle, onHover }: NormalProps) {
  const done = tasks.filter((t) => t.done).length;
  const total = tasks.length;
  return (
    <motion.div
      className={`pcard-anchor center pnormal ${isOpen ? "open" : ""}`}
      style={{ zIndex: isOpen ? 30 : 11, pointerEvents: hidden ? "none" : undefined, ["--accent" as string]: tint(NORMAL_COLOR), ["--head" as string]: `${HEAD_H}px` }}
      initial={{ x: from.x, y: from.y, opacity: 0, scale: 0.5 }}
      animate={{ x: pos.x, y: pos.y, opacity: hidden ? 0 : dim ? 0.3 : 1, scale: 1 }}
      transition={{ ...MOVE, delay }}
    >
      <motion.div
        className="pcard"
        initial={false}
        animate={{ width: isOpen ? NORMAL_OPEN_W : NORMAL_W }}
        transition={MOVE}
        onMouseEnter={() => onHover(true)}
        onMouseLeave={() => onHover(false)}
      >
        <span className="pcard__node" />
        <div className="pcard__head" onClick={onToggle} role="button" title={isOpen ? "Close" : "Open the Normal Checklist"}>
          <span className="pcard__name">
            Normal Checklist
            <small>everyday to-dos</small>
          </span>
          <span className="pcard__count">{total === 0 ? "—" : `${done}/${total}`}</span>
          <span className="pcard__bar">
            <motion.i initial={false} animate={{ width: total ? `${(done / total) * 100}%` : "0%" }} transition={MOVE} />
          </span>
        </div>
        <AnimatePresence initial={false}>
          {isOpen && (
            <motion.div
              className="pcard__body"
              initial={{ height: 0, opacity: 0 }}
              animate={{ height: "auto", opacity: 1 }}
              exit={{ height: 0, opacity: 0, transition: { duration: 0.28, ease: EASE } }}
              transition={MOVE}
            >
              <div className="pcard__inner">
                <TaskList tasks={tasks} actions={actions} maxHeight={listMax} placeholder="Add something to do…" autoFocus />
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </motion.div>
    </motion.div>
  );
}

interface CardProps {
  project: Project;
  box: Box;
  place: { x: number; y: number; w: number };
  /** The height of a closed card. */
  head: number;
  from: { x: number; y: number };
  isOpen: boolean;
  dim: boolean;
  delay: number;
  listMax: number;
  actions: TaskActions;
  onToggle: () => void;
  onHover: (on: boolean) => void;
  onUpdate: (patch: Partial<Pick<Project, "name" | "color">>) => void;
  onStatus: (status: ProjectStatus | null) => void;
  onRemove: () => void;
  onGrab: (e: ReactPointerEvent) => void;
  /** Being dragged right now. */
  lifted: boolean;
  /** Letting go now would group with this card, or land before it in its group. */
  aimed: "merge" | "before" | null;
}

function ProjectCard({ project: p, box, place, head, from, isOpen, dim, lifted, aimed, delay, listMax, actions, onGrab, onToggle, onHover, onUpdate, onStatus, onRemove }: CardProps) {
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(p.name);
  const [confirm, setConfirm] = useState(false);
  const done = p.tasks.filter((t) => t.done).length;
  const total = p.tasks.length;

  useEffect(() => {
    if (!isOpen) {
      setRenaming(false);
      setConfirm(false);
    }
  }, [isOpen]);

  useEffect(() => {
    if (!confirm) return;
    const t = setTimeout(() => setConfirm(false), 3000);
    return () => clearTimeout(t);
  }, [confirm]);

  const commitName = () => {
    const n = name.trim();
    setRenaming(false);
    if (n && n !== p.name) onUpdate({ name: n });
    else setName(p.name);
  };

  return (
    <motion.div
      className={`pcard-anchor ${box.right ? "right" : "left"} ${isOpen ? "open" : ""} ${box.inGroup ? "grouped" : ""} ${aimed ? `aimed-${aimed}` : ""} ${p.status ? `is-${p.status}` : ""}`}
      style={{ zIndex: isOpen ? 30 : 10, ["--accent" as string]: tint(p.color), ["--head" as string]: `${head}px` }}
      initial={{ x: from.x, y: from.y, opacity: 0, scale: 0.5 }}
      animate={{ x: place.x, y: place.y, opacity: lifted ? 0.25 : dim ? 0.3 : 1, scale: 1 }}
      exit={{ x: from.x, y: from.y, opacity: 0, scale: 0.5, transition: { duration: 0.3 } }}
      transition={{ ...MOVE, delay }}
    >
      <motion.div
        className="pcard"
        initial={false}
        animate={{ width: place.w }}
        transition={MOVE}
        onMouseEnter={() => onHover(true)}
        onMouseLeave={() => onHover(false)}
      >
        <span className="pcard__node" />
        <AnimatePresence>
          {p.status && (
            <motion.span
              key={p.status}
              className="pcard__tag"
              initial={{ opacity: 0, y: 6, scale: 0.85 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: 6, scale: 0.85, transition: { duration: 0.15 } }}
              transition={{ duration: 0.3, ease: EASE }}
            >
              {p.status === "done" ? "✓ " : ""}
              {STATUS[p.status]}
            </motion.span>
          )}
        </AnimatePresence>
        <div className="pcard__head" onPointerDown={(e) => !renaming && onGrab(e)} onClick={() => !renaming && onToggle()} role="button" title={isOpen ? "Close" : p.name}>
          {renaming ? (
            <input
              className="pcard__rename"
              autoFocus
              value={name}
              maxLength={40}
              onClick={(e) => e.stopPropagation()}
              onChange={(e) => setName(e.target.value)}
              onFocus={(e) => e.target.select()}
              onBlur={commitName}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitName();
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setName(p.name);
                  setRenaming(false);
                }
              }}
            />
          ) : (
            <span className="pcard__name">{p.name}</span>
          )}
          <span className="pcard__count">{total === 0 ? "—" : `${done}/${total}`}</span>
          <span className="pcard__bar">
            <motion.i initial={false} animate={{ width: total ? `${(done / total) * 100}%` : "0%" }} transition={MOVE} />
          </span>
        </div>

        <AnimatePresence initial={false}>
          {isOpen && (
            <motion.div
              className="pcard__body"
              initial={{ height: 0, opacity: 0 }}
              animate={{ height: "auto", opacity: 1 }}
              exit={{ height: 0, opacity: 0, transition: { duration: 0.28, ease: EASE } }}
              transition={MOVE}
            >
              <div className="pcard__inner">
                <div className="pcard__tools">
                  <div className="pcard__swatches">
                    {PROJECT_COLORS.map((c) => (
                      <button key={c} className={c === p.color ? "on" : ""} style={{ background: tint(c) }} onClick={() => onUpdate({ color: c })} title="Card colour" />
                    ))}
                  </div>
                  <button
                    className="pcard__tool"
                    onClick={() => {
                      setName(p.name);
                      setRenaming(true);
                    }}
                  >
                    Rename
                  </button>
                  <button className={`pcard__tool danger ${confirm ? "sure" : ""}`} onClick={() => (confirm ? onRemove() : setConfirm(true))}>
                    {confirm ? "Really delete?" : "Delete"}
                  </button>
                </div>
                <div className="pcard__status">
                  {(Object.keys(STATUS) as ProjectStatus[]).map((st) => (
                    <button
                      key={st}
                      className={`pcard__chip ${st} ${p.status === st ? "on" : ""}`}
                      onClick={() => onStatus(p.status === st ? null : st)}
                      title={p.status === st ? "Remove this tag" : `Tag as: ${STATUS[st]}`}
                    >
                      <i />
                      {STATUS[st]}
                    </button>
                  ))}
                </div>
                <TaskList tasks={p.tasks} actions={actions} maxHeight={listMax} placeholder={`Add a task for ${p.name}…`} autoFocus />
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </motion.div>
    </motion.div>
  );
}
