package app.betterkeepass.ui.editor

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.betterkeepass.data.VaultRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.bkp_ffi.CustomFieldInputDto
import uniffi.bkp_ffi.EntryPatchDto
import uniffi.bkp_ffi.NewEntryDto
import uniffi.bkp_ffi.PasswordOptionsDto
import uniffi.bkp_ffi.generatePassphrase
import uniffi.bkp_ffi.generatePassword
import uniffi.bkp_ffi.totpSetupField
import javax.inject.Inject

internal const val OTP_FIELD = "otp"

data class EditableCustomField(
    val name: String,
    val value: String,
    val protected: Boolean,
)

data class EntryEditorUiState(
    val isEditing: Boolean = false,
    val title: String = "",
    val groupPath: String = "",
    val username: String = "",
    val password: String = "",
    val url: String = "",
    val notes: String = "",
    val customFields: List<EditableCustomField> = emptyList(),
    val hasTotp: Boolean = false,
    val totpInput: String? = null,
    val removeTotp: Boolean = false,
    val invalidTotp: Boolean = false,
    val isLoading: Boolean = false,
    val isSaving: Boolean = false,
    val savedDone: Boolean = false,
    val error: String? = null,
)

@HiltViewModel
class EntryEditorViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val repository: VaultRepository,
) : ViewModel() {

    private val entryUuid: String? = savedStateHandle["uuid"]
    private var createdEntryUuid: String? = null

    private val _uiState = MutableStateFlow(
        EntryEditorUiState(
            isEditing = entryUuid != null,
            isLoading = entryUuid != null,
            groupPath = savedStateHandle.get<String>("group").orEmpty(),
        ),
    )
    val uiState: StateFlow<EntryEditorUiState> = _uiState.asStateFlow()

    init {
        if (entryUuid != null) {
            loadExisting(entryUuid)
        }
    }

    private fun loadExisting(uuid: String) {
        viewModelScope.launch {
            runCatching {
                val details = repository.entryDetails(uuid)
                val pw = if (details.summary.hasPassword) {
                    runCatching { repository.revealPassword(uuid) }.getOrDefault("")
                } else {
                    ""
                }
                val fields = details.customFields.filterNot { it.name == OTP_FIELD }.map { cf ->
                    val valStr = if (cf.protected) {
                        runCatching { repository.revealField(uuid, cf.name) }.getOrNull().orEmpty()
                    } else {
                        cf.value.orEmpty()
                    }
                    EditableCustomField(cf.name, valStr, cf.protected)
                }
                _uiState.update {
                    it.copy(
                        title = details.summary.title,
                        groupPath = details.summary.groupPath,
                        username = details.summary.username,
                        password = pw,
                        url = details.summary.url,
                        notes = details.notes,
                        customFields = fields,
                        hasTotp = details.hasOtp,
                        isLoading = false,
                    )
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                _uiState.update { it.copy(error = error.localizedMessage) }
            }
        }
    }

    fun updateTitle(v: String) = _uiState.update { it.copy(title = v) }
    fun updateGroupPath(v: String) = _uiState.update { it.copy(groupPath = v) }
    fun updateUsername(v: String) = _uiState.update { it.copy(username = v) }
    fun updatePassword(v: String) = _uiState.update { it.copy(password = v) }
    fun updateUrl(v: String) = _uiState.update { it.copy(url = v) }
    fun updateNotes(v: String) = _uiState.update { it.copy(notes = v) }

    fun updateTotpInput(input: String) = _uiState.update {
        it.copy(totpInput = input, removeTotp = false, invalidTotp = false)
    }

    fun applyScannedTotp(input: String): Boolean {
        val value = input.trim()
        if (!value.startsWith("otpauth://totp/", ignoreCase = true) ||
            runCatching { totpSetupField(value) }.isFailure
        ) return false
        updateTotpInput(value)
        return true
    }

    fun removeTotp() = _uiState.update {
        it.copy(totpInput = null, removeTotp = true, invalidTotp = false)
    }

    fun cancelTotpChange() = _uiState.update {
        it.copy(totpInput = null, removeTotp = false, invalidTotp = false)
    }

    fun generateRandomPassword() {
        runCatching {
            generatePassword(
                PasswordOptionsDto(
                    length = 20u,
                    lowercase = true,
                    uppercase = true,
                    digits = true,
                    symbols = true,
                    excludeAmbiguous = true,
                )
            )
        }.onSuccess { pw ->
            _uiState.update { it.copy(password = pw) }
        }
    }

    fun generateRandomPassphrase() {
        runCatching { generatePassphrase(4u, "-") }
            .onSuccess { phrase -> _uiState.update { it.copy(password = phrase) } }
    }

    fun addCustomField() {
        _uiState.update {
            it.copy(customFields = it.customFields + EditableCustomField("", "", false))
        }
    }

    fun updateCustomField(index: Int, field: EditableCustomField) {
        _uiState.update { state ->
            val list = state.customFields.toMutableList()
            if (index in list.indices) list[index] = field
            state.copy(customFields = list)
        }
    }

    fun removeCustomField(index: Int) {
        _uiState.update { state ->
            val list = state.customFields.toMutableList()
            if (index in list.indices) list.removeAt(index)
            state.copy(customFields = list)
        }
    }

    fun save() {
        val state = _uiState.value
        if (state.title.isBlank() || state.isLoading || state.isSaving || state.savedDone) return
        if (state.customFields.any { it.name.trim() == OTP_FIELD }) return

        val totpField = state.totpInput?.let { input ->
            runCatching { totpSetupField(input) }.getOrElse {
                _uiState.update { it.copy(invalidTotp = true) }
                return
            }
        }

        _uiState.update { it.copy(isSaving = true, error = null) }
        viewModelScope.launch {
            runCatching {
                val customInputs = state.customFields
                    .filter { it.name.isNotBlank() }
                    .map { CustomFieldInputDto(it.name.trim(), it.value, it.protected) } +
                    listOfNotNull(totpField)

                val targetUuid = entryUuid ?: createdEntryUuid
                if (targetUuid == null) {
                    createdEntryUuid = repository.addEntry(
                        NewEntryDto(
                            groupPath = state.groupPath.ifBlank { null },
                            title = state.title.trim(),
                            username = state.username.ifBlank { null },
                            password = state.password.ifEmpty { null },
                            url = state.url.ifBlank { null },
                            notes = state.notes.ifBlank { null },
                            tags = emptyList(),
                            customFields = customInputs,
                        )
                    )
                } else {
                    repository.updateEntry(
                        targetUuid,
                        EntryPatchDto(
                            title = state.title.trim(),
                            username = state.username,
                            password = state.password,
                            url = state.url,
                            notes = state.notes,
                            tags = null,
                            customFields = customInputs,
                            removeCustomFields = if (state.removeTotp) listOf(OTP_FIELD) else emptyList(),
                        )
                    )
                }

                _uiState.update {
                    it.copy(
                        hasTotp = totpField != null || (state.hasTotp && !state.removeTotp),
                        totpInput = null,
                        removeTotp = false,
                    )
                }
                repository.saveVault()
                _uiState.update { it.copy(savedDone = true, isSaving = false) }
            }.onFailure { e ->
                if (e is CancellationException) throw e
                _uiState.update { it.copy(error = e.localizedMessage, isSaving = false) }
            }
        }
    }
}
