import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Laptop, Smartphone, Terminal, TriangleAlert } from 'lucide-react';
import type { Translations } from '../i18n/pt-BR';
import { cn } from '../lib/cn';
import { isStale, relativeTime } from '../lib/relativeTime';
import { api, type SyncDevice } from '../lib/tauri';
import { Button, Input } from '../ui';
import { useUiStore } from '../store/ui';

export const SYNC_OVERVIEW_KEY = ['sync-overview'] as const;

export function useSyncOverview() {
  return useQuery({
    queryKey: SYNC_OVERVIEW_KEY,
    queryFn: () => api.getSyncOverview(),
    refetchInterval: 5000,
    retry: false,
  });
}

function DeviceIcon({ platform }: { platform: string }) {
  const cls = 'h-4 w-4';
  if (platform === 'android' || platform === 'ios') return <Smartphone className={cls} aria-hidden="true" />;
  if (platform === 'cli') return <Terminal className={cls} aria-hidden="true" />;
  return <Laptop className={cls} aria-hidden="true" />;
}

function DeviceRow({
  device,
  t,
  onForget,
}: {
  device: SyncDevice;
  t: Translations;
  onForget: (id: string) => void;
}) {
  const stale = isStale(device.lastSyncAt, 7);
  return (
    <div className="flex items-center justify-between gap-4 py-3.5">
      <div className="flex items-center gap-3 min-w-0">
        <span className="text-fg-subtle shrink-0">
          <DeviceIcon platform={device.platform} />
        </span>
        <div className="min-w-0">
          <p className="text-sm font-medium text-fg truncate">
            {device.name || device.id}
            {device.thisDevice && (
              <span className="ml-2 rounded-full bg-accent-subtle px-1.5 py-0.5 text-[10px] font-medium text-accent">
                {t.devicesThis}
              </span>
            )}
          </p>
          <p className="text-xs text-fg-muted truncate">
            {device.platform} · v{device.appVersion} · {relativeTime(device.lastSyncAt, t.syncLocale)}
          </p>
          {stale && (
            <p className="mt-0.5 flex items-center gap-1 text-xs text-warning">
              <TriangleAlert className="h-3 w-3" aria-hidden="true" />
              {t.devicesStale}
            </p>
          )}
        </div>
      </div>
      {!device.thisDevice && (
        <Button size="xs" variant="danger" onPress={() => onForget(device.id)}>
          {t.deviceForget}
        </Button>
      )}
    </div>
  );
}

export function SyncPanel({ t }: { t: Translations }) {
  const queryClient = useQueryClient();
  const { pushToast } = useUiStore();
  const overview = useSyncOverview();
  const [nameDraft, setNameDraft] = useState<string | null>(null);

  const refresh = () => queryClient.invalidateQueries({ queryKey: SYNC_OVERVIEW_KEY });
  const rename = useMutation({
    mutationFn: (name: string) => api.setDeviceName(name),
    onSuccess: async () => {
      setNameDraft(null);
      pushToast({ kind: 'success', title: t.deviceRenamedToast, durationMs: 1500 });
      await refresh();
    },
    onError: (e) => pushToast({ kind: 'warning', title: t.syncErrorToast, description: String(e) }),
  });
  const forget = useMutation({
    mutationFn: (id: string) => api.forgetDevice(id),
    onSuccess: async () => {
      pushToast({ kind: 'success', title: t.deviceForgetToast, durationMs: 1500 });
      await refresh();
    },
    onError: (e) => pushToast({ kind: 'warning', title: t.syncErrorToast, description: String(e) }),
  });

  const data = overview.data;
  const name = nameDraft ?? data?.thisDeviceName ?? '';

  return (
    <div className="flex flex-col">
      <div className="pb-3.5 border-b border-border">
        <h3 className="text-lg font-semibold tracking-tight text-fg">{t.syncSection}</h3>
      </div>
      {data && (
        <div className="divide-y divide-border">
          <div className="py-4">
            <p className="text-sm font-medium text-fg">{t.syncStatusTitle}</p>
            <p
              className={cn(
                'text-xs mt-0.5 leading-relaxed',
                data.lastError ? 'text-danger' : 'text-fg-muted',
              )}
            >
              {data.lastError
                ? `${t.syncStateError}: ${data.lastError}`
                : data.lastStatus === 'offline'
                  ? data.pending
                    ? `${t.syncStateOffline} · ${t.syncStatePending}`
                    : t.syncStateOffline
                  : data.lastSuccessAt
                    ? `${t.syncStateUpToDate} · ${t.syncStateSyncedAt.replace('{time}', relativeTime(data.lastSuccessAt, t.syncLocale))}`
                    : t.syncStateNever}
            </p>
          </div>

          <div className="py-4 flex flex-col gap-1.5">
            <p className="text-sm font-medium text-fg">{t.syncVaultIdLabel}</p>
            <p className="text-xs font-mono text-fg select-all break-all">{data.vaultId}</p>
            <p className="text-xs text-fg-muted leading-relaxed">{t.syncVaultIdDesc}</p>
          </div>

          <div className="py-4 flex items-end justify-between gap-6">
            <div className="flex-1 min-w-0">
              <label className="text-sm font-medium text-fg" htmlFor="device-name">
                {t.deviceRenameLabel}
              </label>
              <Input
                id="device-name"
                value={name}
                maxLength={60}
                onChange={(e) => setNameDraft(e.target.value)}
                className="mt-1.5"
              />
            </div>
            <Button
              size="xs"
              variant="secondary"
              isDisabled={nameDraft === null || nameDraft.trim() === '' || rename.isPending}
              onPress={() => rename.mutate(name)}
            >
              {t.deviceRenameSave}
            </Button>
          </div>

          <div className="py-4">
            <p className="text-sm font-medium text-fg">{t.devicesTitle}</p>
            <p className="text-xs text-fg-muted mt-0.5 leading-relaxed">{t.devicesDesc}</p>
            <div className="divide-y divide-border mt-2">
              {data.devices.length > 0 ? (
                data.devices.map((d) => (
                  <DeviceRow key={d.id} device={d} t={t} onForget={(id) => forget.mutate(id)} />
                ))
              ) : (
                <p className="py-3 text-xs text-fg-muted">{t.devicesEmpty}</p>
              )}
            </div>
            {data.devices.some((d) => !d.thisDevice) && (
              <p className="mt-2 text-[11px] text-fg-subtle leading-relaxed">{t.deviceForgetNote}</p>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
