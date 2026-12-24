import { motion } from "motion/react";
import { useEffect, useState, type PointerEvent } from "react";
import { tint } from "../lib/mode";
import type { ProjectGroup } from "../lib/types";
import type { Box } from "./arrange";

const MOVE = { duration: 0.5, ease: [0.22, 1, 0.36, 1] as const };

interface Props {
  group: ProjectGroup;
  box: Box;
  from: { x: number; y: number };
  count: number;
  done: number;
  total: number;
  dim: boolean;
  /** Being dragged right now. */
  lifted: boolean;
  /** Letting go now would put the dragged project in here. */
  aimed: boolean;
  delay: number;
  /** Start with the name ready to type (a group just made). */
  naming: boolean;
  onNamed: () => void;
  onGrab: (e: PointerEvent) => void;
  onFold: () => void;
  onRename: (name: string) => void;
  onColor: () => void;
  onUngroup: () => void;
}

/** A named frame behind its projects. The cards themselves are drawn on top of it by the view. */
export default function GroupFrame({ group, box, from, count, done, total, dim, lifted, aimed, delay, naming, onNamed, onGrab, onFold, onRename, onColor, onUngroup }: Props) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(group.name);

  useEffect(() => {
    if (!naming) return;
    setName(group.name);
    setEditing(true);
    onNamed();
  }, [naming, group.name, onNamed]);

  const commit = () => {
    const n = name.trim();
    setEditing(false);
    if (n && n !== group.name) onRename(n);
  };
  const edit = () => {
    setName(group.name);
    setEditing(true);
  };

  return (
    <motion.div
      className={`pgroup ${box.right ? "right" : "left"} ${group.folded ? "folded" : ""} ${aimed ? "aimed" : ""}`}
      style={{ ["--accent" as string]: tint(group.color) }}
      initial={{ x: from.x, y: from.y, width: box.w, height: box.h, opacity: 0, scale: 0.6 }}
      animate={{ x: box.x, y: box.y, width: box.w, height: box.h, opacity: lifted ? 0.25 : dim ? 0.3 : 1, scale: 1 }}
      exit={{ opacity: 0, transition: { duration: 0.2 } }}
      transition={{ ...MOVE, delay }}
    >
      <span className="pcard__node" />
      <div className="pgroup__head" onPointerDown={(e) => !editing && onGrab(e)} onClick={() => !editing && onFold()} title={`${group.name}\n${group.folded ? "Unfold" : "Fold"} (drag to move)`}>
        <button
          className="pgroup__dot"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation();
            onColor();
          }}
          title="Change colour"
          aria-label="Change colour"
        />
        {editing ? (
          <input
            className="pcard__rename"
            autoFocus
            value={name}
            maxLength={40}
            onFocus={(e) => e.target.select()}
            onChange={(e) => setName(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") commit();
              if (e.key === "Escape") {
                e.stopPropagation();
                setEditing(false);
              }
            }}
          />
        ) : (
          <span className={`pgroup__name ${group.name.length > 24 ? "long" : ""}`}>{group.name}</span>
        )}
        {!editing && (
          <span className="pgroup__tools" onPointerDown={(e) => e.stopPropagation()} onClick={(e) => e.stopPropagation()}>
            <button onClick={edit} title="Rename the group">
              Rename
            </button>
            <button onClick={onUngroup} title="Take the group apart. The projects stay.">
              Ungroup
            </button>
          </span>
        )}
        {!editing && <span className="pgroup__count">{group.folded && total > 0 ? `${count} · ${done}/${total}` : count}</span>}
        <span className="pgroup__fold" aria-hidden>
          {group.folded ? "▸" : "▾"}
        </span>
      </div>
      {count === 0 && !group.folded && <p className="pgroup__empty">Drag projects here</p>}
    </motion.div>
  );
}
