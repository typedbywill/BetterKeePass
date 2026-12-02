package app.betterkeepass.data

import android.content.Context
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.util.concurrent.TimeUnit

/**
 * Loads site icons for entries. Only used when the user has enabled favicons in settings:
 * every fetch tells the entry's own site that the vault holds that entry.
 *
 * Mirrors the desktop app: public domains only, size-capped, text/html responses rejected,
 * a disk cache, and a 24h back-off for sites that have no usable icon.
 */
object FaviconLoader {
    private const val MAX_BYTES = 256 * 1024
    private const val MAX_PIXELS = 512 * 512
    private const val MISS_TTL_MS = 24L * 60 * 60 * 1000
    private val CANDIDATE_PATHS = listOf("favicon.ico", "apple-touch-icon.png", "favicon.png")

    private val memory = LruCache<String, ImageBitmap>(64)

    /** Keeps a long list from opening dozens of connections at once. */
    @OptIn(ExperimentalCoroutinesApi::class)
    private val dispatcher = Dispatchers.IO.limitedParallelism(4)

    private val client: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .callTimeout(4, TimeUnit.SECONDS)
            .build()
    }

    /** Null when the URL has no public host, or the site has no icon Android can decode. */
    suspend fun load(context: Context, rawUrl: String): ImageBitmap? {
        val host = publicHostOf(rawUrl) ?: return null
        val cacheDir = context.cacheDir
        return withContext(dispatcher) { resolve(cacheDir, host) }
    }

    private fun resolve(cacheDir: File, host: String): ImageBitmap? {
        memory[host]?.let { return it }

        val dir = File(cacheDir, "favicons").apply { mkdirs() }
        val iconFile = File(dir, "$host.icon")
        val missFile = File(dir, "$host.miss")

        val bitmap = if (iconFile.isFile) {
            // Only bytes that decoded once are written, so this should always succeed.
            decode(iconFile.readBytes())
        } else {
            val recentlyMissed = missFile.isFile &&
                System.currentTimeMillis() - missFile.lastModified() < MISS_TTL_MS
            if (recentlyMissed) return null

            val bytes = fetch(host)
            val decoded = bytes?.let(::decode)
            if (bytes != null && decoded != null) {
                iconFile.writeBytes(bytes)
                missFile.delete()
            } else {
                missFile.writeBytes(ByteArray(0))
            }
            decoded
        }

        bitmap?.let { memory.put(host, it) }
        return bitmap
    }

    private fun fetch(host: String): ByteArray? {
        for (path in CANDIDATE_PATHS) {
            get("https://$host/$path")?.let { return it }
        }
        return null
    }

    private fun get(url: String): ByteArray? = try {
        val request = Request.Builder()
            .url(url)
            .header("Accept", "image/png,image/*;q=0.8")
            .header("User-Agent", "Mozilla/5.0 (compatible; BetterKeePass/0.1)")
            .build()
        client.newCall(request).execute().use { response ->
            if (!response.isSuccessful) return@use null
            if (response.header("Content-Type").orEmpty().startsWith("text/html")) return@use null
            val body = response.body ?: return@use null
            if (body.contentLength() > MAX_BYTES) return@use null
            body.byteStream().use(::readCapped)
        }
    } catch (e: IOException) {
        null
    }

    private fun readCapped(input: InputStream): ByteArray? {
        val out = ByteArrayOutputStream()
        val chunk = ByteArray(8 * 1024)
        while (true) {
            val read = input.read(chunk)
            if (read < 0) break
            if (out.size() + read > MAX_BYTES) return null
            out.write(chunk, 0, read)
        }
        return out.toByteArray().takeIf { it.isNotEmpty() }
    }

    /** Refuses images that would need a huge bitmap in memory, even when the file is small. */
    private fun decode(bytes: ByteArray): ImageBitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        if (bounds.outWidth.toLong() * bounds.outHeight > MAX_PIXELS) return null
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
    }
}

/**
 * The host to fetch an icon from, or null when it is not a public domain.
 * Same rules as the desktop app: no IPs, no localhost or private-looking names.
 */
internal fun publicHostOf(raw: String): String? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    val url = (if ("://" in trimmed) trimmed else "https://$trimmed").toHttpUrlOrNull() ?: return null
    if (url.scheme != "http" && url.scheme != "https") return null

    val host = url.host.trimEnd('.')
    if (host.length > 253 || !host.contains('.')) return null
    if (host == "localhost" || host.endsWith(".localhost") ||
        host.endsWith(".local") || host.endsWith(".internal")
    ) return null
    if (':' in host) return null // IPv6
    if (host.all { it.isDigit() || it == '.' }) return null // IPv4
    if (!host.all { it.isDigit() || it in 'a'..'z' || it == '-' || it == '.' }) return null
    return host
}
