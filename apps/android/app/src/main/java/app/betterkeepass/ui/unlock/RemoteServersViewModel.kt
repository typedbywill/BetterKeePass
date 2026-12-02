package app.betterkeepass.ui.unlock

import android.content.Context
import android.net.Uri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.betterkeepass.data.RemoteProfile
import app.betterkeepass.data.RemoteProfileStore
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.bkp_ffi.SftpProfileDto
import uniffi.bkp_ffi.WebDavProfileDto
import uniffi.bkp_ffi.fetchSftpHostKey
import uniffi.bkp_ffi.testSftpConnection
import uniffi.bkp_ffi.testWebdavConnection
import java.util.UUID
import javax.inject.Inject

/** Campos do formulário de servidor (WebDAV ou SFTP). */
data class RemoteServerDraft(
    val sftp: Boolean = false,
    val name: String = "",
    val url: String = "",
    val username: String = "",
    /** Senha do servidor ou, no SFTP com chave, a senha da chave. */
    val password: String = "",
    val allowInsecure: Boolean = false,
    val host: String = "",
    val port: String = "22",
    val path: String = "",
    val usesKey: Boolean = false,
    val privateKey: String = "",
    /** Impressão digital já confiada pelo usuário (SFTP). */
    val trustedHostKey: String = "",
)

data class RemoteServerFormState(
    val busy: Boolean = false,
    /** Mensagem do último teste/salvamento (erro ou sucesso). */
    val message: String? = null,
    val isError: Boolean = false,
    val saved: Boolean = false,
    /** Impressão digital apresentada pelo servidor, aguardando o usuário confiar. */
    val fingerprint: String? = null,
)

@HiltViewModel
class RemoteServersViewModel @Inject constructor(
    @ApplicationContext private val context: Context,
    private val store: RemoteProfileStore,
) : ViewModel() {

    val profiles: StateFlow<List<RemoteProfile>> = store.profiles
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), emptyList())

    private val _form = MutableStateFlow(RemoteServerFormState())
    val form: StateFlow<RemoteServerFormState> = _form.asStateFlow()

    fun resetForm() {
        _form.value = RemoteServerFormState()
    }

    private fun failure(e: Throwable) {
        _form.update { it.copy(busy = false, isError = true, message = e.localizedMessage ?: e.toString()) }
    }

    /** Lê o arquivo da chave privada escolhido pelo usuário (texto). */
    suspend fun readKey(uri: Uri): String? = withContext(Dispatchers.IO) {
        runCatching {
            context.contentResolver.openInputStream(uri)?.use { it.readBytes().toString(Charsets.UTF_8) }
        }.getOrNull()
    }

    fun verifyHost(host: String, port: String) {
        viewModelScope.launch {
            _form.update { it.copy(busy = true, message = null, isError = false, fingerprint = null) }
            runCatching {
                withContext(Dispatchers.IO) { fetchSftpHostKey(host.trim(), (port.toIntOrNull() ?: 22).toUShort()) }
            }.onSuccess { fp -> _form.update { it.copy(busy = false, fingerprint = fp) } }
                .onFailure(::failure)
        }
    }

    private fun check(d: RemoteServerDraft) {
        if (d.sftp) {
            testSftpConnection(sftpDto("test", d), d.password)
        } else {
            testWebdavConnection(WebDavProfileDto("test", d.url.trim(), d.username.trim(), d.allowInsecure), d.password)
        }
    }

    private fun sftpDto(id: String, d: RemoteServerDraft) = SftpProfileDto(
        id,
        d.host.trim(),
        (d.port.toIntOrNull() ?: 22).toUShort(),
        d.username.trim(),
        d.path.trim(),
        d.trustedHostKey,
        if (d.usesKey) d.privateKey else "",
    )

    fun test(draft: RemoteServerDraft) {
        viewModelScope.launch {
            _form.update { it.copy(busy = true, message = null, isError = false) }
            runCatching { withContext(Dispatchers.IO) { check(draft) } }
                .onSuccess { _form.update { it.copy(busy = false, isError = false, message = "ok") } }
                .onFailure(::failure)
        }
    }

    fun save(draft: RemoteServerDraft) {
        viewModelScope.launch {
            _form.update { it.copy(busy = true, message = null, isError = false) }
            // Valida no Rust (https/caminho/credenciais) antes de gravar qualquer coisa.
            val failed = runCatching { withContext(Dispatchers.IO) { check(draft) } }.exceptionOrNull()
            if (failed != null) {
                failure(failed)
                return@launch
            }
            val id = UUID.randomUUID().toString()
            val profile = if (draft.sftp) {
                RemoteProfile(
                    id = id,
                    name = draft.name.trim(),
                    url = "sftp://${draft.username.trim()}@${draft.host.trim()}:${draft.port}/${draft.path.trim().trimStart('/')}",
                    username = draft.username.trim(),
                    kind = RemoteProfile.KIND_SFTP,
                    host = draft.host.trim(),
                    port = draft.port.toIntOrNull() ?: 22,
                    path = draft.path.trim(),
                    hostKey = draft.trustedHostKey,
                    usesKey = draft.usesKey,
                )
            } else {
                RemoteProfile(id, draft.name.trim(), draft.url.trim(), draft.username.trim(), draft.allowInsecure)
            }
            store.save(profile, draft.password, draft.privateKey.takeIf { draft.sftp && draft.usesKey })
            _form.update { RemoteServerFormState(saved = true) }
        }
    }

    fun delete(profile: RemoteProfile) {
        viewModelScope.launch { store.delete(profile.id) }
    }
}
