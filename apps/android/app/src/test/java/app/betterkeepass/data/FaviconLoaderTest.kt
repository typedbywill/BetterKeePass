package app.betterkeepass.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FaviconLoaderTest {
    @Test
    fun extractsPublicHostFromEntryUrls() {
        assertEquals("github.com", publicHostOf("https://github.com/login"))
        assertEquals("github.com", publicHostOf("github.com"))
        assertEquals("example.com", publicHostOf("  HTTPS://Example.COM:8443/x?y=1 "))
        assertEquals("sub.bank.com.br", publicHostOf("sub.bank.com.br"))
    }

    @Test
    fun rejectsNonPublicOrUnusableHosts() {
        assertNull(publicHostOf(""))
        assertNull(publicHostOf("   "))
        assertNull(publicHostOf("localhost"))
        assertNull(publicHostOf("http://localhost:8080"))
        assertNull(publicHostOf("http://router.local"))
        assertNull(publicHostOf("http://nas.internal"))
        assertNull(publicHostOf("http://192.168.0.1/admin"))
        assertNull(publicHostOf("http://[::1]/"))
        assertNull(publicHostOf("ftp://files.example.com"))
        assertNull(publicHostOf("not a url"))
    }
}
