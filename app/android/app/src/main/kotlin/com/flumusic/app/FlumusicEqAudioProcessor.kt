package com.flumusic.app

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tanh
import kotlin.math.withSign

/**
 * Real-time, zero-allocation parametric equalizer [AudioProcessor] for Media3 ExoPlayer.
 *
 * Implements 2nd-order RBJ Audio EQ Cookbook biquad filters in [Double] precision
 * (Direct Form II Transposed), preamp gain, and an optional smooth `tanh` soft limiter
 * engaging at `-0.5 dBFS`.
 */
@OptIn(UnstableApi::class)
class FlumusicEqAudioProcessor : BaseAudioProcessor() {

    companion object {
        const val MAX_BANDS = 16
        const val MAX_CHANNELS = 8
        private const val MIN_FREQ_HZ = 20.0
        private const val MAX_FREQ_HZ = 20_000.0
        private const val MIN_GAIN_DB = -24.0
        private const val MAX_GAIN_DB = 24.0
        private const val MIN_Q = 0.1
        private const val MAX_Q = 20.0
        private const val MIN_PREAMP_DB = -24.0
        private const val MAX_PREAMP_DB = 12.0
        private const val LIMITER_THRESHOLD_DB = -0.5
        private const val LIMITER_CEILING = 0.999_999
        private val LIMITER_THRESHOLD_LINEAR = 10.0.pow(LIMITER_THRESHOLD_DB / 20.0)
        private val LIMITER_HEADROOM = LIMITER_CEILING - LIMITER_THRESHOLD_LINEAR

        const val TYPE_PEAKING = 0
        const val TYPE_LOW_SHELF = 1
        const val TYPE_HIGH_SHELF = 2
        const val TYPE_LOW_PASS = 3
        const val TYPE_HIGH_PASS = 4
    }

    data class EqBandConfig(
        val filterType: Int,
        val freqHz: Double,
        val gainDb: Double,
        val q: Double,
    )

    data class EqConfig(
        val version: Long,
        val enabled: Boolean,
        val preampDb: Double,
        val limiterEnabled: Boolean,
        val bands: List<EqBandConfig>,
    )

    private val versionCounter = AtomicLong(0L)

    @Volatile
    private var pendingConfig: EqConfig = EqConfig(
        version = 0L,
        enabled = false,
        preampDb = 0.0,
        limiterEnabled = true,
        bands = emptyList(),
    )

    // Audio-thread local state (never allocated inside queueInput).
    private var seenVersion: Long = -1L
    private var activeEnabled: Boolean = false
    private var activeLimiterEnabled: Boolean = true
    private var activePreampLinear: Double = 1.0
    private var activeBandCount: Int = 0
    private var activeSampleRate: Int = 0
    private var activeTopologySig: Long = 0L

    private val b0 = DoubleArray(MAX_BANDS) { 1.0 }
    private val b1 = DoubleArray(MAX_BANDS)
    private val b2 = DoubleArray(MAX_BANDS)
    private val a1 = DoubleArray(MAX_BANDS)
    private val a2 = DoubleArray(MAX_BANDS)

    // Flattened per-channel state: index = channel * MAX_BANDS + band
    private val z1 = DoubleArray(MAX_CHANNELS * MAX_BANDS)
    private val z2 = DoubleArray(MAX_CHANNELS * MAX_BANDS)

    /**
     * Thread-safe live update called from the main/platform-channel thread.
     * Takes effect on the next [queueInput] call with zero allocations on the audio thread.
     */
    fun applyConfig(
        enabled: Boolean,
        preampDb: Double,
        limiterEnabled: Boolean,
        bands: List<EqBandConfig>,
    ) {
        val safePreamp = if (preampDb.isFinite()) preampDb.coerceIn(MIN_PREAMP_DB, MAX_PREAMP_DB) else 0.0
        val cleanBands = ArrayList<EqBandConfig>(minOf(bands.size, MAX_BANDS))
        for (band in bands) {
            if (cleanBands.size >= MAX_BANDS) break
            val f = if (band.freqHz.isFinite()) band.freqHz.coerceIn(MIN_FREQ_HZ, MAX_FREQ_HZ) else 1_000.0
            val g = if (band.gainDb.isFinite()) band.gainDb.coerceIn(MIN_GAIN_DB, MAX_GAIN_DB) else 0.0
            val q = if (band.q.isFinite()) band.q.coerceIn(MIN_Q, MAX_Q) else 0.707
            cleanBands.add(EqBandConfig(band.filterType, f, g, q))
        }
        val nextVersion = versionCounter.incrementAndGet()
        pendingConfig = EqConfig(
            version = nextVersion,
            enabled = enabled,
            preampDb = safePreamp,
            limiterEnabled = limiterEnabled,
            bands = cleanBands,
        )
    }

    override fun onConfigure(inputAudioFormat: AudioFormat): AudioFormat {
        val supportedEncoding = inputAudioFormat.encoding == C.ENCODING_PCM_16BIT ||
            inputAudioFormat.encoding == C.ENCODING_PCM_FLOAT
        if (!supportedEncoding || inputAudioFormat.channelCount <= 0 || inputAudioFormat.sampleRate <= 0) {
            throw AudioProcessor.UnhandledAudioFormatException(inputAudioFormat)
        }
        activeSampleRate = inputAudioFormat.sampleRate
        seenVersion = -1L
        return inputAudioFormat
    }

    override fun onFlush() {
        clearFilterStates()
    }

    override fun onReset() {
        clearFilterStates()
        seenVersion = -1L
        activeSampleRate = 0
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val remaining = inputBuffer.remaining()
        if (remaining == 0) return

        syncConfigIfNeeded()

        val outBuffer = replaceOutputBuffer(remaining)
        if (!activeEnabled) {
            outBuffer.put(inputBuffer)
            outBuffer.flip()
            return
        }

        val channels = inputAudioFormat.channelCount.coerceIn(1, MAX_CHANNELS)
        val bandCount = activeBandCount
        val preamp = activePreampLinear
        val limiter = activeLimiterEnabled

        when (inputAudioFormat.encoding) {
            C.ENCODING_PCM_16BIT -> {
                val frameCount = remaining / (2 * channels)
                for (f in 0 until frameCount) {
                    for (ch in 0 until channels) {
                        val rawSample = inputBuffer.short.toDouble() / 32768.0
                        val processed = processSample(rawSample, ch, bandCount, preamp, limiter)
                        val quantized = (processed * 32767.0).coerceIn(-32768.0, 32767.0).toInt().toShort()
                        outBuffer.putShort(quantized)
                    }
                }
                while (inputBuffer.hasRemaining()) {
                    outBuffer.put(inputBuffer.get())
                }
            }
            C.ENCODING_PCM_FLOAT -> {
                val frameCount = remaining / (4 * channels)
                for (f in 0 until frameCount) {
                    for (ch in 0 until channels) {
                        val rawSample = inputBuffer.float.toDouble()
                        val processed = processSample(rawSample, ch, bandCount, preamp, limiter)
                        outBuffer.putFloat(processed.toFloat())
                    }
                }
                while (inputBuffer.hasRemaining()) {
                    outBuffer.put(inputBuffer.get())
                }
            }
            else -> outBuffer.put(inputBuffer)
        }

        outBuffer.flip()
    }

    private fun syncConfigIfNeeded() {
        val cfg = pendingConfig
        val sr = inputAudioFormat.sampleRate
        if (cfg.version == seenVersion && sr == activeSampleRate) {
            return
        }
        seenVersion = cfg.version
        activeSampleRate = sr
        activeEnabled = cfg.enabled
        activeLimiterEnabled = cfg.limiterEnabled
        activePreampLinear = 10.0.pow(cfg.preampDb / 20.0)

        val count = minOf(cfg.bands.size, MAX_BANDS)
        var sig = 17L
        sig = sig * 31L + count.toLong()
        for (i in 0 until count) {
            val band = cfg.bands[i]
            sig = sig * 31L + band.filterType.toLong()
            computeBiquad(i, band, sr.toDouble())
        }
        activeBandCount = count
        if (sig != activeTopologySig) {
            activeTopologySig = sig
            clearFilterStates()
        }
    }

    private fun computeBiquad(index: Int, band: EqBandConfig, sampleRateHz: Double) {
        if (!sampleRateHz.isFinite() || sampleRateHz <= 0.0) {
            setIdentity(index)
            return
        }

        val maxFreq = maxOf(sampleRateHz * 0.495, MIN_FREQ_HZ)
        val freq = band.freqHz.coerceIn(MIN_FREQ_HZ, maxFreq)
        val q = band.q.coerceIn(MIN_Q, MAX_Q)
        val gainDb = band.gainDb.coerceIn(MIN_GAIN_DB, MAX_GAIN_DB)

        val a = 10.0.pow(gainDb / 40.0)
        val w0 = 2.0 * PI * freq / sampleRateHz
        val cosW0 = cos(w0)
        val sinW0 = sin(w0)
        val alpha = sinW0 / (2.0 * q)

        val nb0: Double
        val nb1: Double
        val nb2: Double
        val na0: Double
        val na1: Double
        val na2: Double

        when (band.filterType) {
            TYPE_PEAKING -> {
                nb0 = 1.0 + alpha * a
                nb1 = -2.0 * cosW0
                nb2 = 1.0 - alpha * a
                na0 = 1.0 + alpha / a
                na1 = -2.0 * cosW0
                na2 = 1.0 - alpha / a
            }
            TYPE_LOW_SHELF -> {
                val beta = 2.0 * sqrt(a) * alpha
                val aPlus = a + 1.0
                val aMinus = a - 1.0
                nb0 = a * (aPlus - aMinus * cosW0 + beta)
                nb1 = 2.0 * a * (aMinus - aPlus * cosW0)
                nb2 = a * (aPlus - aMinus * cosW0 - beta)
                na0 = aPlus + aMinus * cosW0 + beta
                na1 = -2.0 * (aMinus + aPlus * cosW0)
                na2 = aPlus + aMinus * cosW0 - beta
            }
            TYPE_HIGH_SHELF -> {
                val beta = 2.0 * sqrt(a) * alpha
                val aPlus = a + 1.0
                val aMinus = a - 1.0
                nb0 = a * (aPlus + aMinus * cosW0 + beta)
                nb1 = -2.0 * a * (aMinus + aPlus * cosW0)
                nb2 = a * (aPlus + aMinus * cosW0 - beta)
                na0 = aPlus - aMinus * cosW0 + beta
                na1 = 2.0 * (aMinus - aPlus * cosW0)
                na2 = aPlus - aMinus * cosW0 - beta
            }
            TYPE_LOW_PASS -> {
                val oneMinusCos = 1.0 - cosW0
                nb0 = oneMinusCos * 0.5
                nb1 = oneMinusCos
                nb2 = oneMinusCos * 0.5
                na0 = 1.0 + alpha
                na1 = -2.0 * cosW0
                na2 = 1.0 - alpha
            }
            TYPE_HIGH_PASS -> {
                val onePlusCos = 1.0 + cosW0
                nb0 = onePlusCos * 0.5
                nb1 = -onePlusCos
                nb2 = onePlusCos * 0.5
                na0 = 1.0 + alpha
                na1 = -2.0 * cosW0
                na2 = 1.0 - alpha
            }
            else -> {
                setIdentity(index)
                return
            }
        }

        if (!na0.isFinite() || abs(na0) < 1e-12) {
            setIdentity(index)
            return
        }

        val invA0 = 1.0 / na0
        val cb0 = nb0 * invA0
        val cb1 = nb1 * invA0
        val cb2 = nb2 * invA0
        val ca1 = na1 * invA0
        val ca2 = na2 * invA0

        if (cb0.isFinite() && cb1.isFinite() && cb2.isFinite() && ca1.isFinite() && ca2.isFinite()) {
            b0[index] = cb0
            b1[index] = cb1
            b2[index] = cb2
            a1[index] = ca1
            a2[index] = ca2
        } else {
            setIdentity(index)
        }
    }

    private fun setIdentity(index: Int) {
        b0[index] = 1.0
        b1[index] = 0.0
        b2[index] = 0.0
        a1[index] = 0.0
        a2[index] = 0.0
    }

    private fun processSample(
        input: Double,
        channel: Int,
        bandCount: Int,
        preamp: Double,
        limiterEnabled: Boolean,
    ): Double {
        var x = input * preamp
        val chOffset = channel * MAX_BANDS
        for (i in 0 until bandCount) {
            val stateIdx = chOffset + i
            val y = b0[i] * x + z1[stateIdx]
            var nz1 = b1[i] * x - a1[i] * y + z2[stateIdx]
            var nz2 = b2[i] * x - a2[i] * y
            if (abs(nz1) < 1e-15) nz1 = 0.0
            if (abs(nz2) < 1e-15) nz2 = 0.0
            z1[stateIdx] = nz1
            z2[stateIdx] = nz2
            x = y
        }
        if (limiterEnabled) {
            x = softLimit(x)
        }
        return if (x.isFinite()) x else 0.0
    }

    private fun softLimit(x: Double): Double {
        if (!x.isFinite()) return 0.0
        val absX = abs(x)
        if (absX <= LIMITER_THRESHOLD_LINEAR) return x
        val compressed = LIMITER_THRESHOLD_LINEAR +
            LIMITER_HEADROOM * tanh((absX - LIMITER_THRESHOLD_LINEAR) / LIMITER_HEADROOM)
        return compressed.withSign(x)
    }

    private fun clearFilterStates() {
        z1.fill(0.0)
        z2.fill(0.0)
    }
}
