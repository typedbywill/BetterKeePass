package app.betterkeepass.data

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.bkp_ffi.BkpException
import uniffi.bkp_ffi.EntryDetailsDto
import uniffi.bkp_ffi.EntryPatchDto
import uniffi.bkp_ffi.EntrySummaryDto
import uniffi.bkp_ffi.GroupNodeDto
import uniffi.bkp_ffi.HistoryEntrySummaryDto
import uniffi.bkp_ffi.MergeReportDto
import uniffi.bkp_ffi.NewEntryDto
import uniffi.bkp_ffi.OtpCodeDto
import uniffi.bkp_ffi.SftpProfileDto
import uniffi.bkp_ffi.PasskeyAssertionResultDto
import uniffi.bkp_ffi.PasskeyCreateRequestDto
import uniffi.bkp_ffi.PasskeyCreateResultDto
import uniffi.bkp_ffi.PasskeyInfoDto
import uniffi.bkp_ffi.SyncStatusDto
import uniffi.bkp_ffi.VaultHandle
import uniffi.bkp_ffi.WebDavProfileDto
import javax.inject.Inject
import javax.inject.Singleton

data class FileSnapshotMeta(
    val lastModifiedMs: Long?,
    val sizeBytes: Long?,
)

sealed interface VaultSessionState {
    data object Locked : VaultSessionState
    data class Unlocked(
        val uri: Uri,
        val displayName: String,
        val handle: VaultHandle,
        val snapshot: FileSnapshotMeta,
        /** Id do perfil quando o cofre vive em um servidor WebDAV (a sincronização é feita pelo Rust). */
        val remoteProfileId: String? = null,
    ) : VaultSessionState
}

sealed interface SaveResult {
    data object Saved : SaveResult

    /** Salvo depois de mesclar alterações feitas por fora (ex.: Syncthing). */
    data class Merged(val report: MergeReportDto) : SaveResult
}

/** Cópia conflitante (`*.sync-conflict-*` etc.) encontrada na pasta de sincronização. */
private data class ConflictCopy(val uri: Uri, val name: String)

private const val MAX_SAVE_ATTEMPTS = 4

private fun MergeReportDto?.plus(other: MergeReportDto?): MergeReportDto? = when {
    other == null -> this
    this == null -> other
    else -> MergeReportDto(
        added = added + other.added,
        updated = updated + other.updated,
        deleted = deleted + other.deleted,
        moved = moved + other.moved,
        unchanged = unchanged + other.unchanged,
    )
}

/** `true` se o merge alterou o cofre local. */
fun MergeReportDto.changed(): Boolean = added + updated + deleted + moved > 0u

@Singleton
class VaultRepository @Inject constructor(
    @ApplicationContext private val context: Context,
    private val settings: SettingsDataStore,
    private val remoteProfiles: RemoteProfileStore,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val _session = MutableStateFlow<VaultSessionState>(VaultSessionState.Locked)
    val session: StateFlow<VaultSessionState> = _session.asStateFlow()

    /** Serializa gravações: autofill, passkeys e UI podem salvar ao mesmo tempo. */
    private val saveMutex = Mutex()

    private val _syncEvents = MutableSharedFlow<MergeReportDto>(extraBufferCapacity = 4)

    /** Emitido quando um merge trouxe alterações de fora (a UI recarrega as listas). */
    val syncEvents: SharedFlow<MergeReportDto> = _syncEvents.asSharedFlow()

    private val _isOffline = MutableStateFlow(false)

    /** `true` quando o cofre está em um servidor que não responde (alterações ficam no cache local). */
    val isOffline: StateFlow<Boolean> = _isOffline.asStateFlow()

    @Volatile
    private var lastBackgroundMs: Long = 0L

    @Volatile
    private var cachedPasswordForMerge: String? = null

    @Volatile
    private var cachedKeyfileForMerge: ByteArray? = null

    suspend fun openVault(
        uri: Uri,
        password: String?,
        keyfileBytes: ByteArray?,
    ): VaultSessionState.Unlocked {
        if (RemoteUris.isRemote(uri)) return openRemoteVault(uri, password, keyfileBytes)
        // Metadados ANTES do conteúdo: se o arquivo mudar no meio, o próximo salvar detecta e mescla.
        val meta = withContext(Dispatchers.IO) { readFileMeta(uri) }
        val bytes = withContext(Dispatchers.IO) { readUriBytes(uri) }
        val displayName = withContext(Dispatchers.IO) { readDisplayName(uri) }

        val handle = withContext(Dispatchers.Default) {
            VaultHandle.open(bytes, password, keyfileBytes)
        }

        cachedPasswordForMerge = password
        cachedKeyfileForMerge = keyfileBytes?.copyOf()

        val unlocked = VaultSessionState.Unlocked(
            uri = uri,
            displayName = displayName,
            handle = handle,
            snapshot = meta,
        )
        _session.value = unlocked
        settings.addRecentVault(uri.toString(), displayName)
        return unlocked
    }

    private suspend fun openRemoteVault(
        uri: Uri,
        password: String?,
        keyfileBytes: ByteArray?,
    ): VaultSessionState.Unlocked {
        val id = RemoteUris.profileIdOf(uri) ?: throw IllegalArgumentException("URI de servidor inválida: $uri")
        val profile = remoteProfiles.get(id) ?: throw IllegalStateException("Servidor não encontrado.")
        val serverPassword = remoteProfiles.password(id)
            ?: throw IllegalStateException("A senha do servidor não está salva; edite o servidor e informe-a de novo.")
        val cacheDir = java.io.File(context.filesDir, "remote-cache").apply { mkdirs() }.absolutePath

        val handle = if (profile.isSftp) {
            val privateKey = if (profile.usesKey) {
                remoteProfiles.privateKey(id)
                    ?: throw IllegalStateException("A chave privada não está salva; edite o servidor e escolha-a de novo.")
            } else {
                ""
            }
            withContext(Dispatchers.IO) {
                VaultHandle.openSftp(
                    SftpProfileDto(profile.id, profile.host, profile.port.toUShort(), profile.username, profile.path, profile.hostKey, privateKey),
                    serverPassword,
                    cacheDir,
                    password,
                    keyfileBytes,
                )
            }
        } else {
            withContext(Dispatchers.IO) {
                VaultHandle.openWebdav(
                    WebDavProfileDto(profile.id, profile.url, profile.username, profile.allowInsecureHttp),
                    serverPassword,
                    cacheDir,
                    password,
                    keyfileBytes,
                )
            }
        }
        _isOffline.value = handle.openedOffline()
        cachedPasswordForMerge = password
        cachedKeyfileForMerge = keyfileBytes?.copyOf()

        val unlocked = VaultSessionState.Unlocked(
            uri = uri,
            displayName = profile.name,
            handle = handle,
            snapshot = FileSnapshotMeta(null, null),
            remoteProfileId = id,
        )
        _session.value = unlocked
        settings.addRecentVault(uri.toString(), profile.name)
        return unlocked
    }

    suspend fun createVault(
        uri: Uri,
        vaultName: String?,
        password: String,
        keyfileBytes: ByteArray?,
    ): VaultSessionState.Unlocked {
        val handle = withContext(Dispatchers.Default) {
            VaultHandle.create(vaultName, password, keyfileBytes)
        }
        val bytes = withContext(Dispatchers.Default) { handle.save() }
        withContext(Dispatchers.IO) { writeUriBytes(uri, bytes) }
        val meta = withContext(Dispatchers.IO) { readFileMeta(uri) }
        val displayName = withContext(Dispatchers.IO) { readDisplayName(uri) }

        cachedPasswordForMerge = password
        cachedKeyfileForMerge = keyfileBytes?.copyOf()

        val unlocked = VaultSessionState.Unlocked(
            uri = uri,
            displayName = displayName,
            handle = handle,
            snapshot = meta,
        )
        _session.value = unlocked
        settings.addRecentVault(uri.toString(), displayName)
        return unlocked
    }

    /**
     * Grava o cofre. Se o arquivo mudou por fora (Syncthing, outro dispositivo), mescla o que chegou
     * antes de gravar, em vez de sobrescrever. Cópias conflitantes da pasta de sincronização também
     * são absorvidas.
     */
    suspend fun saveVault(): SaveResult = saveMutex.withLock { saveLocked() }

    private suspend fun saveLocked(): SaveResult {
        val first = unlocked()
        if (first.remoteProfileId != null) return saveRemote(first)
        var merged: MergeReportDto? = null
        repeat(MAX_SAVE_ATTEMPTS) {
            val current = unlocked()
            val remoteMeta = withContext(Dispatchers.IO) { readFileMeta(current.uri) }
            val remoteChanged = hasConflict(current.snapshot, remoteMeta)
            val copies = listConflictCopies(current)

            merged = merged.plus(pullChanges(current, remoteChanged, copies))

            val bytes = withContext(Dispatchers.Default) { current.handle.save() }
            val beforeWrite = withContext(Dispatchers.IO) { readFileMeta(current.uri) }
            if (hasConflict(remoteMeta, beforeWrite)) {
                // Mudou de novo durante o merge: refaz a partir do estado atual do arquivo.
                _session.value = current.copy(snapshot = remoteMeta)
                return@repeat
            }

            withContext(Dispatchers.IO) { writeUriBytes(current.uri, bytes) }
            val updatedMeta = withContext(Dispatchers.IO) { readFileMeta(current.uri) }
            _session.value = current.copy(snapshot = updatedMeta)
            withContext(Dispatchers.IO) { copies.forEach(::archiveConflictCopy) }

            val report = merged
            if (report != null && report.changed()) _syncEvents.tryEmit(report)
            return if (report != null) SaveResult.Merged(report) else SaveResult.Saved
        }
        throw IllegalStateException("O arquivo continua sendo alterado por outro app; tente novamente.")
    }

    /** Servidor: o Rust mescla o que mudou lá, grava com `If-Match` e guarda offline se não houver rede. */
    private suspend fun saveRemote(current: VaultSessionState.Unlocked): SaveResult {
        val report = runRemoteSync(current, dirty = true)
        return if (report.changed()) SaveResult.Merged(report) else SaveResult.Saved
    }

    private suspend fun runRemoteSync(current: VaultSessionState.Unlocked, dirty: Boolean): MergeReportDto {
        val r = withContext(Dispatchers.IO) { current.handle.syncRemote(dirty) }
        _isOffline.value = r.status == SyncStatusDto.OFFLINE
        val report = MergeReportDto(
            added = r.added,
            updated = r.updated,
            deleted = r.deleted,
            moved = r.moved,
            unchanged = 0u,
        )
        if (report.changed()) _syncEvents.tryEmit(report)
        return report
    }

    /**
     * Traz para o cofre aberto o que mudou no arquivo por fora. Grava só se absorveu cópias
     * conflitantes (para não gerar uma nova sincronização à toa). Devolve `null` se nada mudou.
     */
    suspend fun syncFromRemote(): MergeReportDto? = saveMutex.withLock {
        val current = _session.value as? VaultSessionState.Unlocked ?: return@withLock null
        if (current.remoteProfileId != null) return@withLock syncFromServer(current)
        val remoteMeta = withContext(Dispatchers.IO) { readFileMeta(current.uri) }
        val remoteChanged = hasConflict(current.snapshot, remoteMeta)
        val copies = listConflictCopies(current)
        if (!remoteChanged && copies.isEmpty()) return@withLock null

        if (copies.isNotEmpty()) {
            return@withLock (saveLocked() as? SaveResult.Merged)?.report
        }
        val report = pullChanges(current, remoteChanged = true, copies = emptyList())
        _session.value = current.copy(snapshot = remoteMeta)
        if (report != null && report.changed()) _syncEvents.tryEmit(report)
        report
    }

    private suspend fun syncFromServer(current: VaultSessionState.Unlocked): MergeReportDto? {
        val needs = try {
            withContext(Dispatchers.IO) { current.handle.remoteNeedsSync() }
        } catch (_: BkpException.Network) {
            _isOffline.value = true
            return null
        }
        return if (needs) runRemoteSync(current, dirty = false) else null.also { _isOffline.value = false }
    }

    /** Mescla o arquivo (se mudou) e as cópias conflitantes no cofre aberto. */
    private suspend fun pullChanges(
        current: VaultSessionState.Unlocked,
        remoteChanged: Boolean,
        copies: List<ConflictCopy>,
    ): MergeReportDto? {
        var report: MergeReportDto? = null
        if (remoteChanged) {
            val bytes = withContext(Dispatchers.IO) { readUriBytes(current.uri) }
            report = mergeBytes(current, bytes)
        }
        for (copy in copies) {
            // Uma cópia ilegível não pode impedir o salvamento; ela só não é arquivada.
            runCatching {
                val bytes = withContext(Dispatchers.IO) { readUriBytes(copy.uri) }
                report = report.plus(mergeBytes(current, bytes))
            }
        }
        return report
    }

    private suspend fun mergeBytes(current: VaultSessionState.Unlocked, bytes: ByteArray): MergeReportDto =
        withContext(Dispatchers.Default) {
            current.handle.mergeFromBytes(bytes, cachedPasswordForMerge, cachedKeyfileForMerge)
        }

    private fun unlocked(): VaultSessionState.Unlocked =
        _session.value as? VaultSessionState.Unlocked ?: throw BkpException.Locked()

    private suspend fun listConflictCopies(current: VaultSessionState.Unlocked): List<ConflictCopy> {
        val treeUri = settings.getSyncFolder(current.uri.toString())?.let(Uri::parse) ?: return emptyList()
        return withContext(Dispatchers.IO) {
            runCatching {
                val children = DocumentsContract.buildChildDocumentsUriUsingTree(
                    treeUri,
                    DocumentsContract.getTreeDocumentId(treeUri),
                )
                val cols = arrayOf(
                    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                )
                buildList {
                    context.contentResolver.query(children, cols, null, null, null)?.use { cursor ->
                        while (cursor.moveToNext()) {
                            val name = cursor.getString(1) ?: continue
                            if (ConflictNames.isConflictCopy(name, current.displayName)) {
                                add(
                                    ConflictCopy(
                                        DocumentsContract.buildDocumentUriUsingTree(treeUri, cursor.getString(0)),
                                        name,
                                    ),
                                )
                            }
                        }
                    }
                }
            }.getOrDefault(emptyList())
        }
    }

    /** Renomeia a cópia para `.merged` para não ser mesclada de novo (falhar aqui é inofensivo). */
    private fun archiveConflictCopy(copy: ConflictCopy) {
        runCatching {
            DocumentsContract.renameDocument(context.contentResolver, copy.uri, copy.name + ".merged")
        }
    }

    fun lock() {
        val current = _session.value
        if (current is VaultSessionState.Unlocked) {
            current.handle.lock()
        }
        _isOffline.value = false
        cachedPasswordForMerge = null
        cachedKeyfileForMerge?.fill(0)
        cachedKeyfileForMerge = null
        _session.value = VaultSessionState.Locked
    }

    fun onAppBackgrounded() {
        lastBackgroundMs = System.currentTimeMillis()
        scope.launch {
            val timeoutMinutes = settings.lockTimeoutMinutes.first()
            if (timeoutMinutes == 0) {
                lock()
            }
        }
    }

    fun onAppForegrounded() {
        if (lastBackgroundMs == 0L) return
        val elapsedMs = System.currentTimeMillis() - lastBackgroundMs
        scope.launch {
            val timeoutMinutes = settings.lockTimeoutMinutes.first()
            if (timeoutMinutes >= 0 && elapsedMs >= timeoutMinutes * 60_000L) {
                lock()
            } else {
                // Voltou para o app sem bloquear: puxa o que o Syncthing/outro dispositivo alterou.
                runCatching { syncFromRemote() }
            }
        }
    }

    suspend fun readBytesFromUri(uri: Uri): ByteArray = withContext(Dispatchers.IO) {
        readUriBytes(uri)
    }

    suspend fun search(query: String): List<EntrySummaryDto> = withHandle { it.search(query) }

    suspend fun listEntries(groupPath: String?): List<EntrySummaryDto> =
        withHandle { it.listEntries(groupPath, false) }

    suspend fun groupTree(): GroupNodeDto = withHandle { it.groupTree() }

    suspend fun entryDetails(uuid: String): EntryDetailsDto = withHandle { it.entryDetails(uuid) }

    suspend fun revealPassword(uuid: String): String = withHandle { it.revealPassword(uuid) }

    suspend fun revealField(uuid: String, name: String): String? =
        withHandle { it.revealField(uuid, name) }

    suspend fun totp(uuid: String): OtpCodeDto = withHandle { it.totp(uuid) }

    suspend fun history(uuid: String): List<HistoryEntrySummaryDto> =
        withHandle { it.history(uuid) }

    suspend fun restoreHistory(uuid: String, index: UInt) =
        withHandle { it.restoreHistory(uuid, index) }

    suspend fun addEntry(input: NewEntryDto): String = withHandle { it.addEntry(input) }

    suspend fun updateEntry(uuid: String, patch: EntryPatchDto) =
        withHandle { it.updateEntry(uuid, patch) }

    suspend fun deleteEntry(uuid: String, permanent: Boolean) =
        withHandle { it.deleteEntry(uuid, permanent) }

    suspend fun findByUrlOrPackage(domain: String?, packageName: String?): List<EntrySummaryDto> =
        withHandle { it.findByUrlOrPackage(domain, packageName) }

    suspend fun passkeyCreate(req: PasskeyCreateRequestDto): PasskeyCreateResultDto =
        withHandle { it.passkeyCreate(req) }

    suspend fun passkeyGetAssertion(
        rpId: String,
        allowIds: List<String>,
        clientDataHashB64: String,
        userVerified: Boolean,
    ): PasskeyAssertionResultDto =
        withHandle { it.passkeyGetAssertion(rpId, allowIds, clientDataHashB64, userVerified) }

    suspend fun passkeyList(rpId: String?): List<PasskeyInfoDto> =
        withHandle { it.passkeyList(rpId) }

    private suspend fun <T> withHandle(block: (VaultHandle) -> T): T {
        val current = _session.value as? VaultSessionState.Unlocked
            ?: throw BkpException.Locked()
        return withContext(Dispatchers.Default) {
            block(current.handle)
        }
    }

    private fun readUriBytes(uri: Uri): ByteArray {
        return context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
            ?: throw IllegalStateException("Não foi possível abrir o arquivo: $uri")
    }

    private fun writeUriBytes(uri: Uri, bytes: ByteArray) {
        context.contentResolver.openOutputStream(uri, "wt")?.use { out ->
            out.write(bytes)
            out.flush()
        } ?: throw IllegalStateException("Não foi possível gravar o arquivo: $uri")
    }

    private fun readDisplayName(uri: Uri): String {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) {
                        return cursor.getString(idx) ?: "Vault.kdbx"
                    }
                }
            }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "Vault.kdbx"
    }

    private fun readFileMeta(uri: Uri): FileSnapshotMeta {
        val cols = arrayOf(
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            OpenableColumns.SIZE,
        )
        return runCatching {
            context.contentResolver.query(uri, cols, null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val modIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                    val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                    val modified = if (modIdx >= 0 && !cursor.isNull(modIdx)) cursor.getLong(modIdx) else null
                    val size = if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) cursor.getLong(sizeIdx) else null
                    FileSnapshotMeta(modified, size)
                } else {
                    FileSnapshotMeta(null, null)
                }
            } ?: FileSnapshotMeta(null, null)
        }.getOrDefault(FileSnapshotMeta(null, null))
    }

    private fun hasConflict(local: FileSnapshotMeta, remote: FileSnapshotMeta): Boolean {
        val mtimeChanged = local.lastModifiedMs != null &&
            remote.lastModifiedMs != null &&
            local.lastModifiedMs != remote.lastModifiedMs
        val sizeChanged = local.sizeBytes != null &&
            remote.sizeBytes != null &&
            local.sizeBytes != remote.sizeBytes
        return mtimeChanged || sizeChanged
    }
}
