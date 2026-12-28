package io.github.erikblab.talonamp;

import android.Manifest;
import android.app.NativeActivity;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Insets;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbDeviceConnection;
import android.hardware.usb.UsbManager;
import android.media.projection.MediaProjectionConfig;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.view.WindowInsets;
import java.util.ArrayList;
import java.util.List;

/** The window belongs to Rust. This does what only Java can: see platform/android.rs. */
public class MainActivity extends NativeActivity {
    static {
        System.loadLibrary("talon_amp");
    }

    static native void onFiles(String[] uris, String[] names);
    static native void onCovered(int left, int top, int right, int bottom);

    private static final int PICK = 1, CAPTURE = 2, ASK_RECORD = 3, ASK_NOTIFY = 4;
    private static final String GRANTED = "io.github.erikblab.talonamp.USB";

    private UsbManager usb;
    private UsbDeviceConnection connection;
    private boolean notifyAsked;
    private String asked;               // the adapter we already asked about; ask once per plugging in

    private final BroadcastReceiver unplugged = new BroadcastReceiver() {
        @Override
        public void onReceive(Context c, Intent i) {
            synchronized (MainActivity.this) {
                asked = null;
            }
        }
    };

    @Override
    protected void onCreate(Bundle saved) {
        usb = getSystemService(UsbManager.class);
        registerReceiver(unplugged, new IntentFilter(UsbManager.ACTION_USB_DEVICE_DETACHED));
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
        }
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, w) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = w.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                onCovered(i.left, i.top, i.right, i.bottom);
            } else {
                onCovered(w.getSystemWindowInsetLeft(), w.getSystemWindowInsetTop(), w.getSystemWindowInsetRight(), w.getSystemWindowInsetBottom());
            }
            return w;
        });
        super.onCreate(saved);
    }

    /** Back keeps the music playing, like Home. */
    @Override
    public void onBackPressed() {
        moveTaskToBack(true);
    }

    /** The window library cannot start twice in one process, so the process goes with the window. */
    @Override
    protected void onDestroy() {
        unregisterReceiver(unplugged);
        stopService(new Intent(this, PlayService.class));
        super.onDestroy();
        System.exit(0);
    }

    // Called from Rust, on its threads

    /** A file descriptor that now belongs to the caller, -1 without an adapter, -2 without permission. */
    synchronized int openAdapter() {
        for (UsbDevice d : usb.getDeviceList().values()) {
            boolean ours = d.getVendorId() == 0x1D50 && d.getProductId() == 0x606F || d.getVendorId() == 0x1209 && d.getProductId() == 0x2323;
            if (!ours) {
                continue;
            }
            if (!usb.hasPermission(d)) {
                if (!d.getDeviceName().equals(asked)) {
                    asked = d.getDeviceName();
                    Intent i = new Intent(GRANTED).setPackage(getPackageName());
                    usb.requestPermission(d, PendingIntent.getBroadcast(this, 0, i, PendingIntent.FLAG_IMMUTABLE));
                }
                return -2;
            }
            if (connection != null) {
                connection.close();
            }
            connection = usb.openDevice(d);
            if (connection == null) {
                return -1;
            }
            try {
                return ParcelFileDescriptor.fromFd(connection.getFileDescriptor()).detachFd();
            } catch (java.io.IOException e) {
                return -1;
            }
        }
        return -1;
    }

    void pick() {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"audio/*", "video/*", "application/ogg"})
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        runOnUiThread(() -> {
            try {
                startActivityForResult(i, PICK);
            } catch (ActivityNotFoundException e) {
                onFiles(new String[0], new String[0]);
            }
        });
    }

    int openUri(String uri) {
        try {
            ParcelFileDescriptor f = getContentResolver().openFileDescriptor(Uri.parse(uri), "r");
            return f == null ? -1 : f.detachFd();
        } catch (Exception e) {
            return -1;
        }
    }

    /** Asks whether we may hear what other apps play. PlayService then goes on. */
    void capture() {
        runOnUiThread(() -> {
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, ASK_RECORD);
                return;
            }
            MediaProjectionManager m = getSystemService(MediaProjectionManager.class);
            startActivityForResult(Build.VERSION.SDK_INT >= 34
                    ? m.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()) : m.createScreenCaptureIntent(), CAPTURE);
        });
    }

    /** kind: 0 nothing plays, 1 our own files, 2 what other apps play. */
    void playing(int kind, String title) {
        Intent i = new Intent(this, PlayService.class).putExtra("kind", kind).putExtra("title", title);
        try {
            if (kind != 0) {
                startForegroundService(i);
                askNotify();
            } else {
                stopService(i);
            }
        } catch (IllegalStateException e) {
            android.util.Log.w("TalonAmp", "not allowed in the background: " + e);
        }
    }

    /** For the notification with the Stop button. Once per start, and music plays without it too. */
    private void askNotify() {
        if (Build.VERSION.SDK_INT >= 33 && !notifyAsked && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            notifyAsked = true;
            runOnUiThread(() -> requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, ASK_NOTIFY));
        }
    }

    // Answers

    @Override
    public void onRequestPermissionsResult(int code, String[] what, int[] got) {
        if (code == ASK_RECORD) {
            if (got.length > 0 && got[0] == PackageManager.PERMISSION_GRANTED) {
                capture();
            } else {
                PlayService.onCapture(false, "Android only lets an app hear other apps with the audio permission");
            }
        }
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        if (code == CAPTURE) {
            if (result == RESULT_OK && data != null) {
                startForegroundService(new Intent(this, PlayService.class).putExtra("kind", 2).putExtra("title", "Live from this phone").putExtra("consent", data));
            }
        } else if (code == PICK) {
            List<Uri> uris = new ArrayList<>();
            if (result == RESULT_OK && data != null) {
                ClipData c = data.getClipData();
                for (int i = 0; c != null && i < c.getItemCount(); i++) {
                    uris.add(c.getItemAt(i).getUri());
                }
                if (c == null && data.getData() != null) {
                    uris.add(data.getData());
                }
            }
            String[] all = new String[uris.size()], names = new String[uris.size()];
            for (int i = 0; i < all.length; i++) {
                all[i] = uris.get(i).toString();
                names[i] = nameOf(uris.get(i));
            }
            onFiles(all, names);
        }
    }

    private String nameOf(Uri u) {
        try (Cursor c = getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) {
                return c.getString(0);
            }
        } catch (RuntimeException e) {
            // then without a name
        }
        return "Music";
    }
}
