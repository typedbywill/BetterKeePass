package app.betterkeepass.data

/**
 * Reconhece cópias conflitantes criadas por Syncthing/Nextcloud/Dropbox ao lado do cofre.
 * Mesmas regras de `bkp-storage` (`local.rs::is_conflict_name`).
 *
 * - Syncthing: `Cofre.sync-conflict-20240101-120000-ABCDEFG.kdbx`
 * - Nextcloud: `Cofre (conflicted copy 2024-01-01 120000).kdbx`
 * - Dropbox:   `Cofre (Conflicted copy de Ana 2024-01-01).kdbx`
 */
object ConflictNames {
    fun isConflictCopy(name: String, mainName: String): Boolean {
        val dot = mainName.lastIndexOf('.')
        val stem = if (dot > 0) mainName.substring(0, dot) else mainName
        val suffix = if (dot > 0) mainName.substring(dot) else ""

        if (!name.endsWith(suffix) || name.length <= stem.length + suffix.length) return false
        if (!name.startsWith(stem)) return false
        val middle = name.substring(stem.length, name.length - suffix.length)
        return middle.startsWith(".sync-conflict-") ||
            (middle.startsWith(" (") && middle.lowercase().contains("conflicted copy"))
    }
}
