package com.androi;

import android.app.DownloadManager;
import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.OpenableColumns;
import android.provider.Settings;

/**
 * The only Java in Androi: the app itself is the Rust library libandroi.so. NativeActivity cannot
 * receive a picked file or start system screens, so these small methods do it for Rust over JNI.
 */
public class MainActivity extends NativeActivity {
    private static final int PICK_IPSW = 7;
    private static final String PREFS = "androi";
    private volatile String picked;

    private DownloadManager dm() { return (DownloadManager) getSystemService(Context.DOWNLOAD_SERVICE); }

    /** Starts the firmware download into the app's own external folder; Android resumes it after network loss. */
    public void startDownload(String url) {
        long old = getSharedPreferences(PREFS, MODE_PRIVATE).getLong("download", -1);
        if (old >= 0 && !downloadState().startsWith("16 ")) return;
        if (old >= 0) dm().remove(old);
        DownloadManager.Request r = new DownloadManager.Request(Uri.parse(url))
                .setTitle("iOS 18.7.2 firmware")
                .setDescription("iPhone XR (22H124)")
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .setDestinationInExternalFilesDir(this, Environment.DIRECTORY_DOWNLOADS, "iPhone11,8_18.7.2_22H124_Restore.ipsw");
        long id = dm().enqueue(r);
        getSharedPreferences(PREFS, MODE_PRIVATE).edit().putLong("download", id).apply();
    }

    /** "status done total" of the firmware download, or null when there is none. */
    public String downloadState() {
        long id = getSharedPreferences(PREFS, MODE_PRIVATE).getLong("download", -1);
        if (id < 0) return null;
        try (Cursor c = dm().query(new DownloadManager.Query().setFilterById(id))) {
            if (c == null || !c.moveToFirst()) return null;
            int st = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS));
            long done = c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR));
            long total = c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_TOTAL_SIZE_BYTES));
            return st + " " + done + " " + total;
        } catch (Exception e) {
            return null;
        }
    }

    /** Cancels the download and deletes what was downloaded. */
    public void cancelDownload(String unused) {
        long id = getSharedPreferences(PREFS, MODE_PRIVATE).getLong("download", -1);
        if (id >= 0) dm().remove(id);
        getSharedPreferences(PREFS, MODE_PRIVATE).edit().remove("download").apply();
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
