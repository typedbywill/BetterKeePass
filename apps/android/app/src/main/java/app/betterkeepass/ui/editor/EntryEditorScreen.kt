package app.betterkeepass.ui.editor

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.betterkeepass.R
import app.betterkeepass.ui.common.FlagSecureEffect

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
fun EntryEditorScreen(
    onBack: () -> Unit,
    viewModel: EntryEditorViewModel = hiltViewModel(),
) {
    FlagSecureEffect()

    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val totpFieldRequester = remember { BringIntoViewRequester() }
    var showScanner by rememberSaveable { mutableStateOf(false) }
    var cameraPermissionDenied by rememberSaveable { mutableStateOf(false) }
    val requestCamera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        showScanner = granted
        cameraPermissionDenied = !granted
    }
    val hasCamera = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
    val canEditTotp = !uiState.isLoading && !uiState.isSaving

    if (showScanner && canEditTotp &&
        ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
    ) {
        TotpQrScanner(
            onDismiss = { showScanner = false },
            onScan = viewModel::applyScannedTotp,
        )
    }

    LaunchedEffect(uiState.savedDone) {
        if (uiState.savedDone) onBack()
    }
    LaunchedEffect(uiState.invalidTotp) {
        if (uiState.invalidTotp) totpFieldRequester.bringIntoView()
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        stringResource(
                            if (uiState.isEditing) R.string.editor_edit_title else R.string.editor_new_title,
                        )
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = null)
                    }
                },
                actions = {
                    TextButton(
                        onClick = viewModel::save,
                        enabled = uiState.title.isNotBlank() && canEditTotp &&
                            uiState.customFields.none { it.name.trim() == OTP_FIELD },
                    ) {
                        Text(stringResource(R.string.editor_save))
                    }
                },
            )
        },
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            uiState.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (uiState.isLoading) return@Column

            OutlinedTextField(
                value = uiState.title,
                onValueChange = viewModel::updateTitle,
                label = { Text(stringResource(R.string.editor_title_label)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            if (!uiState.isEditing) {
                OutlinedTextField(
                    value = uiState.groupPath,
                    onValueChange = viewModel::updateGroupPath,
                    label = { Text(stringResource(R.string.editor_group_label)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            OutlinedTextField(
                value = uiState.username,
                onValueChange = viewModel::updateUsername,
                label = { Text(stringResource(R.string.detail_username)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = uiState.password,
                onValueChange = viewModel::updatePassword,
                label = { Text(stringResource(R.string.detail_password)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = viewModel::generateRandomPassword) {
                    Text(stringResource(R.string.editor_generate_password))
                }
                OutlinedButton(onClick = viewModel::generateRandomPassphrase) {
                    Text(stringResource(R.string.editor_generate_passphrase))
                }
            }

            OutlinedTextField(
                value = uiState.url,
                onValueChange = viewModel::updateUrl,
                label = { Text(stringResource(R.string.detail_url)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = uiState.notes,
                onValueChange = viewModel::updateNotes,
                label = { Text(stringResource(R.string.detail_notes)) },
                minLines = 3,
                modifier = Modifier.fillMaxWidth(),
            )

            Text(stringResource(R.string.detail_totp), style = MaterialTheme.typography.titleSmall)
            val totpInput = uiState.totpInput
            when {
                totpInput != null -> OutlinedTextField(
                    value = totpInput,
                    onValueChange = viewModel::updateTotpInput,
                    label = { Text(stringResource(R.string.editor_totp_input)) },
                    supportingText = if (uiState.invalidTotp) {
                        { Text(stringResource(R.string.editor_totp_invalid)) }
                    } else {
                        null
                    },
                    isError = uiState.invalidTotp,
                    enabled = canEditTotp,
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    modifier = Modifier.fillMaxWidth().bringIntoViewRequester(totpFieldRequester),
                )
                uiState.removeTotp -> Text(stringResource(R.string.editor_totp_remove_pending))
                uiState.hasTotp -> Text(stringResource(R.string.editor_totp_configured))
            }
            if (cameraPermissionDenied) {
                Text(
                    stringResource(R.string.editor_totp_camera_permission),
                    color = MaterialTheme.colorScheme.error,
                )
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (hasCamera) {
                    OutlinedButton(
                        enabled = canEditTotp,
                        onClick = {
                            cameraPermissionDenied = false
                            if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                                PackageManager.PERMISSION_GRANTED
                            ) {
                                showScanner = true
                            } else {
                                requestCamera.launch(Manifest.permission.CAMERA)
                            }
                        },
                    ) {
                        Text(stringResource(R.string.editor_totp_scan))
                    }
                }
                if (totpInput == null) {
                    OutlinedButton(
                        enabled = canEditTotp,
                        onClick = { viewModel.updateTotpInput("") },
                    ) {
                        Text(stringResource(R.string.editor_totp_manual))
                    }
                }
                if (totpInput != null || uiState.removeTotp) {
                    TextButton(enabled = canEditTotp, onClick = viewModel::cancelTotpChange) {
                        Text(stringResource(R.string.editor_totp_cancel))
                    }
                } else if (uiState.hasTotp) {
                    TextButton(enabled = canEditTotp, onClick = viewModel::removeTotp) {
                        Text(stringResource(R.string.editor_totp_remove))
                    }
                }
            }

            uiState.customFields.forEachIndexed { idx, field ->
                val reservedName = field.name.trim() == OTP_FIELD
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    OutlinedTextField(
                        value = field.name,
                        onValueChange = { viewModel.updateCustomField(idx, field.copy(name = it)) },
                        label = { Text(stringResource(R.string.editor_field_name)) },
                        isError = reservedName,
                        supportingText = if (reservedName) {
                            { Text(stringResource(R.string.editor_totp_reserved)) }
                        } else {
                            null
                        },
                        modifier = Modifier.weight(1f),
                        singleLine = true,
                    )
                    OutlinedTextField(
                        value = field.value,
                        onValueChange = { viewModel.updateCustomField(idx, field.copy(value = it)) },
                        label = { Text(stringResource(R.string.editor_field_value)) },
                        modifier = Modifier.weight(1f),
                        singleLine = true,
                    )
                    Checkbox(
                        checked = field.protected,
                        onCheckedChange = {
                            viewModel.updateCustomField(idx, field.copy(protected = it))
                        },
                    )
                    IconButton(onClick = { viewModel.removeCustomField(idx) }) {
                        Icon(Icons.Default.Delete, contentDescription = null)
                    }
                }
            }

            OutlinedButton(onClick = viewModel::addCustomField) {
                Icon(Icons.Default.Add, contentDescription = null)
                Text(stringResource(R.string.editor_add_field))
            }
        }
    }
}
