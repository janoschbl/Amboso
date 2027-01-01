package io.github.janoschbl.amboso

/** The way into Rust, see crates/mobile/src/android.rs. Everything but [start] blocks. */
object Native {
    init {
        System.loadLibrary("amboso_mobile")
    }

    @JvmStatic external fun start(folder: String, german: Boolean)

    @JvmStatic external fun call(name: String, args: String): String

    @JvmStatic external fun picture(url: String): ByteArray?

    /** Rust has renewed a login. The old one is worthless from here on. */
    @JvmStatic
    fun keep(key: String, tokens: String) = Vault.renew(key, tokens)
}
