package com.flumusic.app

object NativeAudioBridge {
    const val CMD_PLAY = 0
    const val CMD_PAUSE = 1
    const val CMD_NEXT = 2
    const val CMD_PREVIOUS = 3
    const val CMD_BECOMING_NOISY = 4
    const val CMD_FOCUS_LOST = 5
    const val CMD_FOCUS_DUCK = 6
    const val CMD_FOCUS_GAIN = 7

    private val loaded: Boolean

    init {
        loaded = try {
            System.loadLibrary("flumusic_ffi")
            true
        } catch (_: UnsatisfiedLinkError) {
            false
        }
    }

    private external fun nativeDispatchBackgroundCommand(command: Int): Int

    fun dispatch(command: Int): Int =
        if (loaded) nativeDispatchBackgroundCommand(command) else -2
}
