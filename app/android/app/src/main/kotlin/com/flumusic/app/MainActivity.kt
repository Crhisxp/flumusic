package com.flumusic.app

import android.content.Context
import android.content.Intent
import android.os.PowerManager
import androidx.core.content.ContextCompat
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private val controlChannel = "com.flumusic.app/media_control"
    private val eventsChannel = "com.flumusic.app/media_events"

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, controlChannel)
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "updatePlaybackProjection" -> {
                        val intent = Intent(this, FlumusicPlaybackService::class.java).apply {
                            action = FlumusicPlaybackService.ACTION_UPDATE
                            putExtra("title", call.argument<String>("title") ?: "")
                            putExtra("artist", call.argument<String>("artist") ?: "")
                            putExtra("album", call.argument<String>("album") ?: "")
                            putExtra("durationMs", (call.argument<Number>("durationMs") ?: 0L).toLong())
                            putExtra("positionMs", (call.argument<Number>("positionMs") ?: 0L).toLong())
                            putExtra("artworkUrl", call.argument<String>("artworkUrl") ?: "")
                            putExtra("isPlaying", call.argument<Boolean>("isPlaying") ?: false)
                            putExtra("status", call.argument<String>("status") ?: "Idle")
                        }
                        ContextCompat.startForegroundService(this, intent)
                        result.success(null)
                    }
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

    override fun onDestroy() {
        FlumusicPlaybackService.eventSink = null
        super.onDestroy()
    }
}
