package app.betterkeepass.ui.unlock

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.Delete
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.launch
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.foundation.clickable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.material3.Button
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.betterkeepass.R
import app.betterkeepass.data.RemoteProfile
import app.betterkeepass.ui.components.PasswordField
import app.betterkeepass.ui.theme.BkpTheme

/** Lista os servidores WebDAV salvos e permite cadastrar novos. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RemoteServersSheet(
    onDismiss: () -> Unit,
    onSelect: (RemoteProfile) -> Unit,
    viewModel: RemoteServersViewModel = hiltViewModel(),
) {
    val profiles by viewModel.profiles.collectAsStateWithLifecycle()
    val form by viewModel.form.collectAsStateWithLifecycle()
    var adding by remember { mutableStateOf(false) }

    var draft by remember { mutableStateOf(RemoteServerDraft()) }
    val scope = rememberCoroutineScope()
    val keyPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch { viewModel.readKey(uri)?.let { draft = draft.copy(privateKey = it) } }
    }

    LaunchedEffect(form.saved) {
        if (form.saved) {
            adding = false
            draft = RemoteServerDraft()
            viewModel.resetForm()
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(stringResource(R.string.server_title), style = MaterialTheme.typography.titleLarge)

            if (!adding && profiles.isNotEmpty()) {
                profiles.forEach { profile ->
                    ListItem(
                        headlineContent = { Text(profile.name) },
                        supportingContent = { Text(if (profile.isSftp) "sftp://${profile.username}@${profile.host}" else profile.url, maxLines = 1) },
                        leadingContent = { Icon(Icons.Outlined.Cloud, null, tint = BkpTheme.colors.accent) },
                        trailingContent = {
                            IconButton(onClick = { viewModel.delete(profile) }) {
                                Icon(Icons.Outlined.Delete, stringResource(R.string.server_delete))
                            }
                        },
                        modifier = Modifier.clickable { onSelect(profile) },
                    )
                }
                HorizontalDivider()
                OutlinedButton(onClick = { adding = true }, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Outlined.Add, null)
                    Text(stringResource(R.string.server_new), modifier = Modifier.padding(start = 8.dp))
                }
            } else {
                if (profiles.isEmpty()) {
                    Text(
                        stringResource(R.string.server_none),
                        style = MaterialTheme.typography.bodyMedium,
                        color = BkpTheme.colors.fgSubtle,
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = !draft.sftp,
                        onClick = { draft = draft.copy(sftp = false) },
                        label = { Text(stringResource(R.string.server_kind_webdav)) },
                    )
                    FilterChip(
                        selected = draft.sftp,
                        onClick = { draft = draft.copy(sftp = true) },
                        label = { Text(stringResource(R.string.server_kind_sftp)) },
                    )
                }
                OutlinedTextField(
                    value = draft.name,
                    onValueChange = { draft = draft.copy(name = it) },
                    label = { Text(stringResource(R.string.server_name)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (draft.sftp) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = draft.host,
                            onValueChange = { draft = draft.copy(host = it, trustedHostKey = "") ; viewModel.resetForm() },
                            label = { Text(stringResource(R.string.server_host)) },
                            singleLine = true,
                            keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = KeyboardType.Uri),
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = draft.port,
                            onValueChange = { draft = draft.copy(port = it.filter(Char::isDigit).take(5), trustedHostKey = "") ; viewModel.resetForm() },
                            label = { Text(stringResource(R.string.server_port)) },
                            singleLine = true,
                            keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.width(96.dp),
                        )
                    }
                    OutlinedTextField(
                        value = draft.path,
                        onValueChange = { draft = draft.copy(path = it) },
                        label = { Text(stringResource(R.string.server_path)) },
                        placeholder = { Text("Documentos/Cofre.kdbx") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    OutlinedTextField(
                        value = draft.url,
                        onValueChange = { draft = draft.copy(url = it) },
                        label = { Text(stringResource(R.string.server_url)) },
                        placeholder = { Text("https://nuvem.exemplo.com/remote.php/dav/files/ana/Cofre.kdbx") },
                        singleLine = true,
                        keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(
                            keyboardType = KeyboardType.Uri,
                            imeAction = ImeAction.Next,
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                OutlinedTextField(
                    value = draft.username,
                    onValueChange = { draft = draft.copy(username = it) },
                    label = { Text(stringResource(R.string.server_user)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (draft.sftp) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilterChip(
                            selected = !draft.usesKey,
                            onClick = { draft = draft.copy(usesKey = false) },
                            label = { Text(stringResource(R.string.server_auth_password)) },
                        )
                        FilterChip(
                            selected = draft.usesKey,
                            onClick = { draft = draft.copy(usesKey = true) },
                            label = { Text(stringResource(R.string.server_auth_key)) },
                        )
                    }
                    if (draft.usesKey) {
                        OutlinedButton(onClick = { keyPicker.launch(arrayOf("*/*")) }, modifier = Modifier.fillMaxWidth()) {
                            Text(
                                stringResource(
                                    if (draft.privateKey.isBlank()) R.string.server_key_choose else R.string.server_key_chosen,
                                ),
                            )
                        }
                    }
                }
                PasswordField(
                    value = draft.password,
                    onValueChange = { draft = draft.copy(password = it) },
                    label = stringResource(if (draft.sftp && draft.usesKey) R.string.server_key_passphrase else R.string.server_password),
                    supportingText = if (draft.sftp) null else stringResource(R.string.server_password_hint),
                    imeAction = ImeAction.Done,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (draft.sftp) {
                    val fp = form.fingerprint
                    when {
                        draft.trustedHostKey.isNotEmpty() ->
                            Text(
                                stringResource(R.string.server_host_key_trusted, draft.trustedHostKey),
                                style = MaterialTheme.typography.bodySmall,
                                color = BkpTheme.colors.accent,
                            )
                        fp != null -> {
                            Text(stringResource(R.string.server_host_key_prompt), style = MaterialTheme.typography.bodySmall)
                            Text(fp, style = MaterialTheme.typography.bodySmall.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace))
                            Button(onClick = { draft = draft.copy(trustedHostKey = fp) }) {
                                Text(stringResource(R.string.server_host_key_trust))
                            }
                        }
                        else -> OutlinedButton(
                            onClick = { viewModel.verifyHost(draft.host, draft.port) },
                            enabled = !form.busy && draft.host.isNotBlank(),
                        ) { Text(stringResource(R.string.server_host_key_verify)) }
                    }
                } else {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier
                            .fillMaxWidth()
                            .toggleable(
                                value = draft.allowInsecure,
                                role = Role.Checkbox,
                                onValueChange = { draft = draft.copy(allowInsecure = it) },
                            ),
                    ) {
                        Checkbox(checked = draft.allowInsecure, onCheckedChange = null)
                        Text(stringResource(R.string.server_insecure), style = MaterialTheme.typography.bodyMedium)
                    }
                }
                form.message?.let {
                    val ok = !form.isError
                    Text(
                        if (ok) stringResource(R.string.server_test_ok) else it,
                        color = if (ok) BkpTheme.colors.accent else BkpTheme.colors.danger,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                val secretOk = draft.password.isNotEmpty() || (draft.sftp && draft.usesKey)
                val target = if (draft.sftp) {
                    draft.host.isNotBlank() && draft.path.isNotBlank() && draft.trustedHostKey.isNotEmpty() &&
                        (!draft.usesKey || draft.privateKey.isNotBlank())
                } else {
                    draft.url.isNotBlank()
                }
                val ready = target && draft.username.isNotBlank() && secretOk && draft.name.isNotBlank()
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedButton(
                        onClick = { viewModel.test(draft) },
                        enabled = !form.busy && target && secretOk,
                    ) { Text(stringResource(R.string.server_test)) }
                    Button(
                        onClick = { viewModel.save(draft) },
                        enabled = !form.busy && ready,
                    ) { Text(stringResource(R.string.server_save)) }
                    if (form.busy) CircularProgressIndicator(modifier = Modifier.padding(4.dp))
                }
            }
        }
    }
}
