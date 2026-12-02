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
import androidx.compose.material3.Checkbox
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

    var name by remember { mutableStateOf("") }
    var url by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var insecure by remember { mutableStateOf(false) }

    LaunchedEffect(form.saved) {
        if (form.saved) {
            adding = false
            name = ""; url = ""; username = ""; password = ""; insecure = false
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
                        supportingContent = { Text(profile.url, maxLines = 1) },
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
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(R.string.server_name)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = url,
                    onValueChange = { url = it },
                    label = { Text(stringResource(R.string.server_url)) },
                    placeholder = { Text("https://nuvem.exemplo.com/remote.php/dav/files/ana/Cofre.kdbx") },
                    singleLine = true,
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Next,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    label = { Text(stringResource(R.string.server_user)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                PasswordField(
                    value = password,
                    onValueChange = { password = it },
                    label = stringResource(R.string.server_password),
                    supportingText = stringResource(R.string.server_password_hint),
                    imeAction = ImeAction.Done,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier
                        .fillMaxWidth()
                        .toggleable(value = insecure, role = Role.Checkbox, onValueChange = { insecure = it }),
                ) {
                    Checkbox(checked = insecure, onCheckedChange = null)
                    Text(stringResource(R.string.server_insecure), style = MaterialTheme.typography.bodyMedium)
                }
                form.message?.let {
                    val ok = !form.isError
                    Text(
                        if (ok) stringResource(R.string.server_test_ok) else it,
                        color = if (ok) BkpTheme.colors.accent else BkpTheme.colors.danger,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                val ready = url.isNotBlank() && username.isNotBlank() && password.isNotEmpty() && name.isNotBlank()
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedButton(
                        onClick = { viewModel.test(url, username, password, insecure) },
                        enabled = !form.busy && url.isNotBlank() && password.isNotEmpty(),
                    ) { Text(stringResource(R.string.server_test)) }
                    Button(
                        onClick = { viewModel.save(name, url, username, password, insecure) },
                        enabled = !form.busy && ready,
                    ) { Text(stringResource(R.string.server_save)) }
                    if (form.busy) CircularProgressIndicator(modifier = Modifier.padding(4.dp))
                }
            }
        }
    }
}
