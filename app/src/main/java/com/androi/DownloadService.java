package com.androi;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Environment;
import android.os.IBinder;
import android.os.PowerManager;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.file.Files;

/**
 * Downloads the firmware with HTTP ranges into a .part file, so Stop keeps what is downloaded and
 * Play goes on from the same byte. Runs as a foreground service so it keeps going with the app closed;
 * the same notification keeps the app going while it prepares iOS.
 */
public class DownloadService extends Service {
    static final int PENDING = 1, RUNNING = 2, PAUSED = 4, DONE = 8, FAILED = 16;
    private static final String CHANNEL = "download";

    static volatile int status;
    static volatile long done, total;
    private static volatile Thread worker;
    private static PowerManager.WakeLock awake;
    private static DownloadService preparing;

    /** The current firmware's file: Rust writes its build number (firmware.rs); the first one's file has no number. */
    static File target(Context c) {
        String build = "";
        try { build = new String(Files.readAllBytes(new File(c.getFilesDir(), "firmware-current").toPath())).trim(); } catch (IOException e) { /* none chosen yet */ }
        String name = build.isEmpty() || build.equals("22H124") ? "firmware.ipsw" : "firmware-" + build + ".ipsw";
        return new File(c.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), name);
    }
    static File part(Context c) { return new File(target(c) + ".part"); }

    /** "status done total", also when the service is not running (from the files on disk), or null. */
    static String state(Context c) {
        if (worker != null) return status + " " + done + " " + total;
        if (status == FAILED) return FAILED + " " + done + " " + total;
        if (target(c).isFile()) return DONE + " " + target(c).length() + " " + target(c).length();
        File p = part(c);
        return p.isFile() ? PAUSED + " " + p.length() + " " + total : null;
    }

    static void start(Context c, String url, long size) {
        Intent i = new Intent(c, DownloadService.class).putExtra("url", url).putExtra("size", size);
        if (Build.VERSION.SDK_INT >= 26) c.startForegroundService(i); else c.startService(i);
    }

    /** Rust unpacks the firmware itself (ios.rs): on, or over. The processor stays awake with the screen off. */
    static synchronized void preparing(Context c, boolean on) {
        if (awake == null) awake = c.getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "androi:prepare");
        if (on) {
            awake.acquire(3 * 3600_000L);
            start(c, null, 0);
        } else {
            if (awake.isHeld()) awake.release();
            if (preparing != null) preparing.prepared();
        }
    }

    /** Ends the notification once the preparation is over: only after it was shown, or Android ends the app. */
    private void prepared() {
        synchronized (DownloadService.class) {
            preparing = this;
            if (awake != null && awake.isHeld()) return;
            preparing = null;
        }
        stopForeground(true);
        stopSelf();
    }

    /** Stop: the thread ends at its next read and the .part file stays. */
    static void pause() { Thread w = worker; worker = null; if (w != null) w.interrupt(); status = PAUSED; }

    static void cancel(Context c) { pause(); part(c).delete(); target(c).delete(); status = 0; done = 0; }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        String url = intent == null ? null : intent.getStringExtra("url");
        long size = intent == null ? 0 : intent.getLongExtra("size", 0);
        startAsForeground(url == null ? "Preparing iOS" : "Downloading iOS firmware");
        if (url == null) prepared();
        if (url == null || worker != null) return START_NOT_STICKY;
        status = PENDING;
        total = size;
        done = part(this).length();
        Thread t = new Thread(() -> run(url, size), "androi-download");
        worker = t;
        t.start();
        return START_NOT_STICKY;
    }

    private void run(String url, long size) {
        File part = part(this), target = target(this);
        int tries = 0;
        while (worker == Thread.currentThread()) {
            try {
                fetch(url, part, size);
                if (worker != Thread.currentThread()) break;
                if (part.length() != size || !part.renameTo(target)) throw new IOException("size " + part.length());
                status = DONE;
                break;
            } catch (IOException e) {
                if (worker != Thread.currentThread()) break;
                // Network gone: wait and go on from the same byte, up to about ten minutes.
                status = PENDING;
                if (++tries > 40) { status = FAILED; break; }
                try { Thread.sleep(15000); } catch (InterruptedException ie) { break; }
            }
        }
        if (worker == Thread.currentThread()) worker = null;
        if (worker != null) return; // another firmware's download has begun: the service is its now
        stopForeground(true);
        stopSelf();
    }

    private void fetch(String url, File part, long size) throws IOException {
        long from = part.length();
        if (from >= size) return;
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(20000);
        c.setReadTimeout(30000);
        c.setRequestProperty("Range", "bytes=" + from + "-");
        int code = c.getResponseCode();
        if (code == 200) from = 0; else if (code != 206) throw new IOException("HTTP " + code);
        try (InputStream in = c.getInputStream(); RandomAccessFile out = new RandomAccessFile(part, "rw")) {
            out.setLength(from);
            out.seek(from);
            byte[] buf = new byte[1 << 20];
            done = from;
            status = RUNNING;
            int n;
            while ((n = in.read(buf)) > 0) {
                if (worker != Thread.currentThread()) return;
                out.write(buf, 0, n);
                done += n;
            }
        } finally {
            c.disconnect();
        }
    }

    private void startAsForeground(String title) {
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        Notification.Builder b;
        if (Build.VERSION.SDK_INT >= 26) {
            nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Firmware download", NotificationManager.IMPORTANCE_LOW));
            b = new Notification.Builder(this, CHANNEL);
        } else {
            b = new Notification.Builder(this);
        }
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        Notification n = b.setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle(title)
                .setContentText("Open Androi to see the progress")
                .setContentIntent(open)
                .setOngoing(true)
                .build();
        if (Build.VERSION.SDK_INT >= 29) startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        else startForeground(1, n);
    }

    @Override
    public IBinder onBind(Intent i) { return null; }
}
