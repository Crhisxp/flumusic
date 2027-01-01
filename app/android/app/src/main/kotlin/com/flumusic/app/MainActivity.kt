package com.flumusic.app

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.OpenableColumns
import android.provider.Settings
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.io.File

class MainActivity : FlutterActivity() {
    companion object {
        private const val PICK_FONT_REQUEST_CODE = 1002
        private const val MAX_FONT_BYTES = 12 * 1024 * 1024
        private const val DEFAULT_FONT_NAME = "custom_font.ttf"
    }

    private val controlChannel = "com.flumusic.app/media_control"
    private val eventsChannel = "com.flumusic.app/media_events"
    private var requestedNotifPermission = false
    private var pendingFontPickerResult: MethodChannel.Result? = null
    private var audioBridge: FlumusicAudioBridge? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        audioBridge?.release()
        audioBridge = FlumusicAudioBridge(applicationContext).also {
            it.attach(flutterEngine)
        }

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
                            putExtra("manageAudioFocus", call.argument<Boolean>("manageAudioFocus") ?: true)
                        }
                        ContextCompat.startForegroundService(this, intent)
                        result.success(null)
                    }
                    "getAppDataDir" -> result.success(filesDir.absolutePath)
                    "getAndroidSdkInt" -> result.success(Build.VERSION.SDK_INT)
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
                    "isIgnoringBatteryOptimizations" -> {
                        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                        val ignoring = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                            pm.isIgnoringBatteryOptimizations(packageName)
                        } else {
                            true
                        }
                        result.success(ignoring)
                    }
                    "openBatteryOptimizationSettings" -> {
                        val opened = openBatteryOptimizationSettings()
                        result.success(opened)
                    }
                    "shareText" -> {
                        val text = call.argument<String>("text")?.trim().orEmpty()
                        val subject = call.argument<String>("subject")?.trim()
                        if (text.isEmpty()) {
                            result.success(false)
                        } else {
                            val sendIntent = Intent(Intent.ACTION_SEND).apply {
                                type = "text/plain"
                                putExtra(Intent.EXTRA_TEXT, text)
                                if (!subject.isNullOrEmpty()) {
                                    putExtra(Intent.EXTRA_SUBJECT, subject)
                                }
                            }
                            try {
                                startActivity(Intent.createChooser(sendIntent, null))
                                result.success(true)
                            } catch (_: ActivityNotFoundException) {
                                result.success(false)
                            }
                        }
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
                    "pickFontFile" -> {
                        if (pendingFontPickerResult != null) {
                            result.error("PICKER_BUSY", "Font picker already active", null)
                        } else {
                            pendingFontPickerResult = result
                            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                                addCategory(Intent.CATEGORY_OPENABLE)
                                type = "*/*"
                                putExtra(
                                    Intent.EXTRA_MIME_TYPES,
                                    arrayOf(
                                        "font/ttf",
                                        "font/otf",
                                        "application/x-font-ttf",
                                        "application/x-font-otf",
                                        "application/font-sfnt",
                                        "application/octet-stream",
                                    )
                                )
                            }
                            try {
                                @Suppress("DEPRECATION")
                                startActivityForResult(intent, PICK_FONT_REQUEST_CODE)
                            } catch (e: ActivityNotFoundException) {
                                pendingFontPickerResult = null
                                result.error("PICKER_UNAVAILABLE", "Document picker unavailable", null)
                            }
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

    private fun openBatteryOptimizationSettings(): Boolean {
        val candidates = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                add(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
            }
            add(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
                    data = Uri.fromParts("package", packageName, null)
                },
            )
        }
        for (intent in candidates) {
            try {
                startActivity(intent)
                return true
            } catch (_: ActivityNotFoundException) {
            }
        }
        return false
    }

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

    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != PICK_FONT_REQUEST_CODE) return

        val pending = pendingFontPickerResult ?: return
        pendingFontPickerResult = null

        val uri = data?.data
        if (resultCode != Activity.RESULT_OK || uri == null) {
            pending.success(null)
            return
        }

        try {
            val displayName = queryDisplayName(uri)
            val bytes = readBytesWithLimit(uri, MAX_FONT_BYTES)
            if (bytes == null || !isValidFontMagic(bytes)) {
                pending.error("INVALID_FONT", "Selected file is not a valid .ttf or .otf font", null)
                return
            }

            val destDir = File(filesDir, "lyrics_fonts/imported")
            if (!destDir.exists()) {
                destDir.mkdirs()
            }
            val safeName = sanitizeFontFileName(displayName, bytes)
            val destFile = File(destDir, safeName)
            val canonicalDir = destDir.canonicalPath + File.separator
            if (!destFile.canonicalPath.startsWith(canonicalDir)) {
                pending.error("INVALID_FONT", "Selected file is not a valid .ttf or .otf font", null)
                return
            }
            destFile.writeBytes(bytes)
            pending.success(mapOf("name" to displayName, "path" to destFile.absolutePath))
        } catch (e: Exception) {
            pending.error("FONT_IMPORT_FAILED", e.message ?: "Failed to import font", null)
        }
    }

    private fun queryDisplayName(uri: Uri): String {
        val rawName = contentResolver.query(
            uri,
            arrayOf(OpenableColumns.DISPLAY_NAME),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (index >= 0) cursor.getString(index) else null
            } else {
                null
            }
        }
        return rawName?.trim()?.takeIf { it.isNotEmpty() } ?: DEFAULT_FONT_NAME
    }

    private fun readBytesWithLimit(uri: Uri, maxBytes: Int): ByteArray? {
        val input = contentResolver.openInputStream(uri) ?: return null
        return input.use { stream ->
            val output = ByteArrayOutputStream()
            val buffer = ByteArray(8192)
            var total = 0
            while (true) {
                val read = stream.read(buffer)
                if (read == -1) break
                total += read
                if (total > maxBytes) {
                    return null
                }
                output.write(buffer, 0, read)
            }
            output.toByteArray()
        }
    }

    private fun isValidFontMagic(bytes: ByteArray): Boolean {
        if (bytes.size < 4) return false
        val b0 = bytes[0].toInt() and 0xFF
        val b1 = bytes[1].toInt() and 0xFF
        val b2 = bytes[2].toInt() and 0xFF
        val b3 = bytes[3].toInt() and 0xFF

        val isTtf = b0 == 0x00 && b1 == 0x01 && b2 == 0x00 && b3 == 0x00
        val isOtf = b0 == 'O'.code && b1 == 'T'.code && b2 == 'T'.code && b3 == 'O'.code
        val isAppleTtf = b0 == 't'.code && b1 == 'r'.code && b2 == 'u'.code && b3 == 'e'.code
        val isTtc = b0 == 't'.code && b1 == 't'.code && b2 == 'c'.code && b3 == 'f'.code
        return isTtf || isOtf || isAppleTtf || isTtc
    }

    private fun sanitizeFontFileName(displayName: String, bytes: ByteArray): String {
        val leafName = displayName.substringAfterLast('/').substringAfterLast('\\')
        val lowerLeaf = leafName.lowercase()
        val isOtfMagic = bytes.size >= 4 &&
            bytes[0].toInt() == 'O'.code &&
            bytes[1].toInt() == 'T'.code &&
            bytes[2].toInt() == 'T'.code &&
            bytes[3].toInt() == 'O'.code
        val ext = when {
            lowerLeaf.endsWith(".otf") -> ".otf"
            lowerLeaf.endsWith(".ttf") -> ".ttf"
            isOtfMagic -> ".otf"
            else -> ".ttf"
        }
        val baseRaw = if (lowerLeaf.endsWith(".otf") || lowerLeaf.endsWith(".ttf")) {
            leafName.substring(0, leafName.length - 4)
        } else {
            leafName
        }
        val sanitizedBase = baseRaw
            .replace(Regex("[^A-Za-z0-9._-]"), "_")
            .trim('.', '_', '-')
            .take(80)
            .ifEmpty { "custom_font" }
        return "$sanitizedBase$ext"
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        audioBridge?.release()
        audioBridge = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onDestroy() {
        audioBridge?.release()
        audioBridge = null
        pendingFontPickerResult = null
        FlumusicPlaybackService.eventSink = null
        super.onDestroy()
    }
}
