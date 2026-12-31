package com.androi;

import android.Manifest;
import android.app.NativeActivity;
import android.content.pm.PackageManager;
import android.content.Intent;
import android.database.Cursor;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraManager;
import android.media.AudioAttributes;
import android.net.Uri;
import android.os.Build;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

/**
 * Java glue: the app itself is the Rust library libandroi.so. NativeActivity cannot
 * receive a picked file or start system screens, so these small methods do it for Rust over JNI.
 */
public class MainActivity extends NativeActivity {
    private static final int PICK_IPSW = 7;
    private volatile String picked;
    /** This process has the app's own window, and so the Rust side. */
    static volatile boolean alive;
    /** Where a question or a line over iOS belongs: iOS's window while it has one. */
    private android.app.Activity top() { IosActivity i = IosActivity.now; return i != null ? i : this; }

    /** Opens iOS's window or brings it to the front; "nav": the navigation bar stays. */
    public void openIos(String how) {
        runOnUiThread(() -> {
            // This window is the app's own from now on: not before Android's lock, and no longer keeping the screen on.
            setShowWhenLocked(false);
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            startActivity(new Intent(this, IosActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).putExtra("nav", how.equals("nav")));
        });
    }

    /** iOS ended: its window goes. "show": it ended by itself, so this app says why, if iOS was in front. */
    public void closeIos(String how) {
        IosActivity i = IosActivity.now;
        if (i == null) return;
        if (how.equals("show") && i.hasWindowFocus()) runOnUiThread(() -> i.startActivity(new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)));
        i.close();
    }
    /** System bars while iOS starts or runs: "" shown, "all" hidden, "nav" all but the navigation bar. */
    private String bars = "";
    private final Runnable rehide = this::applyBars;

    /** iOS fills the whole screen, as in iDroid: sticky immersive, an edge swipe shows the bars for a moment. */
    public void immersive(String mode) { runOnUiThread(() -> { bars = mode; applyBars(); }); }

    @SuppressWarnings("deprecation")
    private void applyBars() {
        View decor = getWindow().getDecorView();
        decor.removeCallbacks(rehide);
        boolean on = !bars.isEmpty(), keepNav = bars.equals("nav");
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams a = getWindow().getAttributes();
            a.layoutInDisplayCutoutMode = !on ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
                    : Build.VERSION.SDK_INT >= 30 ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(a);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController c = getWindow().getInsetsController();
            if (c == null) return;
            if (!on) { c.show(WindowInsets.Type.systemBars()); return; }
            c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            c.hide(WindowInsets.Type.statusBars() | (keepNav ? 0 : WindowInsets.Type.navigationBars()));
        } else {
            int f = View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
            if (on) f |= View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | (keepNav ? 0 : View.SYSTEM_UI_FLAG_HIDE_NAVIGATION);
            decor.setSystemUiVisibility(f);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        // Back from the share sheet or a notification: hide the bars again, after a moment as iDroid does.
        if (focus && !bars.isEmpty()) getWindow().getDecorView().postDelayed(rehide, 2000);
    }

    /** "on": the screen stays on. "code": iOS's Lock Screen stands before Android's; "open": only where Android has no lock set. */
    public void front(String how) {
        boolean over = how.contains("code") || how.contains("open") && !getSystemService(android.app.KeyguardManager.class).isDeviceSecure();
        int stay = android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;
        runOnUiThread(() -> { android.app.Activity a = top(); a.setShowWhenLocked(over); a.getWindow().setFlags(how.startsWith("on") ? stay : 0, stay); });
    }

    /** iOS's brightness slider for iOS's window, 0 to 1; never so dark that nothing can be seen. After iDroid's WindowBrightness (GPL-3.0). */
    public void brightness(String level) {
        runOnUiThread(() -> {
            IosActivity i = IosActivity.now;
            if (i == null) return;
            android.view.WindowManager.LayoutParams p = i.getWindow().getAttributes();
            p.screenBrightness = Math.max(0.04f, Float.parseFloat(level));
            i.getWindow().setAttributes(p);
        });
    }

    /** The height of Android's own swipe up at the bottom, in pixels: 16 to 32 dp, whatever a maker says. Null while not known. */
    public String gestureBar() {
        WindowInsets i = Build.VERSION.SDK_INT >= 30 ? getWindow().getDecorView().getRootWindowInsets() : null;
        if (i == null) return null;
        float dp = getResources().getDisplayMetrics().density;
        return "" + Math.round(Math.max(16 * dp, Math.min(32 * dp, i.getInsetsIgnoringVisibility(WindowInsets.Type.mandatorySystemGestures()).bottom)));
    }

    /** Not null while the screen is off. */
    public String screenOff() { return getSystemService(android.os.PowerManager.class).isInteractive() ? null : ""; }

    /** Not null once Android tells the name of its Wi-Fi. */
    public String wifiNamed() {
        return checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED ? "" : null;
    }

    public void askWifiName(String unused) {
        runOnUiThread(() -> requestPermissions(new String[] { Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION }, 10));
    }

    /** Not null once iOS may use the camera. */
    public String cameraAllowed() {
        return checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED ? "" : null;
    }

    public void askCamera(String unused) {
        runOnUiThread(() -> top().requestPermissions(new String[] { Manifest.permission.CAMERA }, 9));
    }

    public String screenTurns() {
        return "" + getWindowManager().getDefaultDisplay().getRotation();
    }

    public String rings() {
        return getSystemService(android.media.AudioManager.class).getRingerMode() == android.media.AudioManager.RINGER_MODE_NORMAL ? "" : null;
    }

    public String micAllowed() {
        return checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED ? "" : null;
    }

    public void askMic(String unused) {
        runOnUiThread(() -> top().requestPermissions(new String[] { Manifest.permission.RECORD_AUDIO }, 10));
    }

    /** A newer release's version, "" when there is none, null when GitHub did not answer. */
    public String newerVersion() {
        try { return Updates.newer(this); } catch (Exception e) { return null; }
    }

    /** Starts the firmware download ("address size"), or goes on from where Stop left it. */
    public void startDownload(String what) {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, 8);
        }
        String[] w = what.split(" ");
        DownloadService.start(this, w[0], Long.parseLong(w[1]));
    }

    /** Keeps the app going behind other apps while it unpacks iOS; an empty word ends that. */
    public void preparing(String on) { DownloadService.preparing(getApplicationContext(), !on.isEmpty()); }

    /** "status done total" of the firmware download (1 waiting, 2 running, 4 stopped, 8 done, 16 failed), or null. */
    public String downloadState() { return DownloadService.state(this); }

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

    private volatile boolean settings;
    private static final int PICK_DRIVER = 8;
    private String driverDir;
    private volatile String driver;

    /** Opens the file picker for a Vulkan driver .zip (Turnip and others, the AdrenoTools format). */
    public void pickDriver(String dir) {
        driverDir = dir;
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            try { startActivityForResult(i, PICK_DRIVER); } catch (Exception ignored) { }
        });
    }

    /** The name of the driver imported since the last call, "" when the file was no driver, or null. */
    private static final int PICK_IPA = 9;
    private volatile String ipa;
    public void pickIpa(String unused) {
        runOnUiThread(() -> {
            // Android has no type of its own for .ipa files.
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            try { startActivityForResult(i, PICK_IPA); } catch (Exception ignored) { }
        });
    }
    public String pickedIpa() {
        String u = ipa;
        ipa = null;
        return u;
    }
    public String pickedDriver() {
        String d = driver;
        driver = null;
        return d;
    }

    /** Unpacks the zip into driverDir: meta.json's libraryName, or the first libvulkan_*.so. */
    private String importDriver(Uri uri) {
        java.io.File dir = new java.io.File(driverDir), tmp = new java.io.File(driverDir + ".new");
        deleteTree(tmp);
        tmp.mkdirs();
        String lib = null, name = null;
        try (java.util.zip.ZipInputStream z = new java.util.zip.ZipInputStream(getContentResolver().openInputStream(uri))) {
            byte[] buf = new byte[1 << 16];
            for (java.util.zip.ZipEntry e; (e = z.getNextEntry()) != null; ) {
                if (e.isDirectory()) continue;
                // Flat, by base name only: no path in the zip can leave the folder.
                String n = new java.io.File(e.getName()).getName();
                if (n.isEmpty() || n.startsWith(".")) continue;
                try (java.io.FileOutputStream o = new java.io.FileOutputStream(new java.io.File(tmp, n))) {
                    for (int r; (r = z.read(buf)) > 0; ) o.write(buf, 0, r);
                }
                if (lib == null && n.startsWith("libvulkan_") && n.endsWith(".so")) lib = n;
            }
            java.io.File meta = new java.io.File(tmp, "meta.json");
            if (meta.exists()) {
                org.json.JSONObject m = new org.json.JSONObject(new String(java.nio.file.Files.readAllBytes(meta.toPath()), "UTF-8"));
                String l = m.optString("libraryName", "");
                if (!l.isEmpty() && new java.io.File(tmp, l).exists()) lib = l;
                name = m.optString("name", "") + (m.has("driverVersion") ? " · " + m.optString("driverVersion") : "");
            }
        } catch (Exception e) { lib = null; }
        if (lib == null) { deleteTree(tmp); return ""; }
        if (name == null || name.trim().isEmpty()) name = lib;
        try (java.io.FileOutputStream o = new java.io.FileOutputStream(new java.io.File(tmp, "driver.txt"))) {
            o.write((name.trim() + "\n" + lib + "\n").getBytes("UTF-8"));
        } catch (Exception e) { deleteTree(tmp); return ""; }
        deleteTree(dir);
        return tmp.renameTo(dir) ? name.trim() : "";
    }

    private static void deleteTree(java.io.File f) {
        java.io.File[] k = f.listFiles();
        if (k != null) for (java.io.File c : k) deleteTree(c);
        f.delete();
    }

    @Override
    protected void onCreate(android.os.Bundle b) { alive = true; super.onCreate(b); takeShortcut(getIntent()); Updates.schedule(this); }

    @Override
    protected void onNewIntent(Intent i) { super.onNewIntent(i); takeShortcut(i); }

    /** The native side neither leaves its loop at the activity's end nor starts twice in a process: super would wait for it forever. */
    @Override
    @android.annotation.SuppressLint("MissingSuperCall")
    protected void onDestroy() { android.os.Process.killProcess(android.os.Process.myPid()); }

    private void takeShortcut(Intent i) { if (i != null && "com.androi.SETTINGS".equals(i.getAction())) settings = true; }

    /** "1" once after the launcher's Settings shortcut opened the app, else null. */
    public String openSettings() {
        if (!settings) return null;
        settings = false;
        return "1";
    }

    /** "name\tsize\turi" of the file picked since the last call, or null. */
    public String pickedIpsw() {
        String p = picked;
        picked = null;
        return p;
    }

    /** The phone's volume keys outside iOS: winit takes them all, so the app turns the volume itself. */
    public void volume(String way) {
        runOnUiThread(() -> getSystemService(android.media.AudioManager.class).adjustSuggestedStreamVolume(
                way.equals("up") ? android.media.AudioManager.ADJUST_RAISE : android.media.AudioManager.ADJUST_LOWER,
                android.media.AudioManager.STREAM_MUSIC, android.media.AudioManager.FLAG_SHOW_UI));
    }

    /** "step max" of the phone's media volume, which iOS's volume follows and sets. */
    public String mediaVolume() {
        android.media.AudioManager a = getSystemService(android.media.AudioManager.class);
        return a.getStreamVolume(android.media.AudioManager.STREAM_MUSIC) + " " + a.getStreamMaxVolume(android.media.AudioManager.STREAM_MUSIC);
    }

    public void setMediaVolume(String step) {
        getSystemService(android.media.AudioManager.class).setStreamVolume(android.media.AudioManager.STREAM_MUSIC, Integer.parseInt(step), 0);
    }

    /** How hot the phone is (PowerManager.THERMAL_STATUS_*, 0 to 6) and whether it saves power: both slow its processor down. */
    public String heat() {
        android.os.PowerManager pm = getSystemService(android.os.PowerManager.class);
        return (Build.VERSION.SDK_INT >= 29 ? pm.getCurrentThermalStatus() : 0) + " " + (pm.isPowerSaveMode() ? 1 : 0);
    }

    /** "percent status plugged present temperature voltage mA mAh cycles" for iOS's battery, or null. After iDroid's BatteryLink. */
    public String battery() {
        Intent i = registerReceiver(null, new android.content.IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (i == null) return null;
        int level = i.getIntExtra("level", -1), scale = i.getIntExtra("scale", 100);
        if (level < 0 || scale <= 0) return null;
        android.os.BatteryManager bm = getSystemService(android.os.BatteryManager.class);
        int status = i.getIntExtra("status", 1), ua = bm.getIntProperty(android.os.BatteryManager.BATTERY_PROPERTY_CURRENT_NOW);
        int uah = bm.getIntProperty(android.os.BatteryManager.BATTERY_PROPERTY_CHARGE_COUNTER);
        // Phones disagree on the current's sign: into the battery only while it charges.
        int ma = ua == Integer.MIN_VALUE ? 0 : Math.abs(ua) / 1000;
        if (status != android.os.BatteryManager.BATTERY_STATUS_CHARGING) ma = -ma;
        return level * 100 / scale + " " + status + " " + i.getIntExtra("plugged", 0) + " " + (i.getBooleanExtra("present", true) ? 1 : 0)
                + " " + i.getIntExtra("temperature", 0) + " " + i.getIntExtra("voltage", 0) + " " + ma + " " + (uah > 0 ? uah / 1000 : -1)
                + " " + (Build.VERSION.SDK_INT >= 34 ? i.getIntExtra("android.os.extra.CYCLE_COUNT", -1) : -1);
    }

    /** The country the phone is in, as two letters: its SIM's, the mobile network's, or the one of Android's language. */
    /** Android's own language, whatever language Android gives this app. */
    public String language() { return android.content.res.Resources.getSystem().getConfiguration().getLocales().get(0).toLanguageTag(); }

    public String country() {
        android.telephony.TelephonyManager t = getSystemService(android.telephony.TelephonyManager.class);
        for (String c : new String[] {t == null ? null : t.getSimCountryIso(), t == null ? null : t.getNetworkCountryIso(), java.util.Locale.getDefault().getCountry()}) {
            if (c != null && c.length() == 2) return c.toUpperCase(java.util.Locale.ROOT);
        }
        return "";
    }

    /**
     * The network the phone uses now, as "kind metered address/prefix router dBm MHz Mbit/s name" (androk/src/net.rs, Link):
     * kind 3 Wi-Fi, 5 mobile data, 2 a cable, 0 none. After iDroid's WifiLink.
     */
    public String network() {
        android.net.ConnectivityManager cm = getSystemService(android.net.ConnectivityManager.class);
        android.net.Network n = cm.getActiveNetwork();
        android.net.NetworkCapabilities c = n == null ? null : cm.getNetworkCapabilities(n);
        android.net.LinkProperties p = n == null ? null : cm.getLinkProperties(n);
        String address = null, router = null;
        if (c != null && p != null) {
            for (android.net.LinkAddress a : p.getLinkAddresses()) {
                if (address == null && a.getAddress() instanceof java.net.Inet4Address) address = a.getAddress().getHostAddress() + "/" + a.getPrefixLength();
            }
            // A mobile network that is IPv6 only gives IPv4 through a second interface.
            if (address == null) try {
                java.net.NetworkInterface v4 = java.net.NetworkInterface.getByName("v4-" + p.getInterfaceName());
                if (v4 != null) for (java.net.InterfaceAddress a : v4.getInterfaceAddresses()) {
                    if (a.getAddress() instanceof java.net.Inet4Address) address = a.getAddress().getHostAddress() + "/" + a.getNetworkPrefixLength();
                }
            } catch (java.net.SocketException ignored) { }
            for (android.net.RouteInfo r : p.getRoutes()) {
                java.net.InetAddress g = r.getGateway();
                if (r.isDefaultRoute() && g instanceof java.net.Inet4Address && !g.isAnyLocalAddress()) router = g.getHostAddress();
            }
        }
        if (address == null) return "0 0 0.0.0.0/0 0.0.0.0 0 0 0 ";
        boolean wifi = c.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI), mobile = c.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR);
        String look = "0 0 0 ";
        if (wifi) {
            android.net.wifi.WifiInfo i = ((android.net.wifi.WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE)).getConnectionInfo();
            // Android tells the name only to apps that may know where the phone is.
            String name = i.getSSID() == null || i.getSSID().startsWith("<") ? "Android Wi-Fi" : i.getSSID().replaceAll("^\"|\"$", "");
            look = i.getRssi() + " " + i.getFrequency() + " " + Math.max(i.getLinkSpeed(), 0) + " " + name;
        } else if (mobile) {
            look += getSystemService(android.telephony.TelephonyManager.class).getNetworkOperatorName();
        }
        int kind = wifi ? 3 : mobile ? 5 : c.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET) ? 2 : 3;
        int metered = c.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ? 0 : 1;
        if (wifi && android.os.Build.VERSION.SDK_INT >= 31 && ((android.net.wifi.WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE))
                .getConnectionInfo().getCurrentSecurityType() == android.net.wifi.WifiInfo.SECURITY_TYPE_OPEN) metered |= 2; // iOS warns of it
        // Without a router the phone's own address says: everything goes out right here.
        return kind + " " + metered + " " + address + " " + (router != null ? router : address.substring(0, address.indexOf('/'))) + " " + look;
    }

    /** iOS's haptics (rust/src/haptics.rs): "tap (0 to 1) (Hz)", "hold (0 to 1)" or "rest". After iDroid's Haptics (GPL-3.0). */
    @SuppressWarnings("deprecation") // the calls that every Android from 8 on has
    public void vibrate(String what) {
        Vibrator v = (Vibrator) getSystemService(VIBRATOR_SERVICE);
        String[] w = what.split(" ");
        if (!v.hasVibrator()) return;
        if (w[0].equals("rest")) { v.cancel(); return; }
        // iOS's light taps are a few percent of full scale, which a phone's motor plays below what a hand feels.
        float asked = Float.parseFloat(w[1]), felt = 0.3f + 0.7f * (float) Math.sqrt(asked);
        int level = v.hasAmplitudeControl() ? Math.max(1, Math.min(255, Math.round(255 * felt))) : VibrationEffect.DEFAULT_AMPLITUDE;
        VibrationEffect e;
        if (w[0].equals("hold")) {
            e = VibrationEffect.createOneShot(1500, level); // told again each second
        } else {
            boolean sharp = Float.parseFloat(w[2]) >= 180;
            int click = VibrationEffect.Composition.PRIMITIVE_CLICK, tick = VibrationEffect.Composition.PRIMITIVE_TICK;
            if (Build.VERSION.SDK_INT >= 30 && v.areAllPrimitivesSupported(click, tick)) {
                e = VibrationEffect.startComposition().addPrimitive(sharp && asked < 0.5f ? tick : click, felt).compose();
            } else if (Build.VERSION.SDK_INT >= 29) {
                e = VibrationEffect.createPredefined(asked < 0.45f ? VibrationEffect.EFFECT_TICK : asked < 0.85f ? VibrationEffect.EFFECT_CLICK : VibrationEffect.EFFECT_HEAVY_CLICK);
            } else {
                e = VibrationEffect.createOneShot(sharp ? 8 : 12, level);
            }
        }
        // Not touch feedback, which Android's own setting turns off: iOS has its settings.
        v.vibrate(e, new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build());
    }

    /** iOS's flashlight: "(0, off, to 255) (camera)". */
    public void torch(String what) {
        String[] w = what.split(" ", 2);
        int level = Integer.parseInt(w[0]);
        CameraManager m = getSystemService(CameraManager.class);
        try {
            Integer steps = Build.VERSION.SDK_INT >= 33 ? m.getCameraCharacteristics(w[1]).get(CameraCharacteristics.FLASH_INFO_STRENGTH_MAXIMUM_LEVEL) : null;
            if (level > 0 && steps != null && steps > 1) m.turnOnTorchWithStrengthLevel(w[1], Math.max(1, Math.round(steps * level / 255f)));
            else m.setTorchMode(w[1], level > 0);
        } catch (CameraAccessException | IllegalArgumentException e) {
            android.util.Log.w("androi", "torch: " + e); // another app has the camera, or the phone is too hot
        }
    }

    private android.widget.TextView overlay;
    private android.app.Activity overlaid;

    /** A small line over iOS's screen, beside its home indicator (frame rate, GPU driver); "" takes it away. */
    public void overlay(String text) {
        runOnUiThread(() -> {
            if (overlay != null && (text.isEmpty() || overlaid != top())) {
                // Its window can be gone, and the line with it.
                try { overlaid.getWindowManager().removeViewImmediate(overlay); } catch (IllegalArgumentException e) { }
                overlay = null;
            }
            if (text.isEmpty()) return;
            if (overlay == null) {
                float dp = getResources().getDisplayMetrics().density;
                android.widget.TextView t = new android.widget.TextView(this);
                android.graphics.drawable.GradientDrawable pill = new android.graphics.drawable.GradientDrawable();
                pill.setColor(0x8C000000);
                pill.setCornerRadius(9 * dp);
                t.setBackground(pill);
                t.setTextColor(0xFFFFFFFF);
                t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_DIP, 11);
                t.setFontFeatureSettings("tnum");
                t.setPadding((int) (8 * dp), (int) (2 * dp), (int) (8 * dp), (int) (2 * dp));
                WindowManager.LayoutParams p = new WindowManager.LayoutParams(-2, -2, WindowManager.LayoutParams.TYPE_APPLICATION_PANEL,
                        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS, android.graphics.PixelFormat.TRANSLUCENT);
                p.gravity = android.view.Gravity.BOTTOM | android.view.Gravity.LEFT;
                p.x = (int) (24 * dp);
                p.y = (int) (9 * dp);
                if (Build.VERSION.SDK_INT >= 30) p.setFitInsetsTypes(0);
                // The window can be gone by now (the app was left this moment).
                overlaid = top();
                try { overlaid.getWindowManager().addView(t, p); } catch (WindowManager.BadTokenException e) { return; }
                overlay = t;
            }
            overlay.setText(text);
        });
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

    /** Downloads what the first line names into the file that the second one names; answers what went wrong. */
    public String fetchFile(String fromAndTo) {
        String[] p = fromAndTo.split("\n", 2);
        try {
            java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(p[0]).openConnection();
            c.setConnectTimeout(20000);
            c.setReadTimeout(30000);
            try (java.io.InputStream in = c.getInputStream(); java.io.OutputStream out = new java.io.FileOutputStream(p[1])) {
                byte[] buf = new byte[1 << 16];
                for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
                return "";
            } finally {
                c.disconnect();
            }
        } catch (Exception e) {
            return String.valueOf(e);
        }
    }

    /** The first frame of the picture at the first line's address, as a PNG in the second line's file, of the size that follows. */
    public String preview(String all) {
        String[] p = all.split("\n");
        try {
            java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(p[0]).openConnection();
            c.setConnectTimeout(20000);
            c.setReadTimeout(30000);
            android.graphics.Bitmap b;
            // Of a GIF only the first frame is read, not its megabytes.
            try (java.io.InputStream in = new java.io.BufferedInputStream(c.getInputStream())) {
                b = android.graphics.BitmapFactory.decodeStream(in);
            } finally {
                c.disconnect();
            }
            if (b == null) return "no picture";
            int w = Integer.parseInt(p[2]), h = Integer.parseInt(p[3]);
            // Fills the size, from the middle.
            android.graphics.Bitmap out = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888);
            float k = Math.max((float) w / b.getWidth(), (float) h / b.getHeight());
            android.graphics.Matrix m = new android.graphics.Matrix();
            m.setScale(k, k);
            m.postTranslate((w - b.getWidth() * k) / 2, (h - b.getHeight() * k) / 2);
            new android.graphics.Canvas(out).drawBitmap(b, m, new android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG));
            java.io.File part = new java.io.File(p[1] + ".part");
            try (java.io.OutputStream o = new java.io.FileOutputStream(part)) {
                out.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, o);
            }
            return part.renameTo(new java.io.File(p[1])) ? "" : "not kept";
        } catch (Exception | OutOfMemoryError e) {
            return String.valueOf(e);
        }
    }

    /** Runs the statements that follow the database's path, one a line: all or none. */
    public String sqlite(String all) {
        String[] p = all.split("\n");
        // A database that Android calls damaged stays as it is: its own way is to delete it. It is iOS's, and in WAL mode.
        try (android.database.sqlite.SQLiteDatabase db = android.database.sqlite.SQLiteDatabase.openDatabase(p[0], null,
                android.database.sqlite.SQLiteDatabase.OPEN_READWRITE | android.database.sqlite.SQLiteDatabase.NO_LOCALIZED_COLLATORS
                | android.database.sqlite.SQLiteDatabase.ENABLE_WRITE_AHEAD_LOGGING, broken -> { })) {
            db.beginTransaction();
            try {
                for (int i = 1; i < p.length; i++) db.execSQL(p[i]);
                db.setTransactionSuccessful();
            } finally {
                db.endTransaction();
            }
            return "";
        } catch (Exception e) {
            return String.valueOf(e);
        }
    }

    private volatile String words;
    /** Asks for the words to look for: the title, then those of last time. */
    public void search(String titleAndNow) {
        String[] p = titleAndNow.split("\n", 2);
        runOnUiThread(() -> {
            android.widget.EditText t = new android.widget.EditText(this);
            t.setSingleLine();
            t.setText(p[1]);
            t.setSelection(p[1].length());
            t.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH);
            android.app.AlertDialog d = new android.app.AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert).setTitle(p[0]).setView(t)
                .setPositiveButton(android.R.string.ok, (x, y) -> words = t.getText().toString()).setNegativeButton(android.R.string.cancel, null).create();
            t.setOnEditorActionListener((v, id, e) -> { words = t.getText().toString(); d.dismiss(); return true; });
            d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
            d.show();
            t.requestFocus();
        });
    }
    public String searched() {
        String w = words;
        words = null;
        return w;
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

    /** Android's feature flag for its limit on an app's processes; null: not set, or not for apps to read. */
    public String processMonitor() {
        try { return Settings.Global.getString(getContentResolver(), "settings_enable_monitor_phantom_procs"); }
        catch (RuntimeException e) { return null; }
    }

    /** Opens a page of Android's settings; their first page when this phone lacks it. */
    public void settingsPage(String action) {
        runOnUiThread(() -> {
            try { startActivity(new Intent(action)); }
            catch (Exception e) {
                try { startActivity(new Intent(Settings.ACTION_SETTINGS)); } catch (Exception ignored) { }
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PICK_DRIVER) {
            if (result == RESULT_OK && data != null && data.getData() != null) driver = importDriver(data.getData());
            return;
        }
        if (request == PICK_IPA) {
            if (result == RESULT_OK && data != null && data.getData() != null) ipa = data.getData().toString();
            return;
        }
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
