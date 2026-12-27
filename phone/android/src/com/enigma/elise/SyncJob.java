package com.enigma.elise;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;

/**
 * Keeps phone and laptop up to date with the app closed, only while on Wi-Fi: every quarter of an
 * hour or so, and soon after coming home if something is waiting. Android picks the exact moment.
 */
public class SyncJob extends JobService {
    private static final int REGULAR = 1;
    private static final int WAITING = 2;

    static void schedule(Context c) {
        JobScheduler s = c.getSystemService(JobScheduler.class);
        if (s.getPendingJob(REGULAR) == null) s.schedule(job(c, REGULAR).setPeriodic(15 * 60_000L).setPersisted(true).build());
    }

    static void somethingWaits(Context c) {
        JobScheduler s = c.getSystemService(JobScheduler.class);
        if (s.getPendingJob(WAITING) == null)
            s.schedule(job(c, WAITING).setMinimumLatency(60_000).setBackoffCriteria(5 * 60_000L, JobInfo.BACKOFF_POLICY_LINEAR).setPersisted(true).build());
    }

    static void nothingWaits(Context c) {
        c.getSystemService(JobScheduler.class).cancel(WAITING);
    }

    private static JobInfo.Builder job(Context c, int id) {
        NetworkRequest wifi = new NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build();
        return new JobInfo.Builder(id, new ComponentName(c, SyncJob.class)).setRequiredNetwork(wifi);
    }

    @Override
    public boolean onStartJob(JobParameters p) {
        new Thread(() -> {
            int status = Sync.run(this);
            jobFinished(p, p.getJobId() == WAITING && (status == 0 || status == 500));
        }, "elise-sync").start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters p) {
        return p.getJobId() == WAITING; // stopped halfway: again later, nothing is lost
    }
}
