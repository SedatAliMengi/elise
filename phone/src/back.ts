import { useEffect, useRef } from "react";

/**
 * The phone's Back button closes whatever is open on top (a note, the event
 * editor, a question) instead of leaving Elise.
 */
type Entry = { close: () => void };
const open: Entry[] = [];
let leaving = 0;
let ownPops = 0;

window.addEventListener("popstate", () => {
  if (ownPops) {
    ownPops--;
    return;
  }
  open.pop()?.close();
});

/** While `open`, Back calls `close`. Follows the state, not the fade-out, so it is never late. */
export function useBack(open_: boolean, close: () => void) {
  const ref = useRef(close);
  ref.current = close;
  useEffect(() => {
    if (!open_) return;
    const entry: Entry = { close: () => ref.current() };
    open.push(entry);
    history.pushState({ elise: open.length }, "");
    return () => {
      const i = open.indexOf(entry);
      if (i < 0) return; // Back closed it: its history entry is gone already
      open.splice(i, 1);
      // Closed by a button: take its history entry away too. Several closing together make one step.
      if (!leaving++)
        queueMicrotask(() => {
          ownPops++;
          history.go(-leaving);
          leaving = 0;
        });
    };
  }, [open_]);
}
