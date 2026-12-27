package com.enigma.elise;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.AtomicFile;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What the phone keeps: the laptop's last state, and the changes it hasn't got yet. */
final class Store {
    /** Held for reading and writing the files, never while talking to the laptop. */
    static final Object LOCK = new Object();
    static final String SNAPSHOT = "snapshot.json";
    static final String QUEUE = "queue.json";
    static final String REMINDERS = "reminders.json";

    /** Goes up with every write, so an open page knows when to read again. */
    private static int stamp = 1;
    /** On their way to the laptop right now: these must not be changed any more. */
    private static final Set<String> sending = new HashSet<>();

    private Store() {}

    static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences("elise", Context.MODE_PRIVATE);
    }

    static String key(Context c) {
        return prefs(c).getString("key", "");
    }

    static int stamp() {
        synchronized (LOCK) {
            return stamp;
        }
    }

    static String read(Context c, String name) {
        synchronized (LOCK) {
            try {
                return new String(new AtomicFile(new File(c.getFilesDir(), name)).readFully(), StandardCharsets.UTF_8);
            } catch (IOException e) {
                return "";
            }
        }
    }

    /** On disk when this returns; a crash halfway leaves the old file. */
    static int write(Context c, String name, String text) {
        synchronized (LOCK) {
            AtomicFile f = new AtomicFile(new File(c.getFilesDir(), name));
            FileOutputStream o = null;
            try {
                o = f.startWrite();
                o.write(text.getBytes(StandardCharsets.UTF_8));
                f.finishWrite(o);
            } catch (IOException e) {
                f.failWrite(o);
                throw new IllegalStateException("The phone is full.", e);
            }
            return ++stamp;
        }
    }

    static JSONArray queue(Context c) {
        try {
            String s = read(c, QUEUE);
            return new JSONArray(s.isEmpty() ? "[]" : s);
        } catch (JSONException e) {
            return new JSONArray();
        }
    }

    static int push(Context c, String op) throws JSONException {
        synchronized (LOCK) {
            return write(c, QUEUE, queue(c).put(new JSONObject(op)).toString());
        }
    }

    /** 0: the old one is on its way, or gone. */
    static int swap(Context c, String old, String op) throws JSONException {
        synchronized (LOCK) {
            JSONArray q = queue(c);
            if (sending.contains(old) || !remove(q, old)) return 0;
            return write(c, QUEUE, q.put(new JSONObject(op)).toString());
        }
    }

    private static boolean remove(JSONArray q, String op) {
        for (int i = 0; i < q.length(); i++) {
            JSONObject o = q.optJSONObject(i);
            if (o == null || !op.equals(o.optString("op"))) continue;
            q.remove(i);
            return true;
        }
        return false;
    }

    /** The oldest changes, as many as fit in one message. */
    static JSONArray take(Context c) {
        synchronized (LOCK) {
            JSONArray q = queue(c);
            JSONArray out = new JSONArray();
            int size = 0;
            for (int i = 0; i < q.length(); i++) {
                JSONObject o = q.optJSONObject(i);
                if (o == null) continue;
                size += o.toString().getBytes(StandardCharsets.UTF_8).length;
                if (out.length() > 0 && size > 400_000) break;
                out.put(o);
                sending.add(o.optString("op"));
            }
            return out;
        }
    }

    static void back() {
        synchronized (LOCK) {
            sending.clear();
        }
    }

    /**
     * The laptop's answer. The state goes first: if the app stops in between, a change is sent
     * again (the laptop knows it) rather than lost. Returns how many changes still wait.
     */
    static int done(Context c, JSONObject r) throws JSONException {
        synchronized (LOCK) {
            JSONObject snap = r.optJSONObject("snapshot");
            if (snap != null) write(c, SNAPSHOT, snap.toString());
            JSONArray q = queue(c);
            JSONArray done = r.getJSONArray("done");
            for (int i = 0; i < done.length(); i++) remove(q, done.getString(i));
            if (done.length() > 0) write(c, QUEUE, q.toString());
            JSONArray notes = r.getJSONArray("notes");
            SharedPreferences.Editor e = prefs(c).edit().putString("rev", r.getString("rev"));
            if (notes.length() > 0) {
                JSONArray all = new JSONArray(notes(c));
                for (int i = 0; i < notes.length(); i++) all.put(notes.getString(i));
                e.putString("notes", all.toString());
                stamp++;
            }
            e.commit();
            if (snap != null && q.length() == 0) Reminders.set(c, snap.getJSONObject("reminders").toString());
            return q.length();
        }
    }

    static String notes(Context c) {
        return prefs(c).getString("notes", "[]");
    }

    /** A new connection, or none: another laptop's state must not stay. What waits does. */
    static void connect(Context c, String key) {
        synchronized (LOCK) {
            prefs(c).edit().putString("key", key).remove("rev").remove("host").commit();
            write(c, SNAPSHOT, "");
            Reminders.set(c, "");
        }
    }
}
