package app.betterkeepass.data

import android.content.Context
import android.net.Uri
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import app.betterkeepass.security.ServerSecretCipher
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import org.json.JSONArray
import org.json.JSONObject
import javax.inject.Inject
import javax.inject.Singleton

/** Servidor WebDAV/Nextcloud salvo (a senha fica à parte, cifrada pelo Keystore). */
data class RemoteProfile(
    val id: String,
    val name: String,
    /** URL completa do arquivo `.kdbx`. */
    val url: String,
    val username: String,
    val allowInsecureHttp: Boolean = false,
    /** `webdav` (padrão) ou `sftp`. */
    val kind: String = KIND_WEBDAV,
    /** SFTP: servidor, porta, caminho do arquivo e impressão digital confiada (`SHA256:...`). */
    val host: String = "",
    val port: Int = 22,
    val path: String = "",
    val hostKey: String = "",
    /** SFTP: autentica com chave privada (guardada cifrada à parte) em vez de senha. */
    val usesKey: Boolean = false,
) {
    val isSftp: Boolean get() = kind == KIND_SFTP

    companion object {
        const val KIND_WEBDAV = "webdav"
        const val KIND_SFTP = "sftp"
    }
}

/** Cofres em servidor usam um URI sintético para reaproveitar recentes e biometria. */
object RemoteUris {
    const val SCHEME = "bkp-remote"

    fun uriFor(profileId: String): Uri = Uri.parse("$SCHEME://$profileId")

    fun isRemote(uri: Uri): Boolean = uri.scheme == SCHEME

    fun profileIdOf(uri: Uri): String? = uri.takeIf(::isRemote)?.host
}

object RemoteProfiles {
    fun parse(raw: String?): List<RemoteProfile> {
        if (raw.isNullOrBlank()) return emptyList()
        return runCatching {
            val array = JSONArray(raw)
            (0 until array.length()).map { i ->
                val o = array.getJSONObject(i)
                RemoteProfile(
                    id = o.getString("id"),
                    name = o.getString("name"),
                    url = o.getString("url"),
                    username = o.getString("username"),
                    allowInsecureHttp = o.optBoolean("allowInsecureHttp", false),
                    kind = o.optString("kind", RemoteProfile.KIND_WEBDAV),
                    host = o.optString("host", ""),
                    port = o.optInt("port", 22),
                    path = o.optString("path", ""),
                    hostKey = o.optString("hostKey", ""),
                    usesKey = o.optBoolean("usesKey", false),
                )
            }
        }.getOrDefault(emptyList())
    }

    fun serialize(profiles: List<RemoteProfile>): String {
        val array = JSONArray()
        profiles.forEach { p ->
            array.put(
                JSONObject()
                    .put("id", p.id)
                    .put("name", p.name)
                    .put("url", p.url)
                    .put("username", p.username)
                    .put("allowInsecureHttp", p.allowInsecureHttp)
                    .put("kind", p.kind)
                    .put("host", p.host)
                    .put("port", p.port)
                    .put("path", p.path)
                    .put("hostKey", p.hostKey)
                    .put("usesKey", p.usesKey),
            )
        }
        return array.toString()
    }
}

@Singleton
class RemoteProfileStore @Inject constructor(
    @ApplicationContext private val context: Context,
    private val cipher: ServerSecretCipher,
) {
    private object Keys {
        val PROFILES = stringPreferencesKey("remote_profiles_json")
        val SECRETS = stringPreferencesKey("remote_secrets_json")
    }

    val profiles: Flow<List<RemoteProfile>> = context.dataStore.data.map { RemoteProfiles.parse(it[Keys.PROFILES]) }

    suspend fun get(id: String): RemoteProfile? = profiles.first().firstOrNull { it.id == id }

    /** `password == null` mantém a senha já guardada; `privateKey` (SFTP) só é gravada se informada. */
    suspend fun save(profile: RemoteProfile, password: String?, privateKey: String? = null) {
        val encrypted = password?.let(cipher::encrypt)
        val encryptedKey = privateKey?.takeIf { it.isNotBlank() }?.let(cipher::encrypt)
        context.dataStore.edit { prefs ->
            val list = RemoteProfiles.parse(prefs[Keys.PROFILES]).filterNot { it.id == profile.id } + profile
            prefs[Keys.PROFILES] = RemoteProfiles.serialize(list)
            if (encrypted != null) {
                val secrets = JSONObject(prefs[Keys.SECRETS] ?: "{}")
                secrets.put(profile.id, encrypted)
                prefs[Keys.SECRETS] = secrets.toString()
            }
            if (encryptedKey != null) {
                val secrets = JSONObject(prefs[Keys.SECRETS] ?: "{}")
                secrets.put(keyEntry(profile.id), encryptedKey)
                prefs[Keys.SECRETS] = secrets.toString()
            }
        }
    }

    suspend fun delete(id: String) {
        context.dataStore.edit { prefs ->
            prefs[Keys.PROFILES] = RemoteProfiles.serialize(RemoteProfiles.parse(prefs[Keys.PROFILES]).filterNot { it.id == id })
            val secrets = JSONObject(prefs[Keys.SECRETS] ?: "{}")
            secrets.remove(id)
            secrets.remove(keyEntry(id))
            prefs[Keys.SECRETS] = secrets.toString()
        }
    }

    private fun keyEntry(id: String) = "$id:key"

    /** Chave privada SSH guardada (SFTP), ou `null`. */
    suspend fun privateKey(id: String): String? = secret(keyEntry(id))

    /** Senha do servidor guardada, ou `null` se não houver (ou o Keystore a perdeu). */
    suspend fun password(id: String): String? = secret(id)

    private suspend fun secret(id: String): String? {
        val raw = context.dataStore.data.first()[Keys.SECRETS] ?: return null
        val encoded = runCatching { JSONObject(raw).optString(id) }.getOrNull()?.ifBlank { null } ?: return null
        return cipher.decrypt(encoded)
    }
}
