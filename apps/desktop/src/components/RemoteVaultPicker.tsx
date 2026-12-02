import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Plus, Trash2 } from 'lucide-react';
import type { Translations } from '../i18n/pt-BR';
import { api, type RemoteKind, type RemoteProfileInput } from '../lib/tauri';
import { useUiStore } from '../store/ui';
import { Button, Checkbox, Input, PasswordInput, SegmentedControl, Select } from '../ui';

interface Props {
  t: Translations;
  profileId: string;
  onProfileIdChange: (id: string) => void;
  /** Senha do servidor digitada agora (usada quando não há senha guardada no sistema). */
  backendPassword: string;
  onBackendPasswordChange: (pw: string) => void;
  onError: (message: string | null) => void;
}

/** Escolha de servidor WebDAV/Nextcloud e cadastro de novos servidores. */
export function RemoteVaultPicker({
  t,
  profileId,
  onProfileIdChange,
  backendPassword,
  onBackendPasswordChange,
  onError,
}: Props) {
  const queryClient = useQueryClient();
  const pushToast = useUiStore((s) => s.pushToast);
  const profilesQuery = useQuery({ queryKey: ['remote-profiles'], queryFn: () => api.listRemoteProfiles() });
  const profiles = profilesQuery.data ?? [];
  const selected = profiles.find((p) => p.id === profileId) ?? profiles[0];

  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [form, setForm] = useState({
    kind: 'webdav' as RemoteKind,
    name: '',
    url: '',
    username: '',
    password: '',
    remember: true,
    insecure: false,
    host: '',
    port: '22',
    path: '',
    authMethod: 'password' as 'password' | 'key',
    keyPath: '',
    /** Impressão digital mostrada ao usuário (ainda não confiada). */
    fingerprint: '',
    trusted: false,
  });
  const set = (patch: Partial<typeof form>) => setForm((f) => ({ ...f, ...patch }));
  const isSftp = form.kind === 'sftp';

  function buildInput(): RemoteProfileInput {
    return {
      kind: form.kind,
      name: form.name,
      url: form.url,
      username: form.username,
      allowInsecureHttp: form.insecure,
      rememberPassword: form.remember,
      password: form.password,
      host: form.host,
      port: Number(form.port) || 22,
      path: form.path,
      authMethod: form.authMethod,
      keyPath: form.keyPath,
      hostKey: form.trusted ? form.fingerprint : undefined,
    };
  }

  async function handleVerifyHost() {
    onError(null);
    setBusy(true);
    try {
      const fingerprint = await api.fetchSftpHostKey(form.host.trim(), Number(form.port) || 22);
      set({ fingerprint, trusted: false });
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleChooseKey() {
    const path = await api.chooseKeyFile();
    if (path) set({ keyPath: path });
  }

  const showForm = adding || profiles.length === 0;

  async function handleTest() {
    onError(null);
    setBusy(true);
    try {
      await api.testRemoteConnection(buildInput());
      pushToast({ kind: 'success', title: t.remoteTestOk });
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleSave() {
    onError(null);
    setBusy(true);
    try {
      const saved = await api.saveRemoteProfile(buildInput());
      await queryClient.invalidateQueries({ queryKey: ['remote-profiles'] });
      onProfileIdChange(saved.id);
      if (!form.remember) onBackendPasswordChange(form.password);
      setForm((f) => ({
        ...f,
        name: '',
        url: '',
        username: '',
        password: '',
        host: '',
        path: '',
        keyPath: '',
        fingerprint: '',
        trusted: false,
      }));
      setAdding(false);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleDelete() {
    if (!selected) return;
    onError(null);
    try {
      await api.deleteRemoteProfile(selected.id);
      await queryClient.invalidateQueries({ queryKey: ['remote-profiles'] });
      onProfileIdChange('');
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    }
  }

  if (showForm) {
    return (
      <div className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
        {profiles.length === 0 && <p className="text-xs text-fg-subtle">{t.remoteNoServers}</p>}
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {t.remoteName}
          <Input value={form.name} onChange={(e) => set({ name: e.target.value })} placeholder={t.remoteNamePlaceholder} />
        </label>
        <SegmentedControl
          value={form.kind}
          onChange={(v) => set({ kind: v, trusted: false })}
          ariaLabel={t.remoteServer}
          options={[
            { value: 'webdav', label: t.remoteKindWebdav },
            { value: 'sftp', label: t.remoteKindSftp },
          ]}
        />
        {isSftp ? (
          <>
            <div className="flex gap-2">
              <label className="flex min-w-0 flex-1 flex-col gap-1.5 text-xs font-medium text-fg-muted">
                {t.remoteHost}
                <Input
                  value={form.host}
                  onChange={(e) => set({ host: e.target.value, trusted: false, fingerprint: '' })}
                  className="font-mono"
                  autoComplete="off"
                />
              </label>
              <label className="flex w-24 flex-col gap-1.5 text-xs font-medium text-fg-muted">
                {t.remotePort}
                <Input
                  value={form.port}
                  onChange={(e) => set({ port: e.target.value, trusted: false, fingerprint: '' })}
                  inputMode="numeric"
                />
              </label>
            </div>
            <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
              {t.remotePath}
              <Input
                value={form.path}
                onChange={(e) => set({ path: e.target.value })}
                placeholder={t.remotePathPlaceholder}
                className="font-mono"
              />
            </label>
          </>
        ) : (
          <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
            {t.remoteUrl}
            <Input
              value={form.url}
              onChange={(e) => set({ url: e.target.value })}
              placeholder={t.remoteUrlPlaceholder}
              className="font-mono"
              inputMode="url"
            />
          </label>
        )}
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {t.remoteUser}
          <Input value={form.username} onChange={(e) => set({ username: e.target.value })} autoComplete="off" />
        </label>
        {isSftp && (
          <SegmentedControl
            value={form.authMethod}
            onChange={(v) => set({ authMethod: v })}
            ariaLabel={t.remoteServer}
            options={[
              { value: 'password', label: t.remoteAuthPassword },
              { value: 'key', label: t.remoteAuthKey },
            ]}
          />
        )}
        {isSftp && form.authMethod === 'key' && (
          <div className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
            {t.remoteKeyFile}
            <div className="flex items-center gap-2">
              <span className="min-w-0 flex-1 truncate font-mono font-normal text-fg-subtle">{form.keyPath || '—'}</span>
              <Button type="button" variant="secondary" size="md" onPress={() => void handleChooseKey()}>
                {t.remoteKeyChoose}
              </Button>
            </div>
          </div>
        )}
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {isSftp && form.authMethod === 'key' ? t.remoteKeyPassphrase : t.remotePassword}
          <PasswordInput
            value={form.password}
            onChange={(e) => set({ password: e.target.value })}
            aria-label={t.remotePassword}
            revealLabel={t.reveal}
            hideLabel={t.hide}
            capsLockLabel={t.capsLockOn}
          />
          {!isSftp && <span className="font-normal text-fg-subtle">{t.remotePasswordHint}</span>}
        </label>
        {isSftp && (
          <div className="flex flex-col gap-2 rounded-md border border-border p-3">
            {form.fingerprint ? (
              <>
                <p className="text-xs text-fg-muted">{t.remoteHostKeyPrompt}</p>
                <p className="break-all font-mono text-xs">{form.fingerprint}</p>
                <Checkbox isSelected={form.trusted} onChange={(v) => set({ trusted: v })}>
                  {t.remoteHostKeyTrust}
                </Checkbox>
              </>
            ) : (
              <Button
                type="button"
                variant="secondary"
                size="md"
                isLoading={busy}
                isDisabled={!form.host.trim()}
                onPress={() => void handleVerifyHost()}
              >
                {t.remoteHostKeyVerify}
              </Button>
            )}
          </div>
        )}
        <Checkbox isSelected={form.remember} onChange={(v) => set({ remember: v })}>
          {t.remoteRemember}
        </Checkbox>
        {!isSftp && (
          <Checkbox isSelected={form.insecure} onChange={(v) => set({ insecure: v })}>
            {t.remoteInsecure}
          </Checkbox>
        )}
        <div className="flex gap-2">
          <Button type="button" variant="secondary" size="md" isLoading={busy} onPress={() => void handleTest()}>
            {t.remoteTest}
          </Button>
          <Button type="button" variant="primary" size="md" isLoading={busy} onPress={() => void handleSave()}>
            {t.remoteSave}
          </Button>
          {profiles.length > 0 && (
            <Button type="button" variant="ghost" size="md" onPress={() => setAdding(false)}>
              {t.remoteCancel}
            </Button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-end gap-2">
        <Select
          label={t.remoteServer}
          options={profiles.map((p) => ({ id: p.id, label: p.name }))}
          selectedKey={selected?.id ?? ''}
          onSelectionChange={onProfileIdChange}
          className="flex-1 min-w-0"
        />
        <Button type="button" variant="secondary" size="md" onPress={() => setAdding(true)} aria-label={t.remoteNew}>
          <Plus className="h-4 w-4" aria-hidden="true" />
        </Button>
        <Button type="button" variant="ghost" size="md" onPress={() => void handleDelete()} aria-label={t.remoteDelete}>
          <Trash2 className="h-4 w-4" aria-hidden="true" />
        </Button>
      </div>
      {selected && <p className="truncate font-mono text-xs text-fg-subtle">{selected.url}</p>}
      {selected && !selected.hasStoredPassword && (
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {selected.kind === 'sftp' && selected.authMethod === 'key' ? t.remoteKeyPassphrase : t.remotePassword}
          <PasswordInput
            value={backendPassword}
            onChange={(e) => onBackendPasswordChange(e.target.value)}
            aria-label={t.remotePassword}
            revealLabel={t.reveal}
            hideLabel={t.hide}
            capsLockLabel={t.capsLockOn}
          />
        </label>
      )}
      {selected?.hasStoredPassword && <p className="text-xs text-fg-subtle">{t.remoteStoredPassword}</p>}
    </div>
  );
}
