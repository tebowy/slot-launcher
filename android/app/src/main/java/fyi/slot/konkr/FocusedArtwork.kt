package fyi.slot.konkr

import org.json.JSONObject
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/* The focused shelf cart's fanart: asks RomM for the cart's art, keeps the
 * latest request and reports the cached PNG back to slot. */

/** A focused cart's fanart request, as runtime/fanart.rs sends it. */
internal data class FocusedArtworkRequest(
    val token: Long,
    val platform: String,
    val stem: String,
    val rommId: Long,
)

internal fun parseFocusedArtworkRequest(json: String): FocusedArtworkRequest? = try {
    val obj = JSONObject(json)
    val token = obj.getLong("token")
    val platform = obj.getString("platform")
    val stem = obj.getString("stem")
    val rommId = obj.optLong("rommId", 0L)
    if (token <= 0L || platform.isBlank() || (stem.isBlank() && rommId <= 0L)) null
    else FocusedArtworkRequest(token, platform, stem, rommId)
} catch (_: Exception) {
    null
}

/**
 * A cart's fanart on a worker: a local cart is matched to its RomM game by
 * system and file stem, then the game's cached fanart is fetched (or reused).
 * The focused cart's neighbours are asked for too, so stepping left or right
 * swaps at once. Only the latest request is reported; stale work is left
 * behind. An empty path means the shelf keeps its wallpaper.
 */
internal class FocusedArtwork(private val activity: MainActivity) {
    private val worker = Executors.newSingleThreadExecutor { task ->
        Thread(task, "slot-cart-fanart").apply { priority = Thread.MIN_PRIORITY }
    }
    private val lock = Any()
    @Volatile private var latest = 0L
    private var pending: FocusedArtworkRequest? = null
    private var working = false

    fun poll() {
        while (true) {
            val raw = activity.nativePollFocusedArtwork() ?: return
            val request = parseFocusedArtworkRequest(raw) ?: continue
            val first = offer(request) ?: continue
            try {
                worker.execute { run(first) }
            } catch (_: RejectedExecutionException) {
                synchronized(lock) { working = false }
            }
        }
    }

    private fun offer(request: FocusedArtworkRequest): FocusedArtworkRequest? = synchronized(lock) {
        if (request.token <= latest) return null
        latest = request.token
        pending = request
        if (working) null else {
            working = true
            pending.also { pending = null }
        }
    }

    private fun run(first: FocusedArtworkRequest) {
        var request = first
        while (true) {
            val path = if (request.token == latest) resolve(request) else ""
            if (request.token == latest) {
                activity.runOnUiThread {
                    if (!activity.isDestroyed) activity.nativeFocusedArtwork(request.token, path)
                }
            }
            val next = synchronized(lock) {
                val queued = pending
                if (queued == null || queued.token != latest) {
                    working = false
                    null
                } else {
                    pending = null
                    queued
                }
            } ?: return
            request = next
        }
    }

    private fun resolve(request: FocusedArtworkRequest): String {
        val context = activity.applicationContext
        if (!Romm.signedIn(context)) return ""
        return try {
            val id = if (request.rommId > 0) request.rommId
                else Romm.focusedRomId(context, request.platform, request.stem) ?: return ""
            if (!Romm.fetchArtwork(context, request.platform, id)) return ""
            Romm.artworkFile(context, request.platform, id).path
        } catch (_: Romm.SignedOut) {
            ""
        } catch (error: Exception) {
            SlotLog.w(Romm.TAG, "Focused cart fanart unavailable", error)
            ""
        }
    }
}
