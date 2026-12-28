package com.flumusic.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.media.app.NotificationCompat.MediaStyle
import io.flutter.plugin.common.EventChannel

class FlumusicPlaybackService : Service() {
    companion object {
        const val CHANNEL_ID = "flumusic_playback"
        const val NOTIFICATION_ID = 1001
        const val ACTION_UPDATE = "com.flumusic.app.ACTION_UPDATE"
        const val ACTION_PREVIOUS = "com.flumusic.app.ACTION_PREVIOUS"
        const val ACTION_TOGGLE_PLAY = "com.flumusic.app.ACTION_TOGGLE_PLAY"
        const val ACTION_NEXT = "com.flumusic.app.ACTION_NEXT"
        const val ACTION_STOP = "com.flumusic.app.ACTION_STOP"
        const val WAKE_LOCK_RELEASE_DELAY_MS = 5_000L

        @Volatile private var instance: FlumusicPlaybackService? = null
        @Volatile var eventSink: EventChannel.EventSink? = null
        fun requestFocus(): Boolean = instance?.requestAudioFocusInternal() ?: false
        fun abandonFocus() { instance?.abandonAudioFocusInternal() }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private lateinit var audioManager: AudioManager
    private lateinit var wakeLock: PowerManager.WakeLock
    private lateinit var mediaSession: MediaSessionCompat
    private var focusRequest: AudioFocusRequest? = null
    private var pausedByTransientFocus = false
    private var title = ""; private var artist = ""; private var album = ""; private var artworkUrl = ""
    private var durationMs = 0L; private var positionMs = 0L
    private var isPlaying = false; private var status = "Idle"; private var lastLatencyMs = -1

    private val releaseWakeLock = Runnable { if (wakeLock.isHeld) wakeLock.release() }

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                dispatchEvent("BecomingNoisy", NativeAudioBridge.CMD_BECOMING_NOISY)
            }
        }
    }

    private val deviceCallback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>?) = reportOutputLatency()
        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>?) = reportOutputLatency()
    }

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS -> {
                pausedByTransientFocus = false
                dispatchEvent("FocusLost", NativeAudioBridge.CMD_FOCUS_LOST)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                val sink = eventSink
                if (sink != null) sink.success(mapOf("type" to "FocusLostTransient"))
                else {
                    pausedByTransientFocus = true
                    NativeAudioBridge.dispatch(NativeAudioBridge.CMD_PAUSE)
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK ->
                dispatchEvent("FocusDuck", NativeAudioBridge.CMD_FOCUS_DUCK)
            AudioManager.AUDIOFOCUS_GAIN -> {
                val sink = eventSink
                if (sink != null) sink.success(mapOf("type" to "FocusGain"))
                else {
                    NativeAudioBridge.dispatch(NativeAudioBridge.CMD_FOCUS_GAIN)
                    if (pausedByTransientFocus) {
                        pausedByTransientFocus = false
                        NativeAudioBridge.dispatch(NativeAudioBridge.CMD_PLAY)
                    }
                }
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
        audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        wakeLock = (getSystemService(Context.POWER_SERVICE) as PowerManager)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "flumusic:playback")
            .apply { setReferenceCounted(false) }
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(NotificationChannel(CHANNEL_ID, "Playback", NotificationManager.IMPORTANCE_LOW))

        mediaSession = MediaSessionCompat(this, "FlumusicPlaybackSession").apply {
            setCallback(object : MediaSessionCompat.Callback() {
                override fun onPlay() = dispatchEvent("Play", NativeAudioBridge.CMD_PLAY)
                override fun onPause() = dispatchEvent("Pause", NativeAudioBridge.CMD_PAUSE)
                override fun onSkipToNext() = dispatchEvent("Next", NativeAudioBridge.CMD_NEXT)
                override fun onSkipToPrevious() = dispatchEvent("Previous", NativeAudioBridge.CMD_PREVIOUS)
                override fun onStop() = dispatchEvent("Pause", NativeAudioBridge.CMD_PAUSE)
                override fun onSeekTo(pos: Long) {
                    eventSink?.success(mapOf("type" to "SeekTo", "positionMs" to pos))
                }
            })
            isActive = true
        }

        ContextCompat.registerReceiver(
            this, noisyReceiver, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        audioManager.registerAudioDeviceCallback(deviceCallback, mainHandler)
        reportOutputLatency()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_UPDATE -> applyProjection(intent)
            ACTION_PREVIOUS -> dispatchEvent("Previous", NativeAudioBridge.CMD_PREVIOUS)
            ACTION_TOGGLE_PLAY -> if (isPlaying) dispatchEvent("Pause", NativeAudioBridge.CMD_PAUSE)
                else dispatchEvent("Play", NativeAudioBridge.CMD_PLAY)
            ACTION_NEXT -> dispatchEvent("Next", NativeAudioBridge.CMD_NEXT)
            ACTION_STOP -> stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun applyProjection(intent: Intent) {
        title = intent.getStringExtra("title") ?: ""
        artist = intent.getStringExtra("artist") ?: ""
        album = intent.getStringExtra("album") ?: ""
        durationMs = intent.getLongExtra("durationMs", 0L)
        positionMs = intent.getLongExtra("positionMs", 0L)
        artworkUrl = intent.getStringExtra("artworkUrl") ?: ""
        isPlaying = intent.getBooleanExtra("isPlaying", false)
        status = intent.getStringExtra("status") ?: if (isPlaying) "Playing" else "Paused"
        val manageAudioFocus = intent.getBooleanExtra("manageAudioFocus", true)

        updateWakeLockAndFocus(status, manageAudioFocus)
        updateMediaSession()
        ServiceCompat.startForeground(
            this, NOTIFICATION_ID, buildNotification(),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
        )
    }

    private fun updateWakeLockAndFocus(s: String, manageAudioFocus: Boolean) {
        mainHandler.removeCallbacks(releaseWakeLock)
        when (s) {
            "Loading", "Buffering", "Playing" -> {
                if (!wakeLock.isHeld) wakeLock.acquire()
                if (manageAudioFocus) {
                    requestAudioFocusInternal()
                }
            }
            "Paused" -> mainHandler.postDelayed(releaseWakeLock, WAKE_LOCK_RELEASE_DELAY_MS)
            "Idle", "Ended" -> {
                mainHandler.postDelayed(releaseWakeLock, WAKE_LOCK_RELEASE_DELAY_MS)
                if (manageAudioFocus) {
                    abandonAudioFocusInternal()
                }
            }
        }
    }

    private fun updateMediaSession() {
        mediaSession.setMetadata(
            MediaMetadataCompat.Builder()
                .putString(MediaMetadataCompat.METADATA_KEY_TITLE, title)
                .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, artist)
                .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, album)
                .putLong(MediaMetadataCompat.METADATA_KEY_DURATION, durationMs)
                .putString(MediaMetadataCompat.METADATA_KEY_ART_URI, artworkUrl)
                .build()
        )
        val state = when (status) {
            "Playing" -> PlaybackStateCompat.STATE_PLAYING
            "Buffering", "Loading" -> PlaybackStateCompat.STATE_BUFFERING
            "Paused" -> PlaybackStateCompat.STATE_PAUSED
            "Ended" -> PlaybackStateCompat.STATE_STOPPED
            else -> PlaybackStateCompat.STATE_NONE
        }
        val actions = PlaybackStateCompat.ACTION_PLAY or PlaybackStateCompat.ACTION_PAUSE or
            PlaybackStateCompat.ACTION_PLAY_PAUSE or PlaybackStateCompat.ACTION_SKIP_TO_NEXT or
            PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS or PlaybackStateCompat.ACTION_SEEK_TO or
            PlaybackStateCompat.ACTION_STOP
        mediaSession.setPlaybackState(
            PlaybackStateCompat.Builder().setActions(actions)
                .setState(state, positionMs, if (isPlaying) 1f else 0f).build()
        )
    }

    private fun buildNotification(): Notification {
        val playIcon = if (isPlaying) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(title).setContentText(artist).setSubText(album)
            .setOngoing(isPlaying).setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .addAction(android.R.drawable.ic_media_previous, "Previous", serviceIntent(ACTION_PREVIOUS, 1))
            .addAction(playIcon, if (isPlaying) "Pause" else "Play", serviceIntent(ACTION_TOGGLE_PLAY, 2))
            .addAction(android.R.drawable.ic_media_next, "Next", serviceIntent(ACTION_NEXT, 3))
            .setStyle(MediaStyle().setMediaSession(mediaSession.sessionToken).setShowActionsInCompactView(0, 1, 2))
            .build()
    }

    private fun serviceIntent(action: String, code: Int): PendingIntent =
        PendingIntent.getService(
            this, code, Intent(this, FlumusicPlaybackService::class.java).setAction(action),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    private fun requestAudioFocusInternal(): Boolean {
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build()
        val req = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attrs).setOnAudioFocusChangeListener(focusListener, mainHandler)
            .build().also { focusRequest = it }
        return audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
    }

    private fun abandonAudioFocusInternal() {
        focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        pausedByTransientFocus = false
    }

    private fun estimateOutputLatencyMs(): Int {
        for (device in audioManager.getDevices(AudioManager.GET_DEVICES_OUTPUTS)) {
            when (device.type) {
                AudioDeviceInfo.TYPE_BLUETOOTH_A2DP -> return 180
                AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER,
                AudioDeviceInfo.TYPE_HEARING_AID -> return 120
                AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
                AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET -> return 25
            }
        }
        return 40
    }

    private fun reportOutputLatency() {
        val latencyMs = estimateOutputLatencyMs()
        if (latencyMs != lastLatencyMs) {
            lastLatencyMs = latencyMs
            eventSink?.success(mapOf("type" to "OutputLatencyChanged", "output_latency_ms" to latencyMs))
        }
    }

    private fun dispatchEvent(eventType: String, command: Int) {
        val sink = eventSink
        if (sink != null) sink.success(mapOf("type" to eventType))
        else NativeAudioBridge.dispatch(command)
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(releaseWakeLock)
        if (wakeLock.isHeld) wakeLock.release()
        abandonAudioFocusInternal()
        audioManager.unregisterAudioDeviceCallback(deviceCallback)
        unregisterReceiver(noisyReceiver)
        mediaSession.isActive = false
        mediaSession.release()
        instance = null
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
