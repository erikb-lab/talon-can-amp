package io.github.erikblab.talonamp;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioPlaybackCaptureConfiguration;
import android.media.AudioRecord;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;

/** Keeps the music going with the screen off, and listens to what other apps play. */
public class PlayService extends Service {
    static native void onCapture(boolean ok, String why);
    static native void push(float[] stereo, int n);
    static native void onStop();

    private static final String STOP = "stop";
    private PowerManager.WakeLock awake;
    private MediaProjection projection;
    private volatile boolean listening;

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    @Override
    public void onCreate() {
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel("play", "Playing", NotificationManager.IMPORTANCE_LOW));
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "TalonAmp:play");
        awake.acquire();
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        if (i == null || STOP.equals(i.getAction())) {
            onStop();
            stopSelf();
            return START_NOT_STICKY;
        }
        Intent consent = i.getParcelableExtra("consent");
        boolean live = consent != null || projection != null && i.getIntExtra("kind", 1) == 2;
        startForeground(1, notification(i.getStringExtra("title")),
                live ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION : ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        if (consent != null) {
            listen(consent);
        } else if (!live) {
            silence();
        }
        return START_NOT_STICKY;
    }

    private Notification notification(String title) {
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(this, 1, new Intent(this, PlayService.class).setAction(STOP), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, "play").setSmallIcon(R.drawable.play).setContentTitle(title).setContentText("Playing on the Talon")
                .setContentIntent(open).setOngoing(true).setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(new Notification.Action.Builder(null, "Stop", stop).build()).build();
    }

    private void listen(Intent consent) {
        silence();
        AudioRecord record;
        try {
            projection = getSystemService(MediaProjectionManager.class).getMediaProjection(Activity.RESULT_OK, consent);
            projection.registerCallback(new MediaProjection.Callback() {
                @Override
                public void onStop() {              // from the system's own stop button
                    if (listening) {
                        PlayService.onStop();
                    }
                }
            }, new Handler(Looper.getMainLooper()));
            AudioPlaybackCaptureConfiguration what = new AudioPlaybackCaptureConfiguration.Builder(projection)
                    .addMatchingUsage(AudioAttributes.USAGE_MEDIA).addMatchingUsage(AudioAttributes.USAGE_GAME)
                    .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN).build();
            record = new AudioRecord.Builder().setAudioPlaybackCaptureConfig(what)
                    .setAudioFormat(new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(48000)
                            .setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build())
                    .setBufferSizeInBytes(48000 / 5 * 8).build();
            record.startRecording();
        } catch (RuntimeException e) {
            silence();
            stopSelf();
            onCapture(false, "Could not listen to this phone: " + e.getMessage());
            return;
        }
        listening = true;
        Thread t = new Thread(() -> {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);
            float[] buf = new float[960];           // 10 ms
            while (listening) {
                int n = record.read(buf, 0, buf.length, AudioRecord.READ_BLOCKING);
                if (n < 0) {
                    break;
                }
                push(buf, n);
            }
            record.stop();
            record.release();
        }, "listen");
        t.start();
        onCapture(true, "");
    }

    private void silence() {
        listening = false;
        if (projection != null) {
            projection.stop();
            projection = null;
        }
    }

    @Override
    public void onDestroy() {
        silence();
        awake.release();
    }

    /** Swiped away: stop, rather than play on without a window. */
    @Override
    public void onTaskRemoved(Intent i) {
        onStop();
        stopSelf();
    }
}
