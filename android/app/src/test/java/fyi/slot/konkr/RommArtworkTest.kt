package fyi.slot.konkr

import java.io.File
import java.io.IOException
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class RommArtworkTest {
    private val png = byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4)

    private fun json(body: String) = Romm.Reply(200, body.toByteArray(Charsets.UTF_8))

    @Test
    fun fanartComesFromScreenScraperThenESDeThenScreenshots() {
        val newer = """{"ss_metadata":{"fanart_path":"roms/1/7/fanart/fanart.png"},
            "merged_screenshots":["/assets/romm/resources/roms/1/3/screenshots/0.jpg"]}"""
        assertEquals(listOf(
            "/assets/romm/resources/roms/1/7/fanart/fanart.png",
            "/assets/romm/resources/roms/1/3/screenshots/0.jpg",
        ), Romm.artworkUrls(newer))
        assertEquals(listOf("/assets/romm/resources/roms/1/7/fanart/fanart.jpg"),
            Romm.artworkUrls("""{"gamelist_metadata":{"fanart_path":"roms/1/7/fanart/fanart.jpg"}}"""))
        val old = """{"merged_screenshots":["/assets/romm/resources/roms/1/3/screenshots/0.jpg",
            "/api/raw/assets/roms/1/3/screenshots/1.jpg?timestamp=1"]}"""
        assertEquals(listOf(
            "/assets/romm/resources/roms/1/3/screenshots/0.jpg",
            "/api/raw/assets/roms/1/3/screenshots/1.jpg?timestamp=1",
        ), Romm.artworkUrls(old))
    }

    @Test
    fun onlyServerPathsAreUsed() {
        assertEquals(listOf("/assets/romm/resources/roms/1/7/fanart/fanart.png"),
            Romm.artworkUrls("""{"ss_metadata":{"fanart_path":"/assets/romm/resources/roms/1/7/fanart/fanart.png"},
                "gamelist_metadata":{"fanart_path":"roms/1/7/fanart/fanart.png"}}"""))
        assertEquals(emptyList<String>(),
            Romm.artworkUrls("""{"ss_metadata":{"fanart_path":"https://provider.example/fanart.png"}}"""))
        assertEquals(emptyList<String>(), Romm.artworkUrls("not json"))
        assertEquals(emptyList<String>(), Romm.artworkUrls("{}"))
    }

    @Test
    fun artworkFilesAreNamedPerPlatformAndGame() {
        val dir = Files.createTempDirectory("romm-artwork").toFile()
        assertEquals(File(dir, "artwork-gba-7.png"), Romm.artworkFile(dir, "gba", 7))
        assertFalse(Romm.artworkFile(dir, "gba", 7) == Romm.artworkFile(dir, "gba", 8))
    }

    @Test
    fun fanartIsFetchedOnceAndKept() {
        val dir = Files.createTempDirectory("romm-artwork").toFile()
        val out = Romm.artworkFile(dir, "gba", 7)
        var metadataCalls = 0
        var imageCalls = 0
        val getJson: (String) -> Romm.Reply = { path ->
            metadataCalls++
            assertEquals("/api/roms/7", path)
            json("""{"ss_metadata":{"fanart_path":"roms/1/7/fanart/fanart.png"}}""")
        }
        val getRaw: (String, Int) -> Romm.Reply = { path, limit ->
            imageCalls++
            assertEquals("/assets/romm/resources/roms/1/7/fanart/fanart.png", path)
            assertTrue(limit >= 1024 * 1024)
            Romm.Reply(200, "jpeg-ish bytes".toByteArray())
        }
        assertTrue(Romm.fetchArtworkTo(out, 7, getJson, getRaw) { png })
        assertEquals(1, metadataCalls)
        assertEquals(1, imageCalls)
        assertTrue(out.isFile)
        assertTrue(out.readBytes().contentEquals(png))
        assertTrue(Romm.fetchArtworkTo(out, 7, getJson, getRaw) { throw AssertionError("cached art was encoded") })
        assertEquals(1, metadataCalls)
        assertEquals(1, imageCalls)
    }

    @Test
    fun fanartTriesEachCandidateUntilOneIsThere() {
        val dir = Files.createTempDirectory("romm-artwork").toFile()
        val out = Romm.artworkFile(dir, "gb", 3)
        val detail = """{"ss_metadata":{"fanart_path":"roms/1/3/fanart/fanart.png"},
            "merged_screenshots":["/assets/romm/resources/roms/1/3/screenshots/0.jpg"]}"""
        var imageCalls = 0
        val getRaw: (String, Int) -> Romm.Reply = { path, _ ->
            imageCalls++
            if (path.endsWith("fanart.png")) Romm.Reply(404, ByteArray(0))
            else Romm.Reply(200, "jpeg-ish bytes".toByteArray())
        }
        assertTrue(Romm.fetchArtworkTo(out, 3, { json(detail) }, getRaw) { png })
        assertEquals(2, imageCalls)
        assertTrue(out.readBytes().contentEquals(png))
    }

    @Test
    fun aGameWithNoUsableFanartIsNotCached() {
        val dir = Files.createTempDirectory("romm-artwork").toFile()
        val out = Romm.artworkFile(dir, "gba", 9)
        assertFalse(Romm.fetchArtworkTo(out, 9, { json("{}") }, { _, _ ->
            throw AssertionError("no image should be asked for")
        }) { throw AssertionError("nothing to encode") })
        assertFalse(out.exists())

        val detail = """{"merged_screenshots":["/assets/romm/resources/roms/1/9/screenshots/0.jpg"]}"""
        assertFalse(Romm.fetchArtworkTo(out, 9, { json(detail) }, { _, _ ->
            Romm.Reply(200, "not an image".toByteArray())
        }) { null })
        assertFalse(out.exists())
    }

    @Test
    fun aFailingServerIsAnErrorNotAMiss() {
        val dir = Files.createTempDirectory("romm-artwork").toFile()
        val out = Romm.artworkFile(dir, "gba", 9)
        try {
            Romm.fetchArtworkTo(out, 9, { Romm.Reply(500, ByteArray(0)) }, { _, _ ->
                throw AssertionError("no image should be asked for")
            }) { png }
            fail("expected IOException")
        } catch (_: IOException) {
        }
        assertFalse(out.exists())
    }

    @Test
    fun anImageAlreadyPngIsKeptAsIs() {
        assertTrue(pngBytes(png)!!.contentEquals(png))
    }
}
