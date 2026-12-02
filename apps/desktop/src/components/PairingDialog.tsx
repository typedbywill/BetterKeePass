import { useCallback, useEffect, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Link2 } from 'lucide-react';
import type { Translations } from '../i18n/pt-BR';
import { api, type PendingPairing } from '../lib/tauri';
import { Button, Dialog } from '../ui';

interface PairingDialogProps {
  t: Translations;
}

/** Exibe o código de pareamento solicitado por uma extensão de navegador (mesmo com o cofre bloqueado). */
export function PairingDialog({ t }: PairingDialogProps) {
  const queryClient = useQueryClient();
  const [pending, setPending] = useState<PendingPairing | null>(null);

  const refresh = useCallback(async () => {
    setPending(await api.getPendingPairing());
    await queryClient.invalidateQueries({ queryKey: ['paired-browsers'] });
  }, [queryClient]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void refresh();
    void api.onPairingChanged(() => void refresh()).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [refresh]);

  const [before, after] = t.pairingDesc.split('{name}');

  return (
    <Dialog
      isOpen={pending !== null}
      onOpenChange={(open) => {
        if (!open) {
          void api.cancelPairing();
          setPending(null);
        }
      }}
      title={t.pairingTitle}
      closeLabel={t.close}
      size="sm"
    >
      <div className="p-5 flex flex-col gap-4">
        <div className="flex items-start gap-2.5 text-sm text-fg leading-relaxed">
          <Link2 className="h-4 w-4 text-accent shrink-0 mt-1" aria-hidden="true" />
          <p>
            {before}
            <strong>{pending?.browserName}</strong>
            {after}
          </p>
        </div>
        <div
          className="rounded-lg border border-border bg-bg-muted py-4 text-center font-mono text-3xl font-semibold tracking-[0.35em] text-accent select-all"
          aria-live="polite"
        >
          {pending?.code}
        </div>
        <p className="text-xs text-fg-muted leading-relaxed">{t.pairingWarn}</p>
        <div className="flex justify-end">
          <Button
            variant="secondary"
            onPress={() => {
              void api.cancelPairing();
              setPending(null);
            }}
          >
            {t.pairingCancel}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
