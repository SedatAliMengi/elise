package com.enigma.elise;

import android.content.Context;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** One exchange with the laptop, for the open page and for the background job alike. */
final class Sync {
    private static final Object ONE = new Object();

    private Sync() {}

    /** 200: up to date on both sides; 0: laptop out of reach; 401: not connected; 500: Elise couldn't. */
    static int run(Context c) {
        synchronized (ONE) {
            for (int part = 0; part < 50; part++) {
                String key = Store.key(c);
                if (key.isEmpty()) return 401;
                JSONArray ops = Store.take(c);
                try {
                    String rev = Store.read(c, Store.SNAPSHOT).isEmpty() ? null : Store.prefs(c).getString("rev", null);
                    JSONObject ask = new JSONObject().put("rev", rev == null ? JSONObject.NULL : rev).put("ops", ops);
                    Laptop.Answer a = Laptop.sync(c, key, ask.toString());
                    if (a.status == 401) {
                        Store.connect(c, "");
                        return 401;
                    }
                    if (a.status != 200) return 0;
                    JSONObject j = new JSONObject(a.body);
                    if (!j.optBoolean("ok")) return 500;
                    JSONObject r = j.getJSONObject("result");
                    int left = Store.done(c, r);
                    // Its address, so the first time over Wi-Fi needs no searching.
                    String host = r.optString("host", "");
                    if (host.matches("[0-9.]{7,15}")) Store.prefs(c).edit().putString("host", host).apply();
                    if (left == 0) {
                        SyncJob.nothingWaits(c);
                        return 200;
                    }
                    if (r.getJSONArray("done").length() == 0) return 500;
                } catch (JSONException | IllegalStateException e) {
                    return 500; // not Elise's answer, or no room: everything stays as it was
                } finally {
                    Store.back();
                }
            }
            return 200;
        }
    }
}
