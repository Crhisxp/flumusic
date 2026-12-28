package com.flumusic.app

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.session.MediaSession
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

class FlumusicAudioBridge(private val appContext: Context) {
    companion object {
        const val METHOD_CHANNEL = "com.flumusic.app/audio_engine"
        const val EVENT_CHANNEL = "com.flumusic.app/audio_engine_events"
        private const val TAG = "FlumusicAudioBridge"
        private const val MEDIA_SESSION_ID = "flumusic_media3_session"
        private const val CONNECT_TIMEOUT_MS = 10_000
        private const val READ_TIMEOUT_MS = 15_000
        private const val POSITION_TICK_MS = 100L
        private const val MAX_CAUSE_DEPTH = 12
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var methodChannel: MethodChannel? = null
    private var eventChannel: EventChannel? = null
    private var eventSink: EventChannel.EventSink? = null

    private var httpDataSourceFactory: DefaultHttpDataSource.Factory? = null
    private var exoPlayer: ExoPlayer? = null
    private var mediaSession: MediaSession? = null

    private var hasLoadedMedia = false
    private var hasReachedReadyForCurrentMedia = false
    private var lastKnownPositionMs = 0L
    private var lastErrorMessage: String? = null
    private var lastHttpStatusCode: Int? = null
    private var lastErrorCode: String? = null
    private var lastErrorRecoverable = false
    private var tickerRunning = false
    private var suppressStateEmit = false

    private val positionTicker = object : Runnable {
        override fun run() {
            val player = exoPlayer
            if (player == null || !shouldTick(player)) {
                tickerRunning = false
                return
            }
            emitCurrentState()
            mainHandler.postDelayed(this, POSITION_TICK_MS)
        }
    }

    private val playerListener = object : Player.Listener {
        override fun onPlaybackStateChanged(playbackState: Int) {
            if (playbackState == Player.STATE_READY) {
                hasReachedReadyForCurrentMedia = true
                lastErrorMessage = null
                lastHttpStatusCode = null
                lastErrorCode = null
                lastErrorRecoverable = false
            }
            updateTicker()
            emitCurrentState()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            updateTicker()
            emitCurrentState()
        }

        override fun onPlayerError(error: PlaybackException) {
            val statusCode = extractHttpStatusCode(error)
            val currentPos = exoPlayer?.currentPosition?.coerceAtLeast(0L) ?: 0L
            val safePositionMs = maxOf(currentPos, lastKnownPositionMs)
            lastKnownPositionMs = safePositionMs
            lastHttpStatusCode = statusCode
            lastErrorCode = error.errorCodeName
            lastErrorRecoverable = isRecoverableSourceError(error, statusCode)
            lastErrorMessage = formatSafeErrorMessage(error, statusCode)
            Log.e(
                TAG,
                "onPlayerError errorCodeName=${error.errorCodeName} " +
                    "httpStatusCode=${statusCode ?: "none"} " +
                    "recoverable=$lastErrorRecoverable positionMs=$safePositionMs",
                error,
            )
            stopTicker()
            emitCurrentState(positionOverrideMs = safePositionMs)
        }
    }

    fun attach(flutterEngine: FlutterEngine) {
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        methodChannel = MethodChannel(messenger, METHOD_CHANNEL).also { channel ->
            channel.setMethodCallHandler { call, result -> handleMethodCall(call, result) }
        }
        eventChannel = EventChannel(messenger, EVENT_CHANNEL).also { channel ->
            channel.setStreamHandler(object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    eventSink = events
                    emitCurrentState()
                }

                override fun onCancel(arguments: Any?) {
                    eventSink = null
                }
            })
        }
    }

    private fun handleMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "isSupported" -> result.success(true)
            "getState" -> {
                updateTicker()
                result.success(buildCurrentStatePayload())
            }
            "loadAndPlay" -> handleLoadAndPlay(call, result)
            "play" -> {
                val player = ensurePlayer()
                if (hasLoadedMedia && player.playbackState != Player.STATE_IDLE) {
                    player.play()
                }
                updateTicker()
                emitCurrentState()
                result.success(null)
            }
            "pause" -> {
                exoPlayer?.pause()
                stopTicker()
                emitCurrentState()
                result.success(null)
            }
            "stop" -> {
                stopTicker()
                suppressStateEmit = true
                try {
                    exoPlayer?.let { player ->
                        player.stop()
                        player.clearMediaItems()
                    }
                } finally {
                    suppressStateEmit = false
                }
                hasLoadedMedia = false
                hasReachedReadyForCurrentMedia = false
                lastKnownPositionMs = 0L
                lastErrorMessage = null
                lastHttpStatusCode = null
                lastErrorCode = null
                lastErrorRecoverable = false
                emitSnapshot(
                    status = "idle",
                    positionMs = 0L,
                    bufferedMs = 0L,
                    durationMs = 0L,
                    errorMessage = null,
                    httpStatusCode = null,
                    errorCode = null,
                    isRecoverableSourceError = false,
                    hasLoadedMedia = false,
                )
                result.success(null)
            }
            "seekTo" -> {
                val posMs = (call.argument<Number>("positionMs")?.toLong() ?: 0L).coerceAtLeast(0L)
                lastKnownPositionMs = posMs
                val player = ensurePlayer()
                player.seekTo(posMs)
                emitCurrentState(positionOverrideMs = posMs)
                result.success(null)
            }
            "setVolume" -> {
                val volume = (call.argument<Number>("volume")?.toFloat() ?: 1f).coerceIn(0f, 1f)
                ensurePlayer().volume = volume
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    @OptIn(UnstableApi::class)
    private fun ensurePlayer(): ExoPlayer {
        exoPlayer?.let { return it }

        val factory = DefaultHttpDataSource.Factory()
            .setAllowCrossProtocolRedirects(true)
            .setConnectTimeoutMs(CONNECT_TIMEOUT_MS)
            .setReadTimeoutMs(READ_TIMEOUT_MS)
        httpDataSourceFactory = factory

        val audioAttributes = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()

        val player = ExoPlayer.Builder(appContext)
            .setAudioAttributes(audioAttributes, /* handleAudioFocus = */ true)
            .setHandleAudioBecomingNoisy(true)
            .build()
        player.addListener(playerListener)
        exoPlayer = player

        mediaSession?.release()
        mediaSession = MediaSession.Builder(appContext, player)
            .setId(MEDIA_SESSION_ID)
            .build()

        return player
    }

    @OptIn(UnstableApi::class)
    private fun handleLoadAndPlay(call: MethodCall, result: MethodChannel.Result) {
        val url = call.argument<String>("url")?.trim()
        if (url.isNullOrEmpty()) {
            result.error("INVALID_URL", "Stream URL must not be empty", null)
            return
        }

        val startPositionMs = (call.argument<Number>("startPositionMs")?.toLong() ?: 0L)
            .coerceAtLeast(0L)
        val autoPlay = call.argument<Boolean>("autoPlay") ?: true
        val mimeType = call.argument<String>("mimeType")?.trim()?.takeIf { it.isNotEmpty() }
        val rawHeaders = call.argument<Map<*, *>>("headers")
        val rawMetadata = call.argument<Map<*, *>>("metadata")

        val player = ensurePlayer()
        val factory = requireNotNull(httpDataSourceFactory)

        val cleanHeaders = LinkedHashMap<String, String>()
        var userAgent: String? = null
        rawHeaders?.forEach { (rawKey, rawValue) ->
            val key = (rawKey as? String)?.trim()
            val value = (rawValue as? String)?.trim()
            if (!key.isNullOrEmpty() && !value.isNullOrEmpty()) {
                if (key.equals("User-Agent", ignoreCase = true)) {
                    userAgent = value
                } else {
                    cleanHeaders[key] = value
                }
            }
        }
        factory.setUserAgent(userAgent)
        factory.setDefaultRequestProperties(cleanHeaders)

        val metadataBuilder = MediaMetadata.Builder()
        if (rawMetadata != null) {
            (rawMetadata["title"] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                metadataBuilder.setTitle(it)
            }
            (rawMetadata["artist"] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                metadataBuilder.setArtist(it)
            }
            (rawMetadata["album"] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                metadataBuilder.setAlbumTitle(it)
            }
            (rawMetadata["artworkUrl"] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                metadataBuilder.setArtworkUri(Uri.parse(it))
            }
            (rawMetadata["durationMs"] as? Number)?.toLong()?.takeIf { it > 0L }?.let {
                metadataBuilder.setDurationMs(it)
            }
        }

        val mediaItemBuilder = MediaItem.Builder()
            .setUri(Uri.parse(url))
            .setMediaMetadata(metadataBuilder.build())
        if (mimeType != null) {
            mediaItemBuilder.setMimeType(mimeType)
        }

        val mediaSource = ProgressiveMediaSource.Factory(factory)
            .createMediaSource(mediaItemBuilder.build())

        suppressStateEmit = true
        try {
            if (lastErrorMessage != null || player.playerError != null) {
                player.stop()
                player.clearMediaItems()
            }
            hasLoadedMedia = true
            hasReachedReadyForCurrentMedia = false
            lastKnownPositionMs = startPositionMs
            lastErrorMessage = null
            lastHttpStatusCode = null
            lastErrorCode = null
            lastErrorRecoverable = false

            player.setMediaSource(mediaSource, startPositionMs)
            player.prepare()
            player.playWhenReady = autoPlay
            if (autoPlay) {
                player.play()
            }
        } finally {
            suppressStateEmit = false
        }

        emitSnapshot(
            status = "loading",
            positionMs = startPositionMs,
            bufferedMs = 0L,
            durationMs = resolveDurationMs(player),
            errorMessage = null,
            httpStatusCode = null,
            errorCode = null,
            isRecoverableSourceError = false,
            hasLoadedMedia = true,
        )
        if (autoPlay) {
            startTicker()
        } else {
            stopTicker()
        }
        result.success(null)
    }

    private fun shouldTick(player: ExoPlayer): Boolean {
        if (!hasLoadedMedia || lastErrorMessage != null) return false
        return player.isPlaying || player.playbackState == Player.STATE_BUFFERING
    }

    private fun startTicker() {
        if (tickerRunning) return
        tickerRunning = true
        mainHandler.postDelayed(positionTicker, POSITION_TICK_MS)
    }

    private fun stopTicker() {
        tickerRunning = false
        mainHandler.removeCallbacks(positionTicker)
    }

    private fun updateTicker() {
        val player = exoPlayer
        if (player != null && shouldTick(player)) {
            startTicker()
        } else {
            stopTicker()
        }
    }

    private fun buildCurrentStatePayload(positionOverrideMs: Long? = null): Map<String, Any?> {
        val player = exoPlayer
        if (player == null) {
            return buildSnapshotPayload(
                status = if (lastErrorMessage != null) "error" else "idle",
                positionMs = 0L,
                bufferedMs = 0L,
                durationMs = 0L,
                errorMessage = lastErrorMessage,
                httpStatusCode = lastHttpStatusCode,
                errorCode = lastErrorCode,
                isRecoverableSourceError = lastErrorRecoverable,
                hasLoadedMedia = false,
            )
        }

        val status = when {
            lastErrorMessage != null -> "error"
            !hasLoadedMedia || player.playbackState == Player.STATE_IDLE -> "idle"
            player.playbackState == Player.STATE_ENDED -> "ended"
            player.playbackState == Player.STATE_BUFFERING ->
                if (!hasReachedReadyForCurrentMedia) "loading" else "buffering"
            player.playbackState == Player.STATE_READY && player.isPlaying -> "playing"
            else -> "paused"
        }

        val currentPlayerPos = player.currentPosition.coerceAtLeast(0L)
        if (currentPlayerPos > 0L) {
            lastKnownPositionMs = currentPlayerPos
        }
        val positionMs = (positionOverrideMs ?: currentPlayerPos).coerceAtLeast(0L)
        val bufferedMs = player.bufferedPosition.coerceAtLeast(0L)
        val durationMs = resolveDurationMs(player)
        val loaded = hasLoadedMedia && player.playbackState != Player.STATE_IDLE

        return buildSnapshotPayload(
            status = status,
            positionMs = positionMs,
            bufferedMs = bufferedMs,
            durationMs = durationMs,
            errorMessage = lastErrorMessage,
            httpStatusCode = lastHttpStatusCode,
            errorCode = lastErrorCode,
            isRecoverableSourceError = lastErrorRecoverable,
            hasLoadedMedia = loaded,
        )
    }

    private fun emitCurrentState(positionOverrideMs: Long? = null) {
        if (suppressStateEmit) return
        val payload = buildCurrentStatePayload(positionOverrideMs)
        if (Looper.myLooper() == Looper.getMainLooper()) {
            eventSink?.success(payload)
        } else {
            mainHandler.post { eventSink?.success(payload) }
        }
    }

    private fun resolveDurationMs(player: ExoPlayer): Long {
        val raw = player.duration
        return if (raw == C.TIME_UNSET || raw < 0L) 0L else raw
    }

    private fun buildSnapshotPayload(
        status: String,
        positionMs: Long,
        bufferedMs: Long,
        durationMs: Long,
        errorMessage: String?,
        httpStatusCode: Int?,
        errorCode: String?,
        isRecoverableSourceError: Boolean,
        hasLoadedMedia: Boolean,
    ): Map<String, Any?> = mapOf(
        "status" to status,
        "positionMs" to positionMs.coerceAtLeast(0L),
        "bufferedMs" to bufferedMs.coerceAtLeast(0L),
        "durationMs" to durationMs.coerceAtLeast(0L),
        "errorMessage" to errorMessage,
        "httpStatusCode" to httpStatusCode,
        "errorCode" to errorCode,
        "isRecoverableSourceError" to isRecoverableSourceError,
        "hasLoadedMedia" to hasLoadedMedia,
    )

    private fun emitSnapshot(
        status: String,
        positionMs: Long,
        bufferedMs: Long,
        durationMs: Long,
        errorMessage: String?,
        httpStatusCode: Int?,
        errorCode: String? = null,
        isRecoverableSourceError: Boolean = false,
        hasLoadedMedia: Boolean = this.hasLoadedMedia,
    ) {
        val payload = buildSnapshotPayload(
            status = status,
            positionMs = positionMs,
            bufferedMs = bufferedMs,
            durationMs = durationMs,
            errorMessage = errorMessage,
            httpStatusCode = httpStatusCode,
            errorCode = errorCode,
            isRecoverableSourceError = isRecoverableSourceError,
            hasLoadedMedia = hasLoadedMedia,
        )
        if (Looper.myLooper() == Looper.getMainLooper()) {
            eventSink?.success(payload)
        } else {
            mainHandler.post { eventSink?.success(payload) }
        }
    }

    private fun isRecoverableSourceError(error: PlaybackException, httpStatusCode: Int?): Boolean {
        if (httpStatusCode != null) {
            return httpStatusCode == 400 ||
                httpStatusCode == 403 ||
                httpStatusCode == 404 ||
                httpStatusCode == 408 ||
                httpStatusCode == 410 ||
                httpStatusCode == 429 ||
                httpStatusCode in 500..599
        }
        val code = error.errorCode
        return code in 1000..1004 ||
            code in 2000..2999 ||
            code in 3000..3004 ||
            code in 4000..4006 ||
            code in 5000..5005
    }

    @OptIn(UnstableApi::class)
    private fun extractHttpStatusCode(error: PlaybackException): Int? {
        var current: Throwable? = error
        var depth = 0
        while (current != null && depth < MAX_CAUSE_DEPTH) {
            if (current is HttpDataSource.InvalidResponseCodeException) {
                return current.responseCode
            }
            val next = current.cause
            if (next === current) break
            current = next
            depth++
        }
        return null
    }

    private fun formatSafeErrorMessage(error: PlaybackException, httpStatusCode: Int?): String {
        if (httpStatusCode != null) {
            val reason = when (httpStatusCode) {
                400 -> "Invalid stream request"
                403 -> "Stream access denied"
                404 -> "Stream not found"
                410 -> "Stream expired"
                429 -> "Too many requests"
                else -> "Stream request failed"
            }
            return "HTTP $httpStatusCode: $reason"
        }
        return "Audio playback error (${error.errorCodeName})"
    }

    fun release() {
        stopTicker()
        eventSink = null
        methodChannel?.setMethodCallHandler(null)
        methodChannel = null
        eventChannel?.setStreamHandler(null)
        eventChannel = null
        mediaSession?.release()
        mediaSession = null
        exoPlayer?.let { player ->
            player.removeListener(playerListener)
            player.release()
        }
        exoPlayer = null
        httpDataSourceFactory = null
        hasLoadedMedia = false
        hasReachedReadyForCurrentMedia = false
        lastKnownPositionMs = 0L
        lastErrorMessage = null
        lastHttpStatusCode = null
        lastErrorCode = null
        lastErrorRecoverable = false
    }
}
