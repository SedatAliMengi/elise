import { useEffect, useState } from "react";
import { api } from "../lib/api";
import type { PhoneStatus } from "../lib/types";

/** Settings → Phone: let one phone use this Elise (see src-tauri/src/phone.rs). Off by default. */
export default function PhoneSettings() {
  const [s, setS] = useState<PhoneStatus | null>(null);
  const [msg, setMsg] = useState("");
  const waiting = !!s?.code;

  const run = (p: Promise<PhoneStatus>) =>
    p
      .then((next) => {
        setS(next);
        setMsg("");
      })
      .catch((e) => setMsg(String(e)));

  useEffect(() => {
    run(api.phoneStatus());
  }, []);
  // While a code is waiting, notice when the phone has used it.
  useEffect(() => {
    if (!waiting) return;
    const t = window.setInterval(() => run(api.phoneStatus()), 1500);
    return () => clearInterval(t);
  }, [waiting]);

  if (!s) return msg ? <div className="set-msg bad">{msg}</div> : null;
  return (
    <section>
      <h4>Phone</h4>
      <div className="set-row">
        <div>
          <div className="set-row__label">Use Elise on my phone</div>
          <div className="set-row__hint">Your phone opens this Elise. The laptop has to be on and awake</div>
        </div>
        <button className={`switch ${s.enabled ? "on" : ""}`} aria-label="Use Elise on my phone" aria-pressed={s.enabled} onClick={() => run(api.phoneEnable(!s.enabled))} />
      </div>
      {s.enabled && (
        <div className="set-row">
          <div>
            <div className="set-row__label">{waiting ? <>Type this on the phone: {s.code}</> : s.paired ? "A phone is connected" : "No phone connected yet"}</div>
            <div className="set-row__hint">
              {waiting ? "It works once, for five minutes" : s.paired ? "Connecting another phone replaces this one" : `On the phone, open http://localhost:${s.port}`}
            </div>
          </div>
          {s.paired && !waiting && (
            <button className="btn danger" onClick={() => run(api.phoneDisconnect())}>
              Disconnect
            </button>
          )}
          <button className="btn" onClick={() => run(api.phoneCode())}>
            {waiting ? "New code" : "Connect a phone"}
          </button>
        </div>
      )}
      {msg && <div className="set-msg bad">{msg}</div>}
    </section>
  );
}
