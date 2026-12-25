package fyi.slot.konkr

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import fyi.slot.konkr.Romm.Game
import fyi.slot.konkr.Romm.Reply
import fyi.slot.konkr.Romm.SignedOut
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import org.json.JSONObject

/* Fanart for RomM games, fetched from the server and kept as PNG in the cache. */

/** A fanart image: the server may send a full-size PNG or JPEG. */
internal const val MAX_ARTWORK = 16 * 1024 * 1024

private val PNG_MAGIC = byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)

/** Where a game's fanart is kept, whether it exists yet or not. */
internal fun Romm.artworkFile(context: Context, game: Game): File =
    artworkFile(labelDir(context), game.platform, game.id)

internal fun Romm.artworkFile(context: Context, platform: String, id: Long): File =
    artworkFile(labelDir(context), platform, id)

internal fun Romm.artworkFile(dir: File, platform: String, id: Long): File =
    File(dir, "artwork-$platform-$id.png")

/** The server paths that hold a game's fanart, from GET /api/roms/{id}.
 *  ScreenScraper's fanart wins, then an ES-DE gamelist's; a gameplay
 *  screenshot is the fallback where the server stores no fanart (RomM 3).
 *  Remote provider URLs are left out: only the player's server is read. */
internal fun Romm.artworkUrls(detail: String): List<String> {
    val json = try { JSONObject(detail) } catch (_: Exception) { return emptyList() }
    val urls = LinkedHashSet<String>()
    fun resource(obj: JSONObject?, key: String) {
        val raw = obj?.optString(key).orEmpty().trim()
        if (raw.isNotEmpty() && raw != "null") artworkResourcePath(raw)?.let(urls::add)
    }
    resource(json.optJSONObject("ss_metadata"), "fanart_path")
    resource(json.optJSONObject("gamelist_metadata"), "fanart_path")
    resource(json.optJSONObject("launchbox_metadata"), "fanart_path")
    val shots = json.optJSONArray("merged_screenshots")
    if (shots != null) for (i in 0 until shots.length()) {
        val raw = shots.optString(i).trim()
        if (raw.isNotEmpty() && raw != "null") artworkResourcePath(raw)?.let(urls::add)
    }
    return urls.toList()
}

/** A server path as the browser loads it: under /assets/romm/resources/
 *  unless the server already gave an absolute path. */
private fun artworkResourcePath(raw: String): String? = when {
    raw.startsWith("http://") || raw.startsWith("https://") -> null
    raw.startsWith("/assets/") || raw.startsWith("/api/") -> raw
    raw.startsWith("/") -> "/assets/romm/resources/" + raw.trimStart('/')
    else -> "/assets/romm/resources/" + raw
}

/** The game's fanart, fetched once and kept as PNG. A game with no fanart
 *  isn't asked again until RomM's page opens again. */
internal fun Romm.fetchArtwork(context: Context, game: Game): Boolean =
    fetchArtwork(context, game.platform, game.id)

internal fun Romm.fetchArtwork(context: Context, platform: String, id: Long): Boolean {
    val out = artworkFile(context, platform, id)
    if (out.isFile && out.length() > 8) return true
    if (out.path in artworkMisses) return false
    var ok = false
    var failed = false
    for (attempt in 0 until 3) {
        if (attempt > 0) Thread.sleep(1_500L * attempt)
        failed = false
        try {
            ok = fetchArtworkTo(out, id,
                getJson = { path -> authorized(context, path) },
                getRaw = { path, limit -> authorizedRaw(context, path, limit) },
                encode = ::pngBytes)
            if (!failed) break
        } catch (error: SignedOut) {
            throw error
        } catch (error: Exception) {
            SlotLog.w(TAG, "Artwork lookup failed for RomM game $id", error)
            failed = true
        }
    }
    if (!ok && !failed) artworkMisses.add(out.path)
    return ok
}

/** Fetches a game's fanart from the detail reply and one image reply, and
 *  writes it to [out]. An existing cache file is reused without asking the
 *  server. Throws when the server errors, so callers can retry; false when
 *  the game has no usable artwork. */
internal fun Romm.fetchArtworkTo(out: File, id: Long,
                                 getJson: (String) -> Reply,
                                 getRaw: (String, Int) -> Reply,
                                 encode: (ByteArray) -> ByteArray?): Boolean {
    if (out.isFile && out.length() > 8) return true
    val detail = getJson("/api/roms/$id")
    if (detail.code != 200) throw IOException("RomM rom HTTP ${detail.code}")
    val urls = artworkUrls(String(detail.body, Charsets.UTF_8))
    if (urls.isEmpty()) return false
    var failed = false
    for (url in urls) {
        val reply = getRaw(url, MAX_ARTWORK)
        if (reply.code == 200) {
            if (reply.body.size <= 8) continue
            val png = encode(reply.body) ?: continue
            if (png.size <= 8) continue
            if (!writeArtwork(out, png)) throw IOException("RomM artwork not kept")
            return true
        }
        if (reply.code >= 500 || reply.code == 429) failed = true
    }
    if (failed) throw IOException("RomM artwork HTTP error")
    return false
}

/** Writes a cached image through a temporary file in the same folder. */
internal fun Romm.writeArtwork(file: File, png: ByteArray): Boolean {
    val parent = file.parentFile ?: return false
    if (!parent.exists() && !parent.mkdirs()) return false
    val temp = File(parent, file.name + ".tmp")
    return try {
        temp.outputStream().use { it.write(png) }
        if (temp.renameTo(file)) true else {
            file.delete()
            if (temp.renameTo(file)) true else { temp.delete(); false }
        }
    } catch (_: Exception) {
        temp.delete()
        false
    }
}

/** A downloaded image as PNG: the cache and the renderer read PNG only. */
internal fun pngBytes(bytes: ByteArray): ByteArray? {
    if (bytes.size >= PNG_MAGIC.size && PNG_MAGIC.indices.all { bytes[it] == PNG_MAGIC[it] }) return bytes
    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
    return try {
        val out = ByteArrayOutputStream()
        if (bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)) out.toByteArray() else null
    } finally {
        bitmap.recycle()
    }
}
