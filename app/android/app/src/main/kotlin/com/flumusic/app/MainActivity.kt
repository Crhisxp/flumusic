package com.flumusic.app

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private val controlChannel = "com.flumusic.app/media_control"
    private val eventsChannel = "com.flumusic.app/media_events"
    private var requestedNotifPermission = false

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, controlChannel)
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "updatePlaybackProjection" -> {
                        val isPlaying = call.argument<Boolean>("isPlaying") ?: false
                        if (isPlaying && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                            !requestedNotifPermission &&
                            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                        ) {
                            requestedNotifPermission = true
                            ActivityCompat.requestPermissions(this, arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1001)
                        }
                        val intent = Intent(this, FlumusicPlaybackService::class.java).apply {
                            action = FlumusicPlaybackService.ACTION_UPDATE
                            putExtra("title", call.argument<String>("title") ?: "")
                            putExtra("artist", call.argument<String>("artist") ?: "")
                            putExtra("album", call.argument<String>("album") ?: "")
                            putExtra("durationMs", (call.argument<Number>("durationMs") ?: 0L).toLong())
                            putExtra("positionMs", (call.argument<Number>("positionMs") ?: 0L).toLong())
                            putExtra("artworkUrl", call.argument<String>("artworkUrl") ?: "")
                            putExtra("isPlaying", isPlaying)
                            putExtra("status", call.argument<String>("status") ?: "Idle")
                        }
                        ContextCompat.startForegroundService(this, intent)
                        result.success(null)
                    }
                    "getAppDataDir" -> result.success(filesDir.absolutePath)
                    "stopPlaybackService" -> {
                        stopService(Intent(this, FlumusicPlaybackService::class.java))
                        result.success(null)
                    }
                    "requestAudioFocus" -> result.success(FlumusicPlaybackService.requestFocus())
                    "abandonAudioFocus" -> {
                        FlumusicPlaybackService.abandonFocus()
                        result.success(null)
                    }
                    "isPowerSaveMode" -> {
                        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                        result.success(pm.isPowerSaveMode)
                    }
                    "getAppIcon" -> {
                        result.success(getCurrentAppIcon())
                    }
                    "setAppIcon" -> {
                        val icon = call.argument<String>("icon")
                        if (icon == null || !iconAliases.containsKey(icon)) {
                            result.error("INVALID_ICON", "Unknown icon: $icon", null)
                        } else {
                            setCurrentAppIcon(icon)
                            result.success(true)
                        }
                    }
                    else -> result.notImplemented()
                }
            }

        EventChannel(flutterEngine.dartExecutor.binaryMessenger, eventsChannel)
            .setStreamHandler(object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    FlumusicPlaybackService.eventSink = events
                }

                override fun onCancel(arguments: Any?) {
                    FlumusicPlaybackService.eventSink = null
                }
            })
    }

    private val iconAliases = linkedMapOf(
        "vinyl" to "com.flumusic.app.MainActivityVinyl",
        "cassette" to "com.flumusic.app.MainActivityCassette",
        "banana" to "com.flumusic.app.MainActivityBanana",
    )

    private fun getCurrentAppIcon(): String {
        for ((key, className) in iconAliases) {
            val state = packageManager.getComponentEnabledSetting(ComponentName(this, className))
            if (state == PackageManager.COMPONENT_ENABLED_STATE_ENABLED) {
                return key
            }
        }
        return "vinyl"
    }

    private fun setCurrentAppIcon(targetIcon: String) {
        val targetClass = iconAliases[targetIcon] ?: return
        // Enable target alias first so launcher never sees zero enabled launcher icons
        packageManager.setComponentEnabledSetting(
            ComponentName(this, targetClass),
            PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
            PackageManager.DONT_KILL_APP,
        )
        for ((key, className) in iconAliases) {
            if (key != targetIcon) {
                packageManager.setComponentEnabledSetting(
                    ComponentName(this, className),
                    PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                    PackageManager.DONT_KILL_APP,
                )
            }
        }
    }

    override fun onDestroy() {
        FlumusicPlaybackService.eventSink = null
        super.onDestroy()
    }
}
