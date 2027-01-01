package io.github.janoschbl.amboso

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

/** Reads a picture about as large as it is shown, not as large as it was sent. */
fun decode(bytes: ByteArray, width: Int): Bitmap? {
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    if (options.outWidth <= 0) return null
    var sample = 1
    while (options.outWidth / (sample * 2) >= width) sample *= 2
    // A screenshot of a whole page is narrow and endless.
    while (options.outHeight / sample > 8000) sample *= 2
    options.inJustDecodeBounds = false
    options.inSampleSize = sample
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
}

object Pictures {
    private val ready = object : LruCache<String, ImageBitmap>(64 * 1024) {
        override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height / 256 + 1
    }
    private val loading = ConcurrentHashMap<String, Deferred<ImageBitmap?>>()
    private val few = Semaphore(6)
    private lateinit var folder: File

    fun open(cache: File) {
        folder = File(cache, "pictures").apply { mkdirs() }
    }

    /** From the phone if it is there, so that faces show at once and without a network. */
    fun bytes(url: String): ByteArray? {
        if (url.isEmpty()) return null
        val name = MessageDigest.getInstance("SHA-256").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }
        val file = File(folder, name)
        val kept = runCatching { file.takeIf { it.isFile }?.readBytes() }.getOrNull()
        if (kept != null && System.currentTimeMillis() - file.lastModified() < 7 * 86_400_000L) return kept
        val fresh = Native.picture(url) ?: return kept
        runCatching {
            val half = File.createTempFile("new", null, folder)
            half.writeBytes(fresh)
            half.renameTo(file)
        }
        return fresh
    }

    /** The oldest go first once there is more than 60 MB. */
    fun tidy() {
        var left = 60L * 1024 * 1024
        for (file in folder.listFiles().orEmpty().sortedByDescending { it.lastModified() }) {
            left -= file.length()
            if (left < 0) file.delete()
        }
    }

    fun forget() {
        folder.listFiles().orEmpty().forEach { it.delete() }
        ready.evictAll()
    }

    fun now(url: String, width: Int): ImageBitmap? = ready.get("$width $url")

    suspend fun load(url: String, width: Int): ImageBitmap? {
        val key = "$width $url"
        ready.get(key)?.let { return it }
        // Ten rows with the same person ask once.
        return loading.computeIfAbsent(key) {
            AmbosoApp.scope.async(Dispatchers.IO) {
                try {
                    few.withPermit { bytes(url) }
                        ?.let { decode(it, width) }
                        ?.asImageBitmap()
                        ?.also { ready.put(key, it) }
                } finally {
                    loading.remove(key)
                }
            }
        }.await()
    }
}

private val behind = listOf(0xFF9A4A22, 0xFF44606E, 0xFF8A3434, 0xFF4F6A3C, 0xFF6A4F7A, 0xFF2F6B63).map(::Color)

@Composable
fun Avatar(person: Person, size: Dp, modifier: Modifier = Modifier) {
    // A row may get another person. Then the old picture must not stay.
    val picture by key(person.avatar) {
        produceState(Pictures.now(person.avatar, 128)) {
            if (value == null && person.avatar.isNotEmpty()) value = Pictures.load(person.avatar, 128)
        }
    }
    Box(modifier.size(size).clip(CircleShape), Alignment.Center) {
        when (val image = picture) {
            null -> {
                val color = remember(person.login) { behind[Math.floorMod(person.login.hashCode(), behind.size)] }
                Box(Modifier.matchParentSize().background(color))
                Text(
                    person.login.take(1),
                    color = Color.White,
                    fontSize = (size.value * 0.45f).sp,
                    lineHeight = (size.value * 0.5f).sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
            else -> Image(image, null, Modifier.matchParentSize(), contentScale = ContentScale.Crop)
        }
    }
}
