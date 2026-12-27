package com.enigma.elise;

import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import java.time.DateTimeException;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.ZoneId;
import java.time.format.DateTimeFormatter;
import java.util.Locale;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Ordinary notifications for the reminders set in Elise. The phone holds the list itself (worked
 * out by the laptop, or by the page while the laptop is away), so they come with no internet, no
 * laptop and the app closed. One alarm at a time: for the next one.
 */
public class Reminders extends BroadcastReceiver {
    private static final String CHANNEL = "reminders";
    /** The phone was off: this long after its time a reminder is still worth showing. */
    private static final long LATE = 12 * 3600_000L;

    /** The alarm; also after a restart, an update of the app, and when the clock is changed. */
    @Override
    public void onReceive(Context c, Intent i) {
        check(c);
        if (!Store.key(c).isEmpty()) SyncJob.schedule(c);
    }

    /** A new list. What was due on the old one is shown first, so an exchange at that second hides nothing. */
    static void set(Context c, String list) {
        synchronized (Store.LOCK) {
            check(c);
            Store.write(c, Store.REMINDERS, list);
            check(c);
        }
    }

    static void check(Context c) {
        synchronized (Store.LOCK) {
            long now = System.currentTimeMillis();
            long shown = Math.min(Store.prefs(c).getLong("shown", now), now);
            long next = Long.MAX_VALUE;
            try {
                String text = Store.read(c, Store.REMINDERS);
                JSONObject all = new JSONObject(text.isEmpty() ? "{\"list\":[]}" : text);
                JSONArray list = all.getJSONArray("list");
                for (int i = 0; i < list.length(); i++) {
                    JSONObject r = list.getJSONObject(i);
                    long at = LocalDateTime.parse(r.getString("fire")).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli();
                    if (at > now) next = Math.min(next, at);
                    else if (at > shown && now - at < LATE) show(c, r, all.optBoolean("h24", true));
                }
            } catch (JSONException | DateTimeException e) {
                // no list to go by; the next exchange brings a new one
            }
            Store.prefs(c).edit().putLong("shown", now).commit();
            alarm(c, next);
        }
    }

    private static void alarm(Context c, long at) {
        AlarmManager am = c.getSystemService(AlarmManager.class);
        PendingIntent me = PendingIntent.getBroadcast(c, 1, new Intent(c, Reminders.class), PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        if (at == Long.MAX_VALUE) am.cancel(me);
        else if (Build.VERSION.SDK_INT < 31 || am.canScheduleExactAlarms()) am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, me);
        else am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, me);
    }

    private static void show(Context c, JSONObject r, boolean h24) throws JSONException {
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Reminders", NotificationManager.IMPORTANCE_HIGH));
        Intent open = new Intent(c, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        String start = r.getString("start");
        Notification n = new Notification.Builder(c, CHANNEL)
                .setSmallIcon(R.drawable.notice)
                .setColor(c.getColor(R.color.iris))
                .setContentTitle(r.getString("title"))
                .setContentText(when(start, r.optBoolean("allDay"), h24) + (r.isNull("location") ? "" : " · " + r.getString("location")))
                .setCategory(Notification.CATEGORY_REMINDER)
                .setAutoCancel(true)
                .setContentIntent(PendingIntent.getActivity(c, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .build();
        // Two reminders for the same event: the later one takes the place of the first.
        nm.notify(r.getString("title") + start, 1, n);
    }

    private static String when(String start, boolean allDay, boolean h24) {
        LocalDateTime t = LocalDateTime.parse(start);
        LocalDate today = LocalDate.now();
        LocalDate d = t.toLocalDate();
        String day = d.equals(today) ? "Today" : d.equals(today.plusDays(1)) ? "Tomorrow" : d.format(DateTimeFormatter.ofPattern("EEEE d MMMM", Locale.ENGLISH));
        return allDay ? day + ", all day" : day + " at " + t.format(DateTimeFormatter.ofPattern(h24 ? "HH:mm" : "h:mm a", Locale.ENGLISH));
    }
}
