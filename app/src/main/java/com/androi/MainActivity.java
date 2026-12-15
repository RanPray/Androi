package com.androi;

import android.Manifest;
import android.app.NativeActivity;
import android.content.pm.PackageManager;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.provider.OpenableColumns;
import android.provider.Settings;

/**
 * Java glue: the app itself is the Rust library libandroi.so. NativeActivity cannot
 * receive a picked file or start system screens, so these small methods do it for Rust over JNI.
 */
public class MainActivity extends NativeActivity {
    private static final int PICK_IPSW = 7;
    private static final long FIRMWARE_SIZE = 8683872901L;
    private volatile String picked;

    /** Starts the firmware download, or goes on from where Stop left it. */
    public void startDownload(String url) {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, 8);
        }
        DownloadService.start(this, url, FIRMWARE_SIZE);
    }

    /** "status done total" of the firmware download (1 waiting, 2 running, 4 stopped, 8 done, 16 failed), or null. */
    public String downloadState() { return DownloadService.state(this, FIRMWARE_SIZE); }

    /** Stop: keeps what is downloaded, so the next start goes on from there. */
    public void pauseDownload(String unused) { DownloadService.pause(); }

    /** Cancels the download and deletes what was downloaded. */
    public void cancelDownload(String unused) { DownloadService.cancel(this); }
    /** Back on Home: keep the activity, like the Home button. */
    public void toBack(String unused) { runOnUiThread(() -> moveTaskToBack(true)); }
    /** A fresh process for a fresh activity: the system starts it once this process is gone. A running
     *  download stops here; its part stays, so Resume goes on from the same byte. */
    public void restart(String unused) {
        Intent i = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (i != null) { i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK); startActivity(i); }
        Runtime.getRuntime().exit(0);
    }

    /** Path of the downloaded firmware. */
    public String firmwarePath() { return DownloadService.target(this).getAbsolutePath(); }

    /** A file descriptor for a picked document, owned by the caller, or -1. */
    public int openFd(String uri) {
        try { return getContentResolver().openFileDescriptor(Uri.parse(uri), "r").detachFd(); }
        catch (Exception e) { return -1; }
    }

    /** Opens the system file picker for an .ipsw. */
    public void pickIpsw(String unused) {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            try { startActivityForResult(i, PICK_IPSW); } catch (Exception ignored) { }
        });
    }

    /** "name\tsize\turi" of the file picked since the last call, or null. */
    public String pickedIpsw() {
        String p = picked;
        picked = null;
        return p;
    }

    /** Shares text (logs, ADB commands) through the Android share sheet. */
    public void shareText(String text) {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text);
            try { startActivity(Intent.createChooser(i, "Androi")); } catch (Exception ignored) { }
        });
    }

    /** Body of a small HTTPS GET (the firmware's decryption key), or null. Called from a Rust thread. */
    public String fetchText(String url) {
        try {
            java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(url).openConnection();
            c.setConnectTimeout(20000);
            c.setReadTimeout(30000);
            try (java.io.InputStream in = c.getInputStream()) {
                java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[8192];
                for (int n; (n = in.read(buf)) > 0 && out.size() < (1 << 20); ) out.write(buf, 0, n);
                return out.toString("UTF-8");
            } finally {
                c.disconnect();
            }
        } catch (Exception e) {
            return null;
        }
    }

    /** Where Android unpacked the app's native files: androk is there as libandrok.so. */
    public String nativeDir() { return getApplicationInfo().nativeLibraryDir; }

    /** Settings › Share logs: a ZIP of the logs and the device check, like iDroid's. */
    public void shareLogs(String device) { LogShare.shareAsync(this, device); }

    public void openUrl(String url) {
        runOnUiThread(() -> {
            try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url))); } catch (Exception ignored) { }
        });
    }

    public void openDevOptions(String unused) {
        runOnUiThread(() -> {
            try { startActivity(new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS)); }
            catch (Exception e) {
                try { startActivity(new Intent(Settings.ACTION_SETTINGS)); } catch (Exception ignored) { }
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK_IPSW || result != RESULT_OK || data == null || data.getData() == null) return;
        Uri uri = data.getData();
        // Keep read access after restarts: the IPSW is read again when it is unpacked.
        try { getContentResolver().takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION); } catch (Exception ignored) { }
        String name = "file.ipsw";
        long size = -1;
        try (Cursor c = getContentResolver().query(uri, null, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                int s = c.getColumnIndex(OpenableColumns.SIZE);
                if (n >= 0) name = c.getString(n);
                if (s >= 0 && !c.isNull(s)) size = c.getLong(s);
            }
        } catch (Exception ignored) { }
        picked = name + "\t" + size + "\t" + uri;
    }
}
