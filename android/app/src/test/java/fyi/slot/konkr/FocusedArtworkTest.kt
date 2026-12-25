package fyi.slot.konkr

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FocusedArtworkTest {
    @Test
    fun aRequestCarriesTheFocusTokenSystemStemAndServerId() {
        val request = parseFocusedArtworkRequest(
            """{"token":12,"platform":"GBA","stem":"Pokemon Emerald","rommId":0}""")
        assertEquals(FocusedArtworkRequest(12, "GBA", "Pokemon Emerald", 0), request)
        val romm = parseFocusedArtworkRequest(
            """{"token":13,"platform":"GB","stem":"Tetris","rommId":42}""")
        assertEquals(FocusedArtworkRequest(13, "GB", "Tetris", 42), romm)
    }

    @Test
    fun aMalformedOrEmptyRequestIsIgnored() {
        assertNull(parseFocusedArtworkRequest("not json"))
        assertNull(parseFocusedArtworkRequest("""{"token":1,"platform":"GBA","stem":""}"""))
        assertNull(parseFocusedArtworkRequest("""{"token":0,"platform":"GBA","stem":"Game"}"""))
        assertNull(parseFocusedArtworkRequest("""{"token":1,"platform":"","stem":"Game"}"""))
    }

    @Test
    fun localCartsAreMatchedBySystemAndFileNameAsStoredOnHandhelds() {
        assertEquals(Romm.focusedName("GBA", "Zelda: The Minish Cap (USA)"),
            Romm.focusedName("gba", "zelda_ the minish cap (usa)"))
        assertNotEquals(Romm.focusedName("GB", "Tetris"), Romm.focusedName("GBC", "Tetris"))
        assertNotEquals(Romm.focusedName("GB", "Tetris"), Romm.focusedName("GB", "Dr. Mario"))
    }
}
