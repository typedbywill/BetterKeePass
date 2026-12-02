import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Plus, Trash2 } from 'lucide-react';
import type { Translations } from '../i18n/pt-BR';
import { api } from '../lib/tauri';
import { useUiStore } from '../store/ui';
import { Button, Checkbox, Input, PasswordInput, Select } from '../ui';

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
    name: '',
    url: '',
    username: '',
    password: '',
    remember: true,
    insecure: false,
  });
  const set = (patch: Partial<typeof form>) => setForm((f) => ({ ...f, ...patch }));

  const showForm = adding || profiles.length === 0;

  async function handleTest() {
    onError(null);
    setBusy(true);
    try {
      await api.testRemoteConnection(form.url.trim(), form.username.trim(), form.password, form.insecure);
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
      const saved = await api.saveRemoteProfile({
        name: form.name,
        url: form.url,
        username: form.username,
        allowInsecureHttp: form.insecure,
        rememberPassword: form.remember,
        password: form.password,
      });
      await queryClient.invalidateQueries({ queryKey: ['remote-profiles'] });
      onProfileIdChange(saved.id);
      if (!form.remember) onBackendPasswordChange(form.password);
      setForm((f) => ({ ...f, name: '', url: '', username: '', password: '' }));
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
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {t.remoteUser}
          <Input value={form.username} onChange={(e) => set({ username: e.target.value })} autoComplete="off" />
        </label>
        <label className="flex flex-col gap-1.5 text-xs font-medium text-fg-muted">
          {t.remotePassword}
          <PasswordInput
            value={form.password}
            onChange={(e) => set({ password: e.target.value })}
            aria-label={t.remotePassword}
            revealLabel={t.reveal}
            hideLabel={t.hide}
            capsLockLabel={t.capsLockOn}
          />
          <span className="font-normal text-fg-subtle">{t.remotePasswordHint}</span>
        </label>
        <Checkbox isSelected={form.remember} onChange={(v) => set({ remember: v })}>
          {t.remoteRemember}
        </Checkbox>
        <Checkbox isSelected={form.insecure} onChange={(v) => set({ insecure: v })}>
          {t.remoteInsecure}
        </Checkbox>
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
          {t.remotePassword}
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
