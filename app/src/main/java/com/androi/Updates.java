package com.androi;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.util.Log;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Is there a newer Androi? Once a day a notification tells of one; the app asks at its start and from
 * Settings too (update.rs). It asks GitHub's site, as iDroid does: the API answers only 60 requests an
 * hour per address, and phones share addresses.
 */
public final class Updates extends JobService {
    /** The newest release's page; it answers with where that is: .../releases/tag/v0.2. */
    static final String LATEST = "https://github.com/RanPray/Androi/releases/latest";
    private static final String CHANNEL = "updates";
    private static final int ID = 7;

    /** The newest release's version when it is above this app's, else "". */
    static String newer(Context c) throws Exception {
        HttpURLConnection h = (HttpURLConnection) new URL(LATEST).openConnection();
        h.setInstanceFollowRedirects(false);
        h.setConnectTimeout(20000);
        h.setReadTimeout(20000);
        try {
            int code = h.getResponseCode();
            String to = h.getHeaderField("Location"), tag = "/releases/tag/";
            if (code == 404 || to != null && !to.contains(tag)) return ""; // no release yet
            if (to == null) throw new IOException("GitHub answered " + code);
            String v = to.substring(to.indexOf(tag) + tag.length()).replaceFirst("^v", "");
            return Version.above(v, c.getPackageManager().getPackageInfo(c.getPackageName(), 0).versionName) ? v : "";
        } finally {
            h.disconnect();
        }
    }

    static void schedule(Context c) {
        JobScheduler s = c.getSystemService(JobScheduler.class);
        if (s.getPendingJob(ID) != null) return;
        s.schedule(new JobInfo.Builder(ID, new ComponentName(c, Updates.class))
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPeriodic(24 * 3600 * 1000L).setPersisted(true).build());
    }

    @Override
    public boolean onStartJob(JobParameters p) {
        new Thread(() -> {
            try { tell(newer(this)); } catch (Exception e) { Log.i("Androi", "no update check: " + e); }
            jobFinished(p, false);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters p) { return false; }

    /** Each version once. */
    private void tell(String v) {
        SharedPreferences told = getSharedPreferences("updates", MODE_PRIVATE);
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (v.isEmpty() || v.equals(told.getString("told", "")) || !nm.areNotificationsEnabled()) return;
        nm.createNotificationChannel(new NotificationChannel(CHANNEL, "New versions", NotificationManager.IMPORTANCE_DEFAULT));
        PendingIntent open = PendingIntent.getActivity(this, ID, new Intent(Intent.ACTION_VIEW, Uri.parse(LATEST)), PendingIntent.FLAG_IMMUTABLE);
        nm.notify(ID, new Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentTitle("Androi " + v + " is out").setContentText("Tap to download it from GitHub")
            .setContentIntent(open).setAutoCancel(true).build());
        told.edit().putString("told", v).apply();
    }
}
