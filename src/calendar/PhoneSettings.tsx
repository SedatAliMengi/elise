import { format, isSameDay } from "date-fns";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { fromNaive } from "../lib/dates";
import type { PhoneStatus } from "../lib/types";

const lastSeen = (s: PhoneStatus) => {
  if (!s.last) return "It hasn’t been here since Elise started";
  const t = fromNaive(s.last);
  const day = isSameDay(t, new Date()) ? "today" : format(t, "d MMMM");
  return `Last updated ${day} at ${format(t, "HH:mm")}, over ${s.way === "wifi" ? "Wi-Fi" : "the cable"}`;
};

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
  // Notice when the phone has used the code, or has been here again.
  useEffect(() => {
    const t = window.setInterval(() => run(api.phoneStatus()), waiting ? 1500 : 5000);
    return () => clearInterval(t);
  }, [waiting]);

  if (!s) return msg ? <div className="set-msg bad">{msg}</div> : null;
  return (
    <section>
      <h4>Phone</h4>
      <div className="set-row">
        <div>
          <div className="set-row__label">Use Elise on my phone</div>
          <div className="set-row__hint">The phone and this Elise update each other when both are on the same Wi-Fi</div>
        </div>
        <button className={`switch ${s.enabled ? "on" : ""}`} aria-label="Use Elise on my phone" aria-pressed={s.enabled} onClick={() => run(api.phoneEnable(!s.enabled))} />
      </div>
      {s.enabled && (
        <div className="set-row">
          <div>
            <div className="set-row__label">{waiting ? <>Type this on the phone: {s.code}</> : s.paired ? "A phone is connected" : "No phone connected yet"}</div>
            <div className="set-row__hint">
              {waiting ? "It works once, for five minutes" : s.paired ? lastSeen(s) : "Plug the phone in and open the Elise app on it"}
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
      {s.enabled && s.trouble && <div className="set-msg bad">{s.trouble}</div>}
      {msg && <div className="set-msg bad">{msg}</div>}
    </section>
  );
}
