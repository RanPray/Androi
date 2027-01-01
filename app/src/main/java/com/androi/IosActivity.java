package com.androi;

import android.app.Activity;
import android.content.Intent;
import android.graphics.PixelFormat;
import android.os.Build;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.window.OnBackInvokedDispatcher;

/**
 * iOS's own window, a task beside Androi's: both stand in Recents, and one can float while the other is open (as in iDroid).
 * It has the picture's surface, the touches and the keys; all else is the Rust library's (ios_window.rs).
 */
public class IosActivity extends Activity implements SurfaceHolder.Callback2 {
    static { System.loadLibrary("androi"); }

    /** The one that is there, or null. */
    static volatile IosActivity now;
    private boolean closing, keepNav;
    private int width = 1, height = 1;
    private final Runnable rehide = this::hideBars;

    private static native void window(Object surface, int w, int h);
    private static native void touch(int finger, int phase, float x, float y);
    private static native boolean rotates();
    private static native void front(boolean on);
    private static native boolean volume(boolean up, boolean down);
    /** The iPhone's Home. */
    private static native void home();
    /** The user closed iOS's card in Recents. */
    private static native void closed();

    @Override
    protected void onCreate(Bundle b) {
        super.onCreate(b);
        // Android brings the card back after the process ended, and iOS with it: Androi starts anew.
        if (!MainActivity.alive) {
            closing = true;
            startActivity(new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            finishAndRemoveTask();
            return;
        }
        now = this;
        if (rotates()) setRequestedOrientation(android.content.pm.ActivityInfo.SCREEN_ORIENTATION_FULL_USER);
        keepNav = getIntent().getBooleanExtra("nav", false);
        getWindow().takeSurface(this);
        getWindow().setFormat(PixelFormat.RGBX_8888);
        if (Build.VERSION.SDK_INT >= 33) getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, IosActivity::home);
        hideBars();
        // iOS's own gestures begin at the edges: Android leaves them to the app where it may.
        if (Build.VERSION.SDK_INT >= 29) getWindow().getDecorView().addOnLayoutChangeListener((v, l, t, r, bottom, a, c, d, e) ->
                v.setSystemGestureExclusionRects(java.util.Collections.singletonList(new android.graphics.Rect(0, 0, r - l, bottom - t))));
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        keepNav = i.getBooleanExtra("nav", keepNav);
        hideBars();
    }

    /** Takes the card away: iOS ended. */
    void close() { runOnUiThread(() -> { closing = true; finishAndRemoveTask(); }); }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (now != this) return;
        now = null;
        if (isFinishing() && !closing) closed();
    }

    @Override
    protected void onResume() { super.onResume(); if (now == this) front(true); }

    @Override
    protected void onStop() { super.onStop(); if (now == this) front(false); }

    /** Android's Back, swiped from either side: iOS's Home. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() { home(); }

    @Override
    public boolean dispatchKeyEvent(KeyEvent e) {
        int k = e.getKeyCode();
        if (k == KeyEvent.KEYCODE_VOLUME_UP || k == KeyEvent.KEYCODE_VOLUME_DOWN) {
            // iOS repeats a held key itself.
            if (e.getRepeatCount() > 0 || volume(k == KeyEvent.KEYCODE_VOLUME_UP, e.getAction() == KeyEvent.ACTION_DOWN)) return true;
        }
        return super.dispatchKeyEvent(e);
    }

    @Override
    public boolean dispatchTouchEvent(MotionEvent e) {
        switch (e.getActionMasked()) {
            case MotionEvent.ACTION_DOWN: case MotionEvent.ACTION_POINTER_DOWN: send(e, e.getActionIndex(), 0); break;
            case MotionEvent.ACTION_MOVE: for (int i = 0; i < e.getPointerCount(); i++) send(e, i, 1); break;
            case MotionEvent.ACTION_UP: case MotionEvent.ACTION_POINTER_UP: send(e, e.getActionIndex(), 2); break;
            case MotionEvent.ACTION_CANCEL: for (int i = 0; i < e.getPointerCount(); i++) send(e, i, 2); break;
            default:
        }
        return true;
    }

    private void send(MotionEvent e, int i, int phase) { touch(e.getPointerId(i), phase, e.getX(i) / width, e.getY(i) / height); }

    @Override public void surfaceCreated(SurfaceHolder h) { }
    @Override public void surfaceRedrawNeeded(SurfaceHolder h) { }
    @Override public void surfaceChanged(SurfaceHolder h, int format, int w, int ht) { width = Math.max(w, 1); height = Math.max(ht, 1); window(h.getSurface(), width, height); }
    @Override public void surfaceDestroyed(SurfaceHolder h) { if (now == null || now == this) window(null, 0, 0); }

    @Override
    public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        // Back from a question of Android's: hide the bars again after a moment.
        if (focus) getWindow().getDecorView().postDelayed(rehide, 2000);
    }

    /** iOS fills the whole screen; an edge swipe shows the bars for a moment. */
    @SuppressWarnings("deprecation")
    private void hideBars() {
        View decor = getWindow().getDecorView();
        decor.removeCallbacks(rehide);
        WindowManager.LayoutParams a = getWindow().getAttributes();
        a.layoutInDisplayCutoutMode = Build.VERSION.SDK_INT >= 30 ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        getWindow().setAttributes(a);
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController c = getWindow().getInsetsController();
            if (c == null) return;
            c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            c.hide(WindowInsets.Type.statusBars() | (keepNav ? 0 : WindowInsets.Type.navigationBars()));
        } else {
            decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | (keepNav ? 0 : View.SYSTEM_UI_FLAG_HIDE_NAVIGATION));
        }
    }
}
