package io.biro.cinema

object BiroNative {
    init {
        System.loadLibrary("biro_mobile_ffi")
    }

    @JvmStatic
    external fun nativeStartServer(
        dataDir: String,
        webRoot: String,
        preferredPort: Int,
        deviceName: String,
    ): Int

    @JvmStatic
    external fun nativeStartServerWithMigrationNonce(
        dataDir: String,
        webRoot: String,
        preferredPort: Int,
        deviceName: String,
        migrationNonce: String,
    ): Int

    @JvmStatic
    external fun nativeStopServer()
}
