import { useState } from "react";
import { WAIT } from "./offline";

export interface Line {
  id: string;
  text: string;
  done: boolean;
}

interface Props {
  tasks: Line[];
  placeholder: string;
  /** Resolves to true once it is saved; only then is the box cleared. */
  onAdd?: (text: string) => Promise<boolean>;
  onTick?: (t: Line) => void;
  onText?: (t: Line, text: string) => void;
  onRemove?: (t: Line) => void;
}

/** A checklist: press the box to tick, press the words to change or delete them. */
export default function Tasks({ tasks, placeholder, onAdd, onTick, onText, onRemove }: Props) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [edit, setEdit] = useState<{ id: string; text: string } | null>(null);

  const add = async () => {
    const t = text.trim();
    if (!t || busy || !onAdd) return;
    setBusy(true);
    if (await onAdd(t)) setText("");
    setBusy(false);
  };
  const save = (t: Line) => {
    const next = edit?.text.trim();
    if (next && next !== t.text) onText?.(t, next);
    setEdit(null);
  };

  return (
    <div className="tasks-p">
      <ul>
        {tasks.map((t) => (
          <li key={t.id} className={t.done ? "done" : ""}>
            <button className="box" role="checkbox" aria-checked={t.done} aria-label={t.text} disabled={!onTick} onClick={() => onTick?.(t)}>
              <i />
            </button>
            {edit?.id === t.id ? (
              <form
                className="line"
                onSubmit={(e) => {
                  e.preventDefault();
                  save(t);
                }}
              >
                {onText ? (
                  <input className="input" autoFocus maxLength={300} aria-label="Change the text" value={edit.text} onChange={(e) => setEdit({ id: t.id, text: e.target.value })} />
                ) : (
                  <span className="line__text">{t.text}</span>
                )}
                {onText && <button className="btn">Save</button>}
                <button
                  type="button"
                  className="btn danger"
                  onClick={() => {
                    setEdit(null);
                    onRemove?.(t);
                  }}
                >
                  Delete
                </button>
              </form>
            ) : (
              <button className="line__text" disabled={!onText && !onRemove} onClick={() => setEdit({ id: t.id, text: t.text })}>
                {t.text}
                {t.id.startsWith(WAIT) && <small>Waiting for your laptop</small>}
              </button>
            )}
          </li>
        ))}
      </ul>
      {onAdd && (
        <form
          className="line"
          onSubmit={(e) => {
            e.preventDefault();
            add();
          }}
        >
          <input className="input" maxLength={300} placeholder={placeholder} aria-label={placeholder} enterKeyHint="done" value={text} onChange={(e) => setText(e.target.value)} />
          <button className="btn" disabled={!text.trim() || busy}>
            Add
          </button>
        </form>
      )}
    </div>
  );
}
