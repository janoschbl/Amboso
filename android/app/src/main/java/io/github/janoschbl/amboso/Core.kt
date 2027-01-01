package io.github.janoschbl.amboso

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import java.util.Locale
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.decodeFromJsonElement

val german: Boolean = Locale.getDefault().language == "de"

fun t(de: String, en: String) = if (german) de else en

val json = Json {
    ignoreUnknownKeys = true
    classDiscriminator = "k"
}

class CoreError(message: String, val signedOut: Boolean) : Exception(message)

/** Asks Rust. Reading the answer happens in the background as well. */
object Core {
    @Serializable
    private class Answer(
        val ok: JsonElement = JsonNull,
        val error: String? = null,
        @SerialName("signed_out") val signedOut: Boolean = false,
    )

    fun args(vararg pairs: Pair<String, Any>) = JsonObject(
        pairs.associate { (name, value) ->
            name to when (value) {
                is Number -> JsonPrimitive(value)
                is Boolean -> JsonPrimitive(value)
                else -> JsonPrimitive(value.toString())
            }
        },
    )

    fun raw(name: String, args: String): JsonElement {
        val answer = json.decodeFromString<Answer>(Native.call(name, args))
        answer.error?.let { throw CoreError(it, answer.signedOut) }
        return answer.ok
    }

    suspend inline fun <reified T> ask(name: String, vararg args: Pair<String, Any>): T =
        withContext(Dispatchers.IO) { json.decodeFromJsonElement<T>(raw(name, args(*args).toString())) }

    suspend fun tell(name: String, vararg args: Pair<String, Any>) {
        withContext(Dispatchers.IO) { raw(name, args(*args).toString()) }
    }

    /** What the last [ask] with the same arguments gave, from the disk. */
    suspend inline fun <reified T : Any> kept(name: String, vararg args: Pair<String, Any>): T? =
        withContext(Dispatchers.IO) {
            // An older version of the app may have written something else.
            runCatching { json.decodeFromJsonElement<T?>(raw("kept/$name", args(*args).toString())) }.getOrNull()
        }
}

/** The logins, encrypted with a key that never leaves the phone's key store. */
object Vault {
    private const val ALIAS = "logins"
    private lateinit var store: SharedPreferences

    fun open(context: Context) {
        store = context.getSharedPreferences("vault", Context.MODE_PRIVATE)
    }

    private fun secret(): SecretKey {
        val keys = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keys.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec) }
            .generateKey()
    }

    private fun read(): List<Account> = runCatching {
        val bytes = Base64.decode(store.getString("logins", null) ?: return emptyList(), Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, secret(), GCMParameterSpec(128, bytes, 0, 12))
        json.decodeFromString<List<Account>>(String(cipher.doFinal(bytes, 12, bytes.size - 12)))
    }.getOrDefault(emptyList())

    private fun write(accounts: List<Account>) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, secret())
        val bytes = cipher.iv + cipher.doFinal(json.encodeToString(accounts).toByteArray())
        // Not apply(): a refresh token works once, so the new one has to be safe before it is used.
        store.edit().putString("logins", Base64.encodeToString(bytes, Base64.NO_WRAP)).commit()
    }

    /** The one in use comes first. */
    @Synchronized
    fun accounts(): List<Account> = read()

    @Synchronized
    fun use(account: Account) = write(listOf(account) + read().filter { it.key != account.key })

    @Synchronized
    fun forget(key: String) = write(read().filter { it.key != key })

    @Synchronized
    fun renew(key: String, tokens: String) {
        val fresh = json.parseToJsonElement(tokens)
        write(read().map { if (it.key == key) it.copy(tokens = fresh) else it })
    }
}
