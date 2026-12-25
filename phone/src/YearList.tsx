import { useCallback, useEffect, useState } from "react";
import type { ChecklistView } from "../../src/lib/types";
import { api, say } from "./api";
import { useElise } from "./PhoneApp";
import Tasks from "./Tasks";

/** The yearly checklist. This year: everything; past years: tick only; next year waits. */
export default function YearList({ year }: { year: number }) {
  const { rev, refresh, tell } = useElise();
  const [view, setView] = useState<ChecklistView | null>(null);
  const [locked, setLocked] = useState(false);

  const load = useCallback(() => {
    api
      .checklistGet(year)
      .then((v) => {
        setView(v);
        setLocked(false);
      })
      .catch((e) => (say(e) === "future" ? setLocked(true) : tell(e)));
  }, [year, tell]);
  useEffect(load, [load, rev]);

  const run = async (p: Promise<unknown>) => {
    try {
      await p;
      return true;
    } catch (e) {
      tell(e);
      return false;
    } finally {
      refresh();
      load();
    }
  };

  if (locked) return <p className="none">The {year} checklist opens when {year} begins.</p>;
  if (!view || view.year !== year) return null;
  return (
    <details className="card">
      <summary>
        <span>{year} checklist</span>
        <em>
          {view.items.filter((i) => i.done).length}/{view.items.length}
        </em>
      </summary>
      <Tasks
        tasks={view.items}
        placeholder={`Something for ${year}`}
        onAdd={view.canEdit ? (t) => run(api.checklistAdd(year, t)) : undefined}
        onTick={view.canTick ? (t) => run(api.checklistSetDone(t.id, !t.done)) : undefined}
        onRemove={view.canEdit ? (t) => run(api.checklistRemove(t.id)) : undefined}
      />
    </details>
  );
}
