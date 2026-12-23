import type { ProjectEntry, ProjectsBoard } from "../lib/types";

/**
 * Where everything stands around Elise. Pure logic, no drawing.
 *
 * Four columns: 0 far left, 1 left of her, 2 right of her, 3 far right. A
 * column holds projects and groups, top to bottom; a group holds projects.
 * When the window is too narrow for two columns a side, each side's two are
 * shown as one, but every card keeps its own column for when there is room.
 */

export type Columns = ProjectEntry[][];
export const COLS = 4;

/** What is being dragged. */
export interface Dragged {
  kind: "project" | "group";
  id: string;
}

export type Target =
  /** Into a column, before the given entry (or last). */
  | { kind: "column"; col: number; before: string | null; x: number; y: number; w: number }
  /** Into a group, before the given project (or last). */
  | { kind: "group"; group: string; before: string | null }
  /** Onto a loose project: the two become a new group. */
  | { kind: "merge"; project: string };

const weight = (e: ProjectEntry) => (e.group ? e.items.length + 0.8 : 1);

/** The columns as saved; anything never placed goes where there is most room, near her first. */
export function columnsOf(board: Pick<ProjectsBoard, "projects" | "groups">): Columns {
  const known = new Set(board.groups.map((g) => g.id));
  const byPos = [...board.projects].sort((a, b) => a.position - b.position);
  const all = [
    ...board.groups.map((g) => ({
      col: g.col,
      position: g.position,
      entry: { id: g.id, group: true, items: byPos.filter((p) => p.groupId === g.id).map((p) => p.id) },
    })),
    ...byPos
      .filter((p) => !p.groupId || !known.has(p.groupId))
      .map((p) => ({ col: p.col, position: p.position, entry: { id: p.id, group: false, items: [] as string[] } })),
  ].sort((a, b) => a.position - b.position);

  const cols: Columns = Array.from({ length: COLS }, () => []);
  const placed = (c: number | null): c is number => c !== null && c >= 0 && c < COLS;
  for (const it of all) if (placed(it.col)) cols[it.col].push(it.entry);
  for (const it of all) {
    if (placed(it.col)) continue;
    const cost = (c: number) => cols[c].reduce((n, e) => n + weight(e), 0) + (c === 0 || c === 3 ? 2.5 : 0);
    const best = [2, 1, 3, 0].reduce((a, b) => (cost(b) < cost(a) ? b : a));
    cols[best].push(it.entry);
  }
  return cols;
}

/** The board with these columns written into it (the same rule as `projects_arrange` in db.rs). */
export function withColumns(board: ProjectsBoard, cols: Columns): ProjectsBoard {
  const place = new Map<string, { col: number | null; position: number; groupId: string | null }>();
  let position = 0;
  cols.forEach((entries, col) =>
    entries.forEach((e) => {
      place.set(e.id, { col, position: ++position, groupId: null });
      e.items.forEach((id) => place.set(id, { col: null, position: ++position, groupId: e.id }));
    }),
  );
  return {
    ...board,
    projects: board.projects.map((p) => ({ ...p, ...place.get(p.id) })).sort((a, b) => a.position - b.position),
    groups: board.groups.map((g) => {
      const at = place.get(g.id);
      return at ? { ...g, col: at.col, position: at.position } : g;
    }),
  };
}

/** The columns after a drop. `newGroup` is the id of the group a merge creates. */
export function drop(cols: Columns, what: Dragged, target: Target, newGroup?: string): Columns {
  let moving: ProjectEntry = { id: what.id, group: false, items: [] };
  const next = cols.map((c) =>
    c
      .filter((e) => {
        if (e.id !== what.id) return true;
        moving = e;
        return false;
      })
      .map((e) => (e.group ? { ...e, items: e.items.filter((id) => id !== what.id) } : e)),
  );
  const insert = <T,>(list: T[], at: number, v: T) => list.splice(at < 0 ? list.length : at, 0, v);
  if (target.kind === "column") {
    const c = next[target.col];
    insert(c, target.before === null ? -1 : c.findIndex((e) => e.id === target.before), moving);
  } else if (target.kind === "group") {
    const g = next.flat().find((e) => e.group && e.id === target.group);
    if (!g || moving.group) return cols;
    insert(g.items, target.before === null ? -1 : g.items.indexOf(target.before), what.id);
  } else {
    const c = next.find((c) => c.some((e) => e.id === target.project && !e.group));
    if (!c || !newGroup || moving.group) return cols;
    c[c.findIndex((e) => e.id === target.project)] = { id: newGroup, group: true, items: [target.project, what.id] };
  }
  return next;
}

/** Take a group apart: its projects stand where it stood. */
export function dissolve(cols: Columns, group: string): Columns {
  return cols.map((c) => c.flatMap((e) => (e.id === group && e.group ? e.items.map((id) => ({ id, group: false, items: [] })) : [e])));
}

// ---------- layout ----------

export interface Box {
  id: string;
  kind: "project" | "group";
  /** The group a project stands in. */
  inGroup: string | null;
  right: boolean;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** One column as shown (two real ones when the window is narrow). */
interface Shown {
  x: number;
  /** The real column an empty one stands for. */
  home: number;
  entries: { box: Box; col: number; children: Box[] }[];
  /** How far it can be scrolled. */
  over: number;
}

export interface Layout {
  cardW: number;
  head: number;
  shown: Shown[];
  boxes: Box[];
}

export const GROUP_HEAD = 34;
const EDGE = 18;
const COL_GAP = 14;
const MIN_W = 164;

/** Room kept free in the middle, for her and the Normal Checklist: half of its width. */
const middle = (w: number, normalW: number) => normalW / 2 + 30 + Math.max(0, Math.min(90, (w - 1240) * 0.1));

export function layoutOf(cols: Columns, folded: Set<string>, w: number, h: number, midY: number, normalW: number, scroll: number[]): Layout {
  const half = middle(w, normalW);
  const side = w / 2 - half - EDGE;
  const two = side >= 2 * MIN_W + COL_GAP;
  const cardW = Math.floor(two ? Math.min(214, (side - COL_GAP) / 2) : Math.max(MIN_W, Math.min(normalW - 10, side)));
  const near = { l: w / 2 - half - cardW, r: w / 2 + half };
  const plan = two
    ? [
        { x: near.l - COL_GAP - cardW, home: 0, real: [0] },
        { x: near.l, home: 1, real: [1] },
        { x: near.r, home: 2, real: [2] },
        { x: near.r + COL_GAP + cardW, home: 3, real: [3] },
      ]
    : [
        { x: near.l, home: 1, real: [1, 0] },
        { x: near.r, home: 2, real: [2, 3] },
      ];

  const top = 20;
  const room = h - top - 40;
  const sizes = (head: number) => {
    const gap = head > 40 ? 16 : 12;
    const height = (e: ProjectEntry) =>
      !e.group ? head : folded.has(e.id) ? GROUP_HEAD + 6 : e.items.length === 0 ? GROUP_HEAD + 38 : GROUP_HEAD + 8 + e.items.length * head + (e.items.length - 1) * 12 + 8;
    const column = (es: ProjectEntry[]) => es.reduce((n, e) => n + height(e), 0) + Math.max(0, es.length - 1) * gap;
    return { head, gap, height, column };
  };
  const lists = plan.map((p) => p.real.flatMap((col) => cols[col].map((entry) => ({ entry, col }))));
  // Cards get flatter before a column has to scroll.
  let s = sizes(46);
  if (lists.some((l) => s.column(l.map((e) => e.entry)) > room)) s = sizes(38);

  const boxes: Box[] = [];
  const shown = plan.map((p, i): Shown => {
    const total = s.column(lists[i].map((e) => e.entry));
    const over = Math.max(0, total - room);
    const right = p.home >= 2;
    let y = over > 0 ? top - Math.min(over, scroll[p.home] ?? 0) : Math.max(top, Math.min(midY - total / 2, top + room - total));
    const entries = lists[i].map(({ entry, col }) => {
      const box: Box = { id: entry.id, kind: entry.group ? "group" : "project", inGroup: null, right, x: p.x, y, w: cardW, h: s.height(entry) };
      boxes.push(box);
      const children: Box[] = [];
      if (entry.group && !folded.has(entry.id)) {
        entry.items.forEach((id, k) => {
          const c: Box = { id, kind: "project", inGroup: entry.id, right, x: p.x + 8, y: y + GROUP_HEAD + 8 + k * (s.head + 12), w: cardW - 16, h: s.head };
          children.push(c);
          boxes.push(c);
        });
      }
      y += box.h + s.gap;
      return { box, col, children };
    });
    return { x: p.x, home: p.home, entries, over };
  });
  return { cardW, head: s.head, shown, boxes };
}

/** The shown column nearest to x. */
export function columnAt(l: Layout, x: number): Shown {
  return l.shown.reduce((a, b) => (Math.abs(b.x + l.cardW / 2 - x) < Math.abs(a.x + l.cardW / 2 - x) ? b : a));
}

/** What letting go at (x, y) would do; nothing over Elise herself. */
export function targetAt(l: Layout, what: Dragged, x: number, y: number, w: number, midY: number): Target | null {
  if (Math.abs(x - w / 2) < 80) return null;
  const c = columnAt(l, x);
  const others = c.entries.filter((e) => e.box.id !== what.id);
  const mid = (b: Box) => b.y + b.h / 2;
  if (what.kind === "project") {
    for (const { box, children } of others) {
      if (box.kind === "group" && y > box.y + 7 && y < box.y + box.h - 7) {
        return { kind: "group", group: box.id, before: children.find((k) => k.id !== what.id && mid(k) > y)?.id ?? null };
      }
      if (box.kind === "project" && Math.abs(y - mid(box)) < box.h * 0.27) return { kind: "merge", project: box.id };
    }
  }
  const i = others.findIndex((e) => mid(e.box) > y);
  const before = i < 0 ? null : others[i];
  const last = others[others.length - 1];
  const lineY = before ? before.box.y - 7 : last ? last.box.y + last.box.h + 7 : midY;
  return { kind: "column", col: before?.col ?? last?.col ?? c.home, before: before?.box.id ?? null, x: c.x, y: lineY, w: l.cardW };
}

export const sameTarget = (a: Target | null, b: Target | null) => JSON.stringify(a) === JSON.stringify(b);
