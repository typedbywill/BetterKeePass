package app.betterkeepass.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteProfilesTest {
    private val sample = listOf(
        RemoteProfile("a1", "Nextcloud de casa", "https://nuvem.exemplo.com/dav/Cofre.kdbx", "ana"),
        RemoteProfile("b2", "NAS", "http://192.168.0.5/dav/Cofre.kdbx", "ana", allowInsecureHttp = true),
    )

    @Test
    fun roundtrip() {
        assertEquals(sample, RemoteProfiles.parse(RemoteProfiles.serialize(sample)))
    }

    @Test
    fun invalidJsonYieldsEmptyList() {
        assertTrue(RemoteProfiles.parse(null).isEmpty())
        assertTrue(RemoteProfiles.parse("{não é json").isEmpty())
    }
}
