package app.betterkeepass.ui.unlock

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.betterkeepass.data.RemoteProfile
import app.betterkeepass.data.RemoteProfileStore
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.bkp_ffi.WebDavProfileDto
import uniffi.bkp_ffi.testWebdavConnection
import java.util.UUID
import javax.inject.Inject

data class RemoteServerFormState(
    val busy: Boolean = false,
    /** Mensagem do último teste/salvamento (erro ou sucesso). */
    val message: String? = null,
    val isError: Boolean = false,
    val saved: Boolean = false,
)

@HiltViewModel
class RemoteServersViewModel @Inject constructor(
    private val store: RemoteProfileStore,
) : ViewModel() {

    val profiles: StateFlow<List<RemoteProfile>> = store.profiles
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), emptyList())

    private val _form = MutableStateFlow(RemoteServerFormState())
    val form: StateFlow<RemoteServerFormState> = _form.asStateFlow()

    fun resetForm() {
        _form.value = RemoteServerFormState()
    }

    fun test(url: String, username: String, password: String, allowInsecure: Boolean) {
        viewModelScope.launch {
            _form.update { it.copy(busy = true, message = null, isError = false) }
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    testWebdavConnection(WebDavProfileDto("test", url.trim(), username.trim(), allowInsecure), password)
                }
            }
            _form.update {
                it.copy(
                    busy = false,
                    isError = result.isFailure,
                    message = result.exceptionOrNull()?.let { e -> e.localizedMessage ?: e.toString() } ?: "ok",
                )
            }
        }
    }

    fun save(name: String, url: String, username: String, password: String, allowInsecure: Boolean) {
        viewModelScope.launch {
            _form.update { it.copy(busy = true, message = null, isError = false) }
            // Valida a URL no Rust (https, aponta para arquivo) antes de gravar qualquer coisa.
            val check = runCatching {
                withContext(Dispatchers.IO) {
                    testWebdavConnection(WebDavProfileDto("test", url.trim(), username.trim(), allowInsecure), password)
                }
            }
            if (check.isFailure) {
                _form.update {
                    it.copy(busy = false, isError = true, message = check.exceptionOrNull()?.localizedMessage)
                }
                return@launch
            }
            store.save(
                RemoteProfile(UUID.randomUUID().toString(), name.trim(), url.trim(), username.trim(), allowInsecure),
                password,
            )
            _form.update { RemoteServerFormState(saved = true) }
        }
    }

    fun delete(profile: RemoteProfile) {
        viewModelScope.launch { store.delete(profile.id) }
    }
}
