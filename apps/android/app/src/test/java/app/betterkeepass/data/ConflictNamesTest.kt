package app.betterkeepass.data

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConflictNamesTest {
    private val main = "Cofre.kdbx"

    @Test
    fun recognizesSyncthingNextcloudAndDropbox() {
        assertTrue(ConflictNames.isConflictCopy("Cofre.sync-conflict-20240101-120000-ABCDEFG.kdbx", main))
        assertTrue(ConflictNames.isConflictCopy("Cofre (conflicted copy 2024-01-01 120000).kdbx", main))
        assertTrue(ConflictNames.isConflictCopy("Cofre (Conflicted copy de Ana 2024-01-01).kdbx", main))
    }

    @Test
    fun ignoresOtherFiles() {
        assertFalse(ConflictNames.isConflictCopy("Cofre.kdbx", main))
        assertFalse(ConflictNames.isConflictCopy("Cofre2.kdbx", main))
        assertFalse(ConflictNames.isConflictCopy("Outro.sync-conflict-20240101-120000-ABCDEFG.kdbx", main))
        assertFalse(
            ConflictNames.isConflictCopy("Cofre.sync-conflict-20240101-120000-ABCDEFG.kdbx.merged", main),
        )
    }
}
