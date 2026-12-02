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
)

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
                    .put("allowInsecureHttp", p.allowInsecureHttp),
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

    /** `password == null` mantém a senha já guardada. */
    suspend fun save(profile: RemoteProfile, password: String?) {
        val encrypted = password?.let(cipher::encrypt)
        context.dataStore.edit { prefs ->
            val list = RemoteProfiles.parse(prefs[Keys.PROFILES]).filterNot { it.id == profile.id } + profile
            prefs[Keys.PROFILES] = RemoteProfiles.serialize(list)
            if (encrypted != null) {
                val secrets = JSONObject(prefs[Keys.SECRETS] ?: "{}")
                secrets.put(profile.id, encrypted)
                prefs[Keys.SECRETS] = secrets.toString()
            }
        }
    }

    suspend fun delete(id: String) {
        context.dataStore.edit { prefs ->
            prefs[Keys.PROFILES] = RemoteProfiles.serialize(RemoteProfiles.parse(prefs[Keys.PROFILES]).filterNot { it.id == id })
            val secrets = JSONObject(prefs[Keys.SECRETS] ?: "{}")
            secrets.remove(id)
            prefs[Keys.SECRETS] = secrets.toString()
        }
    }

    /** Senha do servidor guardada, ou `null` se não houver (ou o Keystore a perdeu). */
    suspend fun password(id: String): String? {
        val raw = context.dataStore.data.first()[Keys.SECRETS] ?: return null
        val encoded = runCatching { JSONObject(raw).optString(id) }.getOrNull()?.ifBlank { null } ?: return null
        return cipher.decrypt(encoded)
    }
}
