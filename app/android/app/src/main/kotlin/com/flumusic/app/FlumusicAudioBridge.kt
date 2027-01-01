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
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.cache.CacheDataSink
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.hls.HlsMediaSource
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.session.MediaSession
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.IOException
import java.net.Inet4Address
import java.net.InetAddress
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.math.min
import okhttp3.ConnectionPool
import okhttp3.Dns
import okhttp3.OkHttpClient

class FlumusicAudioBridge(private val appContext: Context) {
    companion object {
        const val METHOD_CHANNEL = "com.flumusic.app/audio_engine"
        const val EVENT_CHANNEL = "com.flumusic.app/audio_engine_events"
        private const val TAG = "FlumusicAudioBridge"
        private const val MEDIA_SESSION_ID = "flumusic_media3_session"
        private const val CONNECT_TIMEOUT_SEC = 10L
        private const val READ_TIMEOUT_SEC = 15L
        private const val POSITION_TICK_MS = 100L
        private const val MAX_CAUSE_DEPTH = 12
        private const val CHUNK_SIZE_512_KIB = 512L * 1024L
        private const val CHUNK_SIZE_1_MIB = 1024L * 1024L
        private const val DEFAULT_AUDIO_CACHE_LIMIT_BYTES = 512L * 1024L * 1024L
        private const val AUDIO_CACHE_DIR_NAME = "audio_cache"

        private val ipv4Dns = object : Dns {
            override fun lookup(hostname: String): List<InetAddress> {
                val all = Dns.SYSTEM.lookup(hostname)
                val ipv4 = all.filterIsInstance<Inet4Address>()
                return if (ipv4.isNotEmpty()) ipv4 else all
            }
        }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var methodChannel: MethodChannel? = null
    private var eventChannel: EventChannel? = null
    private var eventSink: EventChannel.EventSink? = null

    private val sharedConnectionPool = ConnectionPool(5, 5, TimeUnit.MINUTES)
    private val autoOkHttpClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectionPool(sharedConnectionPool)
            .connectTimeout(CONNECT_TIMEOUT_SEC, TimeUnit.SECONDS)
            .readTimeout(READ_TIMEOUT_SEC, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .build()
    }
    private val ipv4OkHttpClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectionPool(sharedConnectionPool)
            .dns(ipv4Dns)
            .connectTimeout(CONNECT_TIMEOUT_SEC, TimeUnit.SECONDS)
            .readTimeout(READ_TIMEOUT_SEC, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .build()
    }
    private var exoPlayer: ExoPlayer? = null
    private var mediaSession: MediaSession? = null
    @OptIn(UnstableApi::class)
    private val eqAudioProcessor = FlumusicEqAudioProcessor()
    @OptIn(UnstableApi::class)
    @Volatile
    private var audioCache: SimpleCache? = null
    @OptIn(UnstableApi::class)
    private var cacheDbProvider: StandaloneDatabaseProvider? = null
    private val cacheLock = Any()
    private val cacheInitExecutor = Executors.newSingleThreadExecutor()
    @Volatile
    private var isReleased = false
    private var audioCacheLimitBytes: Long = DEFAULT_AUDIO_CACHE_LIMIT_BYTES

    private var hasLoadedMedia = false
    private var hasReachedReadyForCurrentMedia = false
    private var lastKnownPositionMs = 0L
    private var lastErrorMessage: String? = null
    private var lastHttpStatusCode: Int? = null
    private var lastErrorCode: String? = null
    private var lastErrorRecoverable = false
    private var tickerRunning = false
    private var suppressStateEmit = false
    private var userVolume: Float = 1f
    private var isFadingOut = false
    private var fadeOutRunnable: Runnable? = null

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
        // Pre-warm SimpleCache off the Android main thread so the first play tap
        // never blocks on SQLite/filesystem cache indexing.
        warmUpAudioCacheAsync()
    }

    private fun warmUpAudioCacheAsync() {
        if (isReleased || cacheInitExecutor.isShutdown) return
        try {
            cacheInitExecutor.execute { ensureAudioCache() }
        } catch (_: Throwable) {
            // Ignore rejected task if bridge is shutting down.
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
                cancelFadeOutInternal(restoreVolume = true)
                val player = ensurePlayer()
                if (hasLoadedMedia && player.playbackState != Player.STATE_IDLE) {
                    player.play()
                }
                updateTicker()
                emitCurrentState()
                result.success(null)
            }
            "pause" -> {
                cancelFadeOutInternal(restoreVolume = true)
                exoPlayer?.pause()
                stopTicker()
                emitCurrentState()
                result.success(null)
            }
            "stop" -> {
                cancelFadeOutInternal(restoreVolume = true)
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
                cancelFadeOutInternal(restoreVolume = false)
                userVolume = volume
                ensurePlayer().volume = volume
                result.success(null)
            }
            "fadeOutAndPause" -> {
                val durationMs =
                    (call.argument<Number>("durationMs")?.toLong() ?: 12_000L)
                        .coerceIn(1_000L, 60_000L)
                startFadeOutAndPause(durationMs)
                result.success(null)
            }
            "cancelFadeOut" -> {
                cancelFadeOutInternal(restoreVolume = true)
                result.success(null)
            }
            "setEqConfig", "applyEqProfile" -> {
                handleSetEqConfig(call, result)
            }
            "getAudioCacheStats" -> {
                val cacheDir = File(appContext.noBackupFilesDir, AUDIO_CACHE_DIR_NAME)
                val usedBytes = computeDirectorySizeBytes(cacheDir)
                result.success(
                    mapOf(
                        "usedBytes" to usedBytes,
                        "limitBytes" to audioCacheLimitBytes,
                    ),
                )
            }
            "clearAudioCache" -> {
                val cleared = clearAudioCacheDir()
                result.success(cleared)
            }
            "setAudioCacheLimitMb" -> {
                val mb = (call.argument<Number>("limitMb")?.toLong() ?: 512L).coerceIn(64L, 4096L)
                val nextBytes = mb * 1024L * 1024L
                if (nextBytes != audioCacheLimitBytes) {
                    audioCacheLimitBytes = nextBytes
                    releaseAudioCache()
                    warmUpAudioCacheAsync()
                }
                result.success(audioCacheLimitBytes)
            }
            else -> result.notImplemented()
        }
    }

    @OptIn(UnstableApi::class)
    private fun ensureAudioCache(): SimpleCache? {
        if (isReleased) return null
        audioCache?.let { return it }
        synchronized(cacheLock) {
            if (isReleased) return null
            audioCache?.let { return it }
            return try {
                val cacheDir = File(appContext.noBackupFilesDir, AUDIO_CACHE_DIR_NAME)
                if (!cacheDir.exists()) {
                    cacheDir.mkdirs()
                }
                val dbProvider = cacheDbProvider ?: StandaloneDatabaseProvider(appContext).also {
                    cacheDbProvider = it
                }
                val evictor = LeastRecentlyUsedCacheEvictor(audioCacheLimitBytes)
                SimpleCache(cacheDir, evictor, dbProvider).also { audioCache = it }
            } catch (t: Throwable) {
                Log.w(TAG, "SimpleCache initialization failed; continuing without disk cache", t)
                null
            }
        }
    }

    @OptIn(UnstableApi::class)
    private fun releaseAudioCache() {
        synchronized(cacheLock) {
            try {
                audioCache?.release()
            } catch (t: Throwable) {
                Log.w(TAG, "SimpleCache release failed", t)
            } finally {
                audioCache = null
            }
        }
    }

    private fun clearAudioCacheDir(): Long {
        val cacheDir = File(appContext.noBackupFilesDir, AUDIO_CACHE_DIR_NAME)
        val beforeBytes = computeDirectorySizeBytes(cacheDir)
        releaseAudioCache()
        try {
            if (cacheDir.exists()) {
                cacheDir.deleteRecursively()
            }
        } catch (t: Throwable) {
            Log.w(TAG, "Failed clearing audio cache directory", t)
        }
        warmUpAudioCacheAsync()
        return beforeBytes
    }

    private fun computeDirectorySizeBytes(dir: File): Long {
        if (!dir.exists()) return 0L
        var total = 0L
        dir.walkTopDown().forEach { file ->
            if (file.isFile) {
                total += file.length()
            }
        }
        return total
    }

    @OptIn(UnstableApi::class)
    private fun ensurePlayer(): ExoPlayer {
        exoPlayer?.let { return it }

        val audioAttributes = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()

        val renderersFactory = object : DefaultRenderersFactory(appContext) {
            override fun buildAudioSink(
                context: Context,
                enableFloatOutput: Boolean,
                enableAudioTrackPlaybackParams: Boolean,
            ): AudioSink {
                return DefaultAudioSink.Builder(context)
                    .setEnableFloatOutput(enableFloatOutput)
                    .setEnableAudioTrackPlaybackParams(enableAudioTrackPlaybackParams)
                    .setAudioProcessors(arrayOf(eqAudioProcessor))
                    .build()
            }
        }

        val player = ExoPlayer.Builder(appContext, renderersFactory)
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
    private fun handleSetEqConfig(call: MethodCall, result: MethodChannel.Result) {
        val enabled = call.argument<Boolean>("enabled") ?: false
        val preampDb = call.argument<Number>("preampDb")?.toDouble() ?: 0.0
        val limiterEnabled = call.argument<Boolean>("limiterEnabled") ?: true
        val rawBands = call.argument<List<*>>("bands") ?: emptyList<Any>()
        val bands = ArrayList<FlumusicEqAudioProcessor.EqBandConfig>(minOf(rawBands.size, FlumusicEqAudioProcessor.MAX_BANDS))
        for (entry in rawBands) {
            val map = entry as? Map<*, *> ?: continue
            val bandEnabled = map["enabled"] as? Boolean ?: true
            if (!bandEnabled) continue
            val filterTypeStr = (map["filterType"] as? String)?.trim()?.lowercase() ?: "peaking"
            val filterType = when (filterTypeStr) {
                "lowshelf", "ls", "lsc" -> FlumusicEqAudioProcessor.TYPE_LOW_SHELF
                "highshelf", "hs", "hsc" -> FlumusicEqAudioProcessor.TYPE_HIGH_SHELF
                "lowpass", "lp", "lpq" -> FlumusicEqAudioProcessor.TYPE_LOW_PASS
                "highpass", "hp", "hpq" -> FlumusicEqAudioProcessor.TYPE_HIGH_PASS
                else -> FlumusicEqAudioProcessor.TYPE_PEAKING
            }
            val freqHz = (map["freqHz"] as? Number)?.toDouble() ?: 1_000.0
            val gainDb = (map["gainDb"] as? Number)?.toDouble() ?: 0.0
            val q = (map["q"] as? Number)?.toDouble() ?: 0.707
            bands.add(FlumusicEqAudioProcessor.EqBandConfig(filterType, freqHz, gainDb, q))
        }
        eqAudioProcessor.applyConfig(
            enabled = enabled,
            preampDb = preampDb,
            limiterEnabled = limiterEnabled,
            bands = bands,
        )
        result.success(null)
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
        val ipMode = call.argument<String>("ipMode")?.trim()?.lowercase() ?: "auto"
        val winningClient = call.argument<String>("winningClient")?.trim()?.uppercase()
        val rawHeaders = call.argument<Map<*, *>>("headers")
        val rawMetadata = call.argument<Map<*, *>>("metadata")

        val player = ensurePlayer()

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

        val trackCacheKey = (rawMetadata?.get("trackId") as? String)
            ?.trim()
            ?.takeIf { it.isNotEmpty() }

        val parsedUri = if (url.startsWith("/")) Uri.fromFile(File(url)) else Uri.parse(url)
        val mediaItemBuilder = MediaItem.Builder()
            .setUri(parsedUri)
            .setMediaMetadata(metadataBuilder.build())
        if (mimeType != null) {
            mediaItemBuilder.setMimeType(mimeType)
        }
        if (trackCacheKey != null && !url.contains(".m3u8", ignoreCase = true) && !url.contains("/manifest/hls_", ignoreCase = true)) {
            mediaItemBuilder.setCustomCacheKey("track:$trackCacheKey")
        }
        val mediaItem = mediaItemBuilder.build()

        val isLocalFile = parsedUri.scheme.equals("file", ignoreCase = true) || url.startsWith("/")
        val isHls = mimeType.equals("application/x-mpegURL", ignoreCase = true) ||
            url.contains(".m3u8", ignoreCase = true) ||
            url.contains("/manifest/hls_", ignoreCase = true)

        val mediaSource = if (isLocalFile) {
            ProgressiveMediaSource.Factory(DefaultDataSource.Factory(appContext))
                .createMediaSource(mediaItem)
        } else {
            val httpClient = if (ipMode == "force_ipv4") ipv4OkHttpClient else autoOkHttpClient
            val okHttpFactory = OkHttpDataSource.Factory(httpClient)
                .setUserAgent(userAgent)
                .setDefaultRequestProperties(cleanHeaders)
            if (isHls) {
                HlsMediaSource.Factory(okHttpFactory)
                    .createMediaSource(mediaItem)
            } else {
                val chunkSizeBytes = if (winningClient == "ANDROID_VR" || winningClient == "TVHTML5_SIMPLY") {
                    CHUNK_SIZE_512_KIB
                } else {
                    CHUNK_SIZE_1_MIB
                }
                val chunkedFactory = ChunkedDataSource.Factory(okHttpFactory, chunkSizeBytes)
                // Use SimpleCache immediately if background warm-up already finished;
                // never block the UI thread if warm-up is still scanning disk.
                val readyCache = audioCache
                val dataSourceFactory: DataSource.Factory = readyCache?.let { cache ->
                    CacheDataSource.Factory()
                        .setCache(cache)
                        .setUpstreamDataSourceFactory(chunkedFactory)
                        .setCacheWriteDataSinkFactory(
                            CacheDataSink.Factory()
                                .setCache(cache)
                                .setFragmentSize(CacheDataSink.DEFAULT_FRAGMENT_SIZE),
                        )
                        .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
                } ?: chunkedFactory
                ProgressiveMediaSource.Factory(dataSourceFactory)
                    .createMediaSource(mediaItem)
            }
        }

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

    private fun startFadeOutAndPause(durationMs: Long) {
        cancelFadeOutInternal(restoreVolume = false)
        val player = exoPlayer ?: return
        val startVolume = player.volume.coerceIn(0f, 1f)
        userVolume = if (startVolume > 0f) startVolume else userVolume
        val startedAtMs = android.os.SystemClock.elapsedRealtime()
        isFadingOut = true
        val stepRunnable = object : Runnable {
            override fun run() {
                if (isReleased || !isFadingOut) return
                val activePlayer = exoPlayer ?: run {
                    isFadingOut = false
                    fadeOutRunnable = null
                    return
                }
                val elapsed = android.os.SystemClock.elapsedRealtime() - startedAtMs
                val fraction = (elapsed.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f)
                activePlayer.volume = (startVolume * (1f - fraction)).coerceIn(0f, 1f)
                if (fraction >= 1f) {
                    isFadingOut = false
                    fadeOutRunnable = null
                    activePlayer.pause()
                    activePlayer.volume = userVolume
                    stopTicker()
                    emitCurrentState()
                } else {
                    mainHandler.postDelayed(this, 100L)
                }
            }
        }
        fadeOutRunnable = stepRunnable
        mainHandler.post(stepRunnable)
    }

    private fun cancelFadeOutInternal(restoreVolume: Boolean) {
        fadeOutRunnable?.let { mainHandler.removeCallbacks(it) }
        fadeOutRunnable = null
        val wasFading = isFadingOut
        isFadingOut = false
        if (restoreVolume && wasFading) {
            exoPlayer?.volume = userVolume
        }
    }

    fun release() {
        isReleased = true
        cancelFadeOutInternal(restoreVolume = false)
        stopTicker()
        cacheInitExecutor.shutdownNow()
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
        releaseAudioCache()
        cacheDbProvider = null
        hasLoadedMedia = false
        hasReachedReadyForCurrentMedia = false
        lastKnownPositionMs = 0L
        lastErrorMessage = null
        lastHttpStatusCode = null
        lastErrorCode = null
        lastErrorRecoverable = false
    }
}

/**
 * Bounded range-chunking [DataSource] for progressive `googlevideo.com` URLs carrying `clen`.
 *
 * Splits open-ended or large progressive reads into 512 KiB–1 MiB HTTP range requests to avoid
 * YouTube continuous-download throttling while exposing a seamless seekable stream to Media3.
 */
@UnstableApi
private class ChunkedDataSource(
    private val upstream: DataSource,
    private val chunkSizeBytes: Long,
) : BaseDataSource(/* isNetwork = */ true) {

    class Factory(
        private val upstreamFactory: DataSource.Factory,
        private val chunkSizeBytes: Long,
    ) : DataSource.Factory {
        override fun createDataSource(): DataSource =
            ChunkedDataSource(upstreamFactory.createDataSource(), chunkSizeBytes)
    }

    private var baseSpec: DataSpec? = null
    private var chunkingEnabled = false
    private var totalEndPosition = 0L
    private var nextReadPosition = 0L
    private var chunkBytesRemaining = 0L
    private var opened = false

    @Throws(IOException::class)
    override fun open(dataSpec: DataSpec): Long {
        transferInitializing(dataSpec)
        baseSpec = dataSpec
        val clen = parseClen(dataSpec.uri)
        if (clen == null || clen <= 0L || dataSpec.position >= clen) {
            chunkingEnabled = false
            val bytes = upstream.open(dataSpec)
            opened = true
            transferStarted(dataSpec)
            return bytes
        }

        val requestedEnd = if (dataSpec.length != C.LENGTH_UNSET.toLong()) {
            min(dataSpec.position + dataSpec.length, clen)
        } else {
            clen
        }
        val totalToRead = (requestedEnd - dataSpec.position).coerceAtLeast(0L)
        chunkingEnabled = true
        totalEndPosition = requestedEnd
        nextReadPosition = dataSpec.position
        chunkBytesRemaining = 0L

        if (totalToRead > 0L) {
            openNextChunk()
        }
        opened = true
        transferStarted(dataSpec)
        return totalToRead
    }

    @Throws(IOException::class)
    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (!chunkingEnabled) {
            val bytesRead = upstream.read(buffer, offset, length)
            if (bytesRead > 0) bytesTransferred(bytesRead)
            return bytesRead
        }

        while (true) {
            if (nextReadPosition >= totalEndPosition) {
                return C.RESULT_END_OF_INPUT
            }
            if (chunkBytesRemaining <= 0L) {
                upstream.close()
                openNextChunk()
            }
            val toRead = min(length.toLong(), chunkBytesRemaining).toInt()
            val bytesRead = upstream.read(buffer, offset, toRead)
            if (bytesRead == C.RESULT_END_OF_INPUT) {
                if (nextReadPosition >= totalEndPosition) {
                    return C.RESULT_END_OF_INPUT
                }
                chunkBytesRemaining = 0L
                continue
            }
            nextReadPosition += bytesRead
            chunkBytesRemaining -= bytesRead
            bytesTransferred(bytesRead)
            return bytesRead
        }
    }

    override fun getUri(): Uri? = upstream.uri ?: baseSpec?.uri

    override fun getResponseHeaders(): Map<String, List<String>> = upstream.responseHeaders

    @Throws(IOException::class)
    override fun close() {
        try {
            upstream.close()
        } finally {
            if (opened) {
                opened = false
                transferEnded()
            }
            baseSpec = null
            chunkingEnabled = false
            chunkBytesRemaining = 0L
        }
    }

    @Throws(IOException::class)
    private fun openNextChunk() {
        val spec = requireNotNull(baseSpec)
        val remaining = totalEndPosition - nextReadPosition
        val chunkLen = min(chunkSizeBytes, remaining)
        val chunkSpec = spec.buildUpon()
            .setPosition(nextReadPosition)
            .setLength(chunkLen)
            .build()
        upstream.open(chunkSpec)
        chunkBytesRemaining = chunkLen
    }

    private fun parseClen(uri: Uri): Long? {
        val raw = uri.getQueryParameter("clen")?.trim() ?: return null
        return raw.toLongOrNull()?.takeIf { it > 0L }
    }
}
