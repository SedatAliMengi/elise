import { AnimatePresence } from "motion/react";
import { useRef, useState } from "react";
import EventEditor, { type EditorTarget } from "../../src/calendar/EventEditor";
import ScopeDialog from "../../src/calendar/ScopeDialog";
import { blankEvent, type Occ } from "../../src/calendar/util";
import type { CalEvent, Scope } from "../../src/lib/types";
import { api } from "./api";
import { useBack } from "./back";
import { useElise } from "./PhoneApp";

interface Ask {
  action: "edit" | "delete";
  done: (s: Scope | null) => void;
}

/** The laptop's own event editor, full screen: reminders, repeats, colours and all. */
export function useEditor() {
  const { prefs, refresh, tell } = useElise();
  const [target, setTarget] = useState<EditorTarget | null>(null);
  const [ask, setAsk] = useState<Ask | null>(null);

  // Every opening is a new editor. With one shared key, an event opened while the
  // last editor was still sliding away kept that one's title, times and reminders.
  const opening = useRef(0);
  const show = (t: EditorTarget) => {
    opening.current++;
    setTarget(t);
  };
  const answer = (s: Scope | null) => {
    ask?.done(s);
    setAsk(null);
  };
  useBack(!!target, () => setTarget(null));
  useBack(!!ask, () => answer(null));

  const which = (action: Ask["action"]) => new Promise<Scope | null>((done) => setAsk({ action, done }));

  /** Closes only once Elise has it, so nothing typed is lost if the laptop is away. */
  const change = async (t: EditorTarget, action: Ask["action"], go: (scope: Scope) => Promise<unknown>) => {
    let scope: Scope = "all";
    if (!t.isNew && t.event.recurrence) {
      const s = await which(action);
      if (!s) return;
      scope = s;
    }
    try {
      await go(scope);
      setTarget(null);
      refresh();
    } catch (e) {
      tell(e);
    }
  };

  const open = (o: Occ) =>
    show({
      event: { ...o.event, start: o.start, end: o.event.allDay ? null : o.end },
      occStart: o.event.recurrence ? o.start : null,
      isNew: false,
    });

  const editor = (
    <AnimatePresence>
      {target && (
        <EventEditor
          key={opening.current}
          target={target}
          defaultReminderTime={prefs.defaultReminderTime}
          onClose={() => setTarget(null)}
          onSave={(ev) => change(target, "edit", (scope) => (target.isNew ? api.createEvent(ev) : api.updateEvent(ev.id, ev, target.occStart, scope)))}
          onDelete={() => change(target, "delete", (scope) => api.deleteEvent(target.event.id, target.occStart, scope))}
        />
      )}
      {ask && <ScopeDialog key="scope" action={ask.action} onPick={answer} />}
    </AnimatePresence>
  );

  return {
    open,
    /** A search result: the whole event, or the whole series. */
    openEvent: (event: CalEvent) => show({ event, occStart: null, isNew: false }),
    create: (start: Date) => show({ event: blankEvent(start, prefs.defaultEventMinutes), occStart: null, isNew: true }),
    editor,
  };
}
