// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from iDroid's LogShare (GPL-3.0, https://github.com/tiann/iDroid).

package com.androi;

import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.net.Uri;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES20;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.text.SimpleDateFormat;
import java.util.Arrays;
import java.util.Date;
import java.util.Locale;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Settings › Share logs: one ZIP with the device check, what files/ holds, Androi's, androk's and
 * the GPU host's logs (this run and the last), the firmware preparation's, this app's logcat and iOS's crash
 * reports. A log is its last LOG_TAIL bytes: androk's grows for as long as iOS runs.
 */
final class LogShare {
    // A traced boot writes 20 MB or more of androk.log; the zip compresses it about 10x.
    private static final long LOG_TAIL = 64L << 20, LOGCAT_TAIL = 4L << 20, CRASH_TAIL = 1L << 20;
    private static final int CRASH_REPORTS = 30;
    private static final String[] LOGS = {"androi.log", "androi.prev.log", "prep.log", "androk.log", "androk.prev.log", "gpu-host.log", "gpu-host.prev.log"};
    private static final String[] CRASH_DIRS = {
        "ios/root/private/var/mobile/Library/Logs/CrashReporter", "ios/root/private/var/root/Library/Logs/CrashReporter",
        "ios-24C69/root/private/var/mobile/Library/Logs/CrashReporter", "ios-24C69/root/private/var/root/Library/Logs/CrashReporter",
    };

    private LogShare() {}

    /** Collects on a thread of its own (it reads megabytes), then opens the share sheet. */
    static void shareAsync(Activity a, String device) {
        new Thread(() -> {
            try {
                File zip = collect(a, device);
                a.runOnUiThread(() -> share(a, zip));
            } catch (IOException e) {
                android.util.Log.w("Androi", "share logs", e);
            }
        }, "androi-logs").start();
    }

    /** What the phone's GPU driver has for making a frame out of two (Adreno's extensions). */
    private static String frameGeneration() {
        EGLDisplay d = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] v = new int[2], n = new int[1];
        EGLConfig[] configs = new EGLConfig[1];
        // Not ended with eglTerminate: the app's own window may use this display.
        if (!EGL14.eglInitialize(d, v, 0, v, 1)
                || !EGL14.eglChooseConfig(d, new int[] { EGL14.EGL_RENDERABLE_TYPE, 0x40, EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT, EGL14.EGL_NONE }, 0, configs, 0, 1, n, 0)
                || n[0] == 0) return "no OpenGL ES 3";
        EGLContext c = EGL14.eglCreateContext(d, configs[0], EGL14.EGL_NO_CONTEXT, new int[] { EGL14.EGL_CONTEXT_CLIENT_VERSION, 3, EGL14.EGL_NONE }, 0);
        EGLSurface s = EGL14.eglCreatePbufferSurface(d, configs[0], new int[] { EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE }, 0);
        StringBuilder found = new StringBuilder();
        if (EGL14.eglMakeCurrent(d, s, s, c)) {
            String all = GLES20.glGetString(GLES20.GL_EXTENSIONS);
            for (String e : (all == null ? "" : all).split(" ")) if (e.contains("extrapolation") || e.contains("motion_estimation")) found.append(e).append(' ');
            EGL14.eglMakeCurrent(d, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        }
        EGL14.eglDestroySurface(d, s);
        EGL14.eglDestroyContext(d, c);
        return found.length() == 0 ? "none" : found.toString();
    }

    static File collect(Activity c, String device) throws IOException {
        File home = c.getFilesDir();
        File dir = LogProvider.dir(c);
        if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException("no " + dir);
        // One archive at a time: the older ones are deleted once the new one is written.
        String stamp = new SimpleDateFormat("yyyyMMdd-HHmmss", Locale.ROOT).format(new Date());
        File zip = File.createTempFile("androi-logs-" + stamp + "-", ".zip", dir);
        try (ZipOutputStream out = new ZipOutputStream(new FileOutputStream(zip))) {
            text(out, "device.txt", "Collected " + new Date() + "\n\n" + device + "\nFrame generation: " + frameGeneration() + "\n\n" + exits(c) + listing(home));
            for (String name : LOGS) tail(out, name, new File(home, name), LOG_TAIL);
            logcat(out);
            for (String d : CRASH_DIRS) crashReports(out, new File(home, d));
            refusedShaders(out, new File(home, "refused-air"));
        } catch (IOException | RuntimeException e) {
            zip.delete();
            throw e;
        }
        File[] old = dir.listFiles();
        if (old != null) for (File f : old) if (!f.equals(zip) && f.getName().startsWith("androi-logs-")) f.delete();
        return zip;
    }

    static void share(Activity a, File zip) {
        Uri uri = LogProvider.uri(zip);
        Intent send = new Intent(Intent.ACTION_SEND)
                .setType("application/zip")
                .putExtra(Intent.EXTRA_STREAM, uri)
                .putExtra(Intent.EXTRA_SUBJECT, zip.getName())
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        send.setClipData(ClipData.newRawUri(zip.getName(), uri));  // the grant reaches the chooser's pick
        try { a.startActivity(Intent.createChooser(send, "Share logs")); } catch (Exception ignored) { }
    }

    /** Why Android says the app's last processes ended: memory, a crash or the user. The logs only stop there. */
    private static String exits(Activity c) {
        if (android.os.Build.VERSION.SDK_INT < 30) return "";
        StringBuilder s = new StringBuilder("Last ends of the app, by Android:\n");
        try {
            for (android.app.ApplicationExitInfo e : c.getSystemService(android.app.ActivityManager.class).getHistoricalProcessExitReasons(null, 0, 8))
                s.append("  ").append(new Date(e.getTimestamp())).append(": ").append(e).append('\n');
        } catch (RuntimeException e) { s.append("  ").append(e).append('\n'); }
        return s.append('\n').toString();
    }

    /** What files/ holds, one level down, with sizes and when each file was last written. */
    private static String listing(File home) {
        StringBuilder s = new StringBuilder("files/:\n");
        File[] files = home.listFiles();
        if (files == null) return s.append("  (cannot list)\n").toString();
        Arrays.sort(files);
        SimpleDateFormat time = new SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.ROOT);
        for (File f : files)
            s.append("  ").append(f.getName()).append(f.isDirectory() ? "/"
                    : "  " + f.length() + " bytes  " + time.format(new Date(f.lastModified()))).append('\n');
        return s.toString();
    }

    private static void text(ZipOutputStream out, String name, String text) throws IOException {
        out.putNextEntry(new ZipEntry(name));
        out.write(text.getBytes("UTF-8"));
        out.closeEntry();
    }

    /** A file's last bytes, with a line that says what was left out. */
    static void tail(ZipOutputStream out, String name, File f, long max) throws IOException {
        if (!f.isFile()) return;
        try (RandomAccessFile r = new RandomAccessFile(f, "r")) {
            long len = r.length(), from = Math.max(0, len - max);
            out.putNextEntry(new ZipEntry(name));
            if (from > 0) out.write(("[the first " + from + " of " + len + " bytes are left out]\n").getBytes("UTF-8"));
            // Start at a whole line, and stop at the length seen first: the log may still grow.
            boolean skip = from > 0;
            long start = skip ? from - 1 : from;
            r.seek(start);
            byte[] buf = new byte[64 << 10];
            for (long left = len - start; left > 0; ) {
                int n = r.read(buf, 0, (int) Math.min(buf.length, left));
                if (n <= 0) break;
                left -= n;
                int i = 0;
                while (skip && i < n) skip = buf[i++] != '\n';
                if (i < n) out.write(buf, i, n - i);
            }
            out.closeEntry();
        } catch (IOException e) {
            out.closeEntry();  // one unreadable file does not spoil the rest
        }
    }

    /** This app's own log lines (an app reads no one else's), the last LOGCAT_TAIL bytes. */
    private static void logcat(ZipOutputStream out) throws IOException {
        Process p;
        try {
            p = new ProcessBuilder("logcat", "-d", "-v", "threadtime").redirectErrorStream(true).start();
        } catch (IOException e) {
            text(out, "logcat.txt", "logcat did not start: " + e + "\n");
            return;
        }
        byte[] ring = new byte[(int) LOGCAT_TAIL];
        long total = 0;
        try (InputStream in = p.getInputStream()) {
            byte[] buf = new byte[64 << 10];
            for (int n; (n = in.read(buf)) > 0; total += n)
                for (int i = 0; i < n; ) {
                    int at = (int) ((total + i) % ring.length), k = Math.min(n - i, ring.length - at);
                    System.arraycopy(buf, i, ring, at, k);
                    i += k;
                }
        } finally {
            p.destroy();
        }
        out.putNextEntry(new ZipEntry("logcat.txt"));
        if (total <= ring.length) out.write(ring, 0, (int) total);
        else {
            int at = (int) (total % ring.length);
            out.write(ring, at, ring.length - at);
            out.write(ring, 0, at);
        }
        out.closeEntry();
    }

    /** The newest of iOS's crash reports in a directory. */
    private static void crashReports(ZipOutputStream out, File dir) throws IOException {
        File[] files = dir.listFiles(File::isFile);
        if (files == null || files.length == 0) return;
        Arrays.sort(files, (x, y) -> Long.compare(y.lastModified(), x.lastModified()));
        String prefix = "crash/" + dir.getParentFile().getParentFile().getParentFile().getName() + "/";  // mobile/, root/
        for (int i = 0; i < Math.min(files.length, CRASH_REPORTS); i++)
            tail(out, prefix + files[i].getName(), files[i], CRASH_TAIL);
    }

    /** The shaders the GPU host refused, a folder for each host process (rust/src/ios.rs, start_gpu). */
    private static void refusedShaders(ZipOutputStream out, File dir) throws IOException {
        File[] hosts = dir.listFiles(File::isDirectory);
        if (hosts == null) return;
        for (File h : hosts) {
            File[] files = h.listFiles(File::isFile);
            if (files != null) for (File f : files) tail(out, "refused-air/" + h.getName() + "/" + f.getName(), f, LOG_TAIL);
        }
    }
}
