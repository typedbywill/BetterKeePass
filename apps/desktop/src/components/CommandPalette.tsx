import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  EyeOff,
  Folder,
  HeartPulse,
  HelpCircle,
  KeyRound,
  Lock,
  Monitor,
  Moon,
  Palette,
  Plus,
  Search,
  Settings,
  Sun,
} from 'lucide-react';
import type { Translations } from '../i18n/pt-BR';
import { cn } from '../lib/cn';
import { ancestorUuidsForPath, flattenGroups, matchScore, type FlatGroup } from '../lib/navigation';
import { api, type EntrySummary, type GroupNode } from '../lib/tauri';
import { THEME_PRESETS } from '../lib/theme';
import { useUiStore } from '../store/ui';
import { Avatar, Badge, Dialog, Kbd } from '../ui';

type PaletteItem =
  | {
      kind: 'command';
      id: string;
      label: string;
      icon: ReactNode;
      shortcut?: string;
      run: () => void;
    }
  | {
      kind: 'entry';
      id: string;
      entry: EntrySummary;
    }
  | {
      kind: 'folder';
      id: string;
      folder: FlatGroup;
    };

const MAX_ENTRIES = 40;
const MAX_FOLDERS = 8;

export function CommandPalette({
  t,
  entries,
  tree,
}: {
  t: Translations;
  entries: EntrySummary[];
  tree?: GroupNode;
}) {
  const {
    commandPaletteOpen,
    setCommandPaletteOpen,
    setSelectedEntryId,
    setGroupFilter,
    setGroupExpanded,
    groupFilter,
    togglePresentationMode,
    setActiveView,
    setEntryModalOpen,
    setShortcutsOpen,
    setTheme,
    setThemePreset,
    setUnlocked,
    presentationMode,
    clipboardClearSeconds,
    pushToast,
  } = useUiStore();

  const [filter, setFilter] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const listRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (commandPaletteOpen) {
      setFilter('');
      setActiveIndex(0);
    }
  }, [commandPaletteOpen]);

  const commands = useMemo<Extract<PaletteItem, { kind: 'command' }>[]>(
    () => [
      {
        kind: 'command',
        id: 'new-entry',
        label: t.newEntry,
        icon: <Plus className="h-3.5 w-3.5 text-accent" aria-hidden="true" />,
        shortcut: 'Ctrl+N',
        run: () => {
          setCommandPaletteOpen(false);
          setEntryModalOpen(true);
        },
      },
      {
        kind: 'command',
        id: 'presentation',
        label: t.presentationMode,
        icon: <EyeOff className="h-3.5 w-3.5" aria-hidden="true" />,
        shortcut: 'Ctrl+Shift+P',
        run: () => {
          togglePresentationMode();
          setCommandPaletteOpen(false);
        },
      },
      {
        kind: 'command',
        id: 'health',
        label: t.health,
        icon: <HeartPulse className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setActiveView('health');
          setCommandPaletteOpen(false);
        },
      },
      {
        kind: 'command',
        id: 'settings',
        label: t.settings,
        icon: <Settings className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setActiveView('settings');
          setCommandPaletteOpen(false);
        },
      },
      {
        kind: 'command',
        id: 'theme-light',
        label: `${t.themeLabel}: ${t.themeLight}`,
        icon: <Sun className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setTheme('light');
          setCommandPaletteOpen(false);
        },
      },
      {
        kind: 'command',
        id: 'theme-dark',
        label: `${t.themeLabel}: ${t.themeDark}`,
        icon: <Moon className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setTheme('dark');
          setCommandPaletteOpen(false);
        },
      },
      {
        kind: 'command',
        id: 'theme-system',
        label: `${t.themeLabel}: ${t.themeSystem}`,
        icon: <Monitor className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setTheme('system');
          setCommandPaletteOpen(false);
        },
      },
      ...THEME_PRESETS.map((preset) => ({
        kind: 'command' as const,
        id: `theme-preset-${preset.id}`,
        label: `${t.themeLabel}: ${preset.name}`,
        icon: <Palette className="h-3.5 w-3.5" aria-hidden="true" />,
        run: () => {
          setThemePreset(preset.id);
          setCommandPaletteOpen(false);
        },
      })),
      {
        kind: 'command',
        id: 'shortcuts',
        label: t.shortcutsTitle,
        icon: <HelpCircle className="h-3.5 w-3.5" aria-hidden="true" />,
        shortcut: '?',
        run: () => {
          setCommandPaletteOpen(false);
          setShortcutsOpen(true);
        },
      },
      {
        kind: 'command',
        id: 'lock',
        label: t.lockVault,
        icon: <Lock className="h-3.5 w-3.5" aria-hidden="true" />,
        shortcut: 'Ctrl+L',
        run: () => {
          void api.lockVault().then(() => {
            setCommandPaletteOpen(false);
            setUnlocked(false);
          });
        },
      },
    ],
    [
      t,
      setCommandPaletteOpen,
      setEntryModalOpen,
      togglePresentationMode,
      setActiveView,
      setTheme,
      setThemePreset,
      setShortcutsOpen,
      setUnlocked,
    ],
  );

  const q = filter.trim();

  const filteredCommands = useMemo(
    () => commands.filter((c) => matchScore(c.label, q) > 0),
    [commands, q],
  );

  const allFolders = useMemo(() => flattenGroups(tree), [tree]);

  const filteredFolders = useMemo(() => {
    if (!q) return allFolders.filter((f) => f.ancestors.length === 0).slice(0, 6);
    return allFolders
      .map((folder) => ({
        folder,
        score: Math.max(matchScore(folder.name, q) + 5, matchScore(folder.path, q)),
      }))
      .filter((x) => x.score > 5)
      .sort((a, b) => b.score - a.score)
      .slice(0, MAX_FOLDERS)
      .map((x) => x.folder);
  }, [allFolders, q]);

  const filteredEntries = useMemo(() => {
    const visible = entries.filter((e) => !e.groupPath.startsWith('Recycle Bin'));
    if (!q) return visible.slice(0, 8);
    return visible
      .map((entry) => {
        const score = Math.max(
          matchScore(entry.title, q) * 1.5,
          matchScore(entry.username, q),
          matchScore(entry.url, q),
          matchScore(entry.groupPath, q) * 0.6,
        );
        return { entry, score };
      })
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score || a.entry.title.localeCompare(b.entry.title))
      .slice(0, MAX_ENTRIES)
      .map((x) => x.entry);
  }, [entries, q]);

  const flatItems = useMemo<PaletteItem[]>(() => {
    const entryItems: PaletteItem[] = filteredEntries.map((entry) => ({
      kind: 'entry',
      id: entry.uuid,
      entry,
    }));
    const folderItems: PaletteItem[] = filteredFolders.map((folder) => ({
      kind: 'folder',
      id: `folder:${folder.uuid}`,
      folder,
    }));
    // Buscando: entradas, pastas, comandos. Vazio: comandos, pastas, entradas.
    return q
      ? [...entryItems, ...folderItems, ...filteredCommands]
      : [...filteredCommands, ...folderItems, ...entryItems];
  }, [filteredCommands, filteredEntries, filteredFolders, q]);

  // Mantém o item ativo visível ao navegar com as setas.
  useEffect(() => {
    listRef.current
      ?.querySelector<HTMLElement>(`[data-idx="${activeIndex}"]`)
      ?.scrollIntoView({ block: 'nearest' });
  }, [activeIndex, flatItems]);

  useEffect(() => {
    setActiveIndex(0);
  }, [filter]);

  async function copyEntryFromPalette(
    entry: EntrySummary,
    field: 'password' | 'username' | 'totp' | 'url',
  ) {
    if (field === 'url') {
      if (!entry.url) return;
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(entry.url);
      }
      pushToast({
        kind: 'clipboard',
        title: `${entry.title} · ${t.copiedUrlToast}`,
        clearAfterSeconds: clipboardClearSeconds,
      });
      return;
    }
    await api.copySecret(entry.uuid, field);
    pushToast({
      kind: 'clipboard',
      title: `${entry.title} · ${
        field === 'password'
          ? t.copiedPasswordToast
          : field === 'username'
            ? t.copiedUsernameToast
            : t.copiedTotpToast
      }`,
      clearAfterSeconds: clipboardClearSeconds,
    });
  }

  function openFolder(folder: FlatGroup) {
    for (const uuid of folder.ancestors) setGroupExpanded(uuid, true);
    setGroupExpanded(folder.uuid, true);
    setSelectedEntryId(null);
    setGroupFilter({ groupPath: folder.path });
    setCommandPaletteOpen(false);
  }

  // Seleciona a entrada e navega até a pasta dela se o filtro atual não a mostraria.
  function revealEntry(entry: EntrySummary) {
    const inTrash = entry.groupPath.startsWith('Recycle Bin');
    const visibleNow =
      groupFilter === 'all'
        ? !inTrash
        : groupFilter === 'trash'
          ? inTrash
          : groupFilter === 'passkeys'
            ? entry.tags.includes('Passkey')
            : entry.groupPath === groupFilter.groupPath ||
              entry.groupPath.startsWith(`${groupFilter.groupPath}/`);
    if (inTrash) {
      if (groupFilter !== 'trash') setGroupFilter('trash');
    } else if (!visibleNow) {
      for (const uuid of ancestorUuidsForPath(tree, entry.groupPath)) setGroupExpanded(uuid, true);
      setGroupFilter(entry.groupPath ? { groupPath: entry.groupPath } : 'all');
    }
    setSelectedEntryId(entry.uuid);
    setActiveView('vault');
  }

  async function executeItem(item: PaletteItem, openOnly: boolean) {
    if (item.kind === 'folder') {
      openFolder(item.folder);
      return;
    }
    if (item.kind === 'command') {
      item.run();
      return;
    }
    if (openOnly) {
      revealEntry(item.entry);
      setCommandPaletteOpen(false);
      return;
    }
    await api.copySecret(item.entry.uuid, 'password');
    revealEntry(item.entry);
    setCommandPaletteOpen(false);
    pushToast({
      kind: 'clipboard',
      title: `${item.entry.title} · ${t.copiedPasswordToast}`,
      clearAfterSeconds: clipboardClearSeconds,
    });
  }

  const commandSlice = flatItems.filter((i) => i.kind === 'command');
  const entrySlice = flatItems.filter((i) => i.kind === 'entry');
  const folderSlice = flatItems.filter((i) => i.kind === 'folder');

  function renderItem(item: PaletteItem) {
    const idx = flatItems.indexOf(item);
    const active = idx === activeIndex;

    if (item.kind === 'folder') {
      const { folder } = item;
      return (
        <li key={item.id} data-idx={idx}>
          <button
            type="button"
            onMouseEnter={() => setActiveIndex(idx)}
            onClick={() => void executeItem(item, false)}
            className={cn(
              'w-full flex items-center justify-between gap-3 px-3 py-2 text-[13px] rounded-lg transition-colors cursor-pointer text-left',
              active ? 'bg-surface-hover text-fg' : 'text-fg-muted hover:text-fg',
            )}
          >
            <span className="flex items-center gap-2.5 min-w-0">
              <Folder className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />
              <span className="font-medium text-fg truncate">{folder.name}</span>
              {folder.ancestors.length > 0 && (
                <span className="text-[11px] text-fg-subtle truncate">{folder.path}</span>
              )}
            </span>
            <span className="text-[11px] text-fg-subtle shrink-0">
              {t.folderEntriesCount.replace('{n}', String(folder.entryCount))}
            </span>
          </button>
        </li>
      );
    }

    if (item.kind === 'command') {
      return (
        <li key={item.id} data-idx={idx}>
          <button
            type="button"
            onMouseEnter={() => setActiveIndex(idx)}
            onClick={() => void executeItem(item, false)}
            className={cn(
              'w-full flex items-center justify-between gap-2 px-3 py-2 text-[13px] rounded-lg transition-colors cursor-pointer text-left',
              active ? 'bg-surface-hover text-fg' : 'text-fg-muted hover:text-fg',
            )}
          >
            <span className="flex items-center gap-2.5 truncate">
              {item.icon}
              <span className="truncate">{item.label}</span>
            </span>
            {item.shortcut && <Kbd>{item.shortcut}</Kbd>}
          </button>
        </li>
      );
    }

    const { entry } = item;
    return (
      <li key={item.id} data-idx={idx}>
        <button
          type="button"
          onMouseEnter={() => setActiveIndex(idx)}
          onClick={() => void executeItem(item, false)}
          className={cn(
            'w-full flex items-center justify-between gap-3 px-3 py-2 text-[13px] rounded-lg transition-colors cursor-pointer text-left',
            active ? 'bg-surface-hover text-fg' : 'text-fg-muted hover:text-fg',
          )}
        >
          <span className="flex items-center gap-2.5 min-w-0">
            <Avatar
              title={entry.title}
              url={entry.url}
              iconId={entry.iconId}
              customIconUuid={entry.customIconUuid}
              size="sm"
            />
            <span className="min-w-0">
              <span className="flex items-center gap-1.5">
                <span className="font-medium text-fg truncate">{entry.title}</span>
                {entry.tags.includes('Passkey') && (
                  <Badge variant="accent">
                    <KeyRound className="h-2.5 w-2.5" aria-hidden="true" />
                    Passkey
                  </Badge>
                )}
              </span>
              <span className="text-[11px] text-fg-subtle truncate block">
                {presentationMode ? '••••••' : entry.username || entry.url || entry.groupPath}
              </span>
            </span>
          </span>
          <span className="text-[11px] text-fg-subtle shrink-0">
            {entry.groupPath || 'Root'}
          </span>
        </button>
      </li>
    );
  }

  return (
    <Dialog
      isOpen={commandPaletteOpen}
      onOpenChange={setCommandPaletteOpen}
      ariaLabel={t.commandPalette}
      placement="top"
      size="md"
      showCloseButton={false}
    >
      <div
        className="flex flex-col overflow-hidden"
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') {
            e.preventDefault();
            setActiveIndex((i) => (flatItems.length ? (i + 1) % flatItems.length : 0));
          } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            setActiveIndex((i) =>
              flatItems.length ? (i - 1 + flatItems.length) % flatItems.length : 0,
            );
          } else if (e.key === 'Home' && e.ctrlKey) {
            e.preventDefault();
            setActiveIndex(0);
          } else if (e.key === 'End' && e.ctrlKey) {
            e.preventDefault();
            setActiveIndex(Math.max(0, flatItems.length - 1));
          } else if (e.key === 'PageDown') {
            e.preventDefault();
            setActiveIndex((i) => Math.min(flatItems.length - 1, i + 6));
          } else if (e.key === 'PageUp') {
            e.preventDefault();
            setActiveIndex((i) => Math.max(0, i - 6));
          } else if (e.key === 'Tab') {
            e.preventDefault();
            setActiveIndex((i) =>
              flatItems.length ? (i + (e.shiftKey ? -1 : 1) + flatItems.length) % flatItems.length : 0,
            );
          } else if (e.key === 'Enter' && flatItems[activeIndex]) {
            e.preventDefault();
            void executeItem(flatItems[activeIndex], e.ctrlKey || e.metaKey);
          } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey) {
            const activeItem = flatItems[activeIndex];
            if (activeItem?.kind === 'entry') {
              const key = e.key.toLowerCase();
              const inputEl = e.target as HTMLInputElement | null;
              const hasSelection =
                inputEl &&
                typeof inputEl.selectionStart === 'number' &&
                typeof inputEl.selectionEnd === 'number' &&
                inputEl.selectionStart !== inputEl.selectionEnd;
              if (key === 'c' && !hasSelection) {
                e.preventDefault();
                void copyEntryFromPalette(activeItem.entry, 'password');
              } else if (key === 'b') {
                e.preventDefault();
                void copyEntryFromPalette(activeItem.entry, 'username');
              } else if (key === 't') {
                e.preventDefault();
                void copyEntryFromPalette(activeItem.entry, 'totp');
              } else if (key === 'u') {
                e.preventDefault();
                void copyEntryFromPalette(activeItem.entry, 'url');
              } else if (key === 'o' && activeItem.entry.url) {
                e.preventDefault();
                window.open(activeItem.entry.url, '_blank', 'noopener,noreferrer');
              }
            }
          }
        }}
      >
        <div className="flex items-center gap-2.5 border-b border-border px-3.5 py-2.5">
          <Search className="h-4 w-4 text-fg-subtle shrink-0" aria-hidden="true" />
          <input
            autoFocus
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t.commandPalettePlaceholder}
            aria-label={t.commandPalette}
            className="w-full bg-transparent text-[13px] text-fg placeholder:text-fg-subtle outline-none"
          />
          <Kbd>Esc</Kbd>
        </div>

        <div ref={listRef} className="max-h-80 overflow-y-auto p-2 flex flex-col gap-3">
          {flatItems.length === 0 ? (
            <p className="py-8 text-center text-xs text-fg-muted">{t.noCommandResults}</p>
          ) : (
            (q
              ? [
                  [t.entriesSection, entrySlice],
                  [t.foldersSection, folderSlice],
                  [t.commandsSection, commandSlice],
                ]
              : [
                  [t.commandsSection, commandSlice],
                  [t.foldersSection, folderSlice],
                  [t.entriesSection, entrySlice],
                ]
            ).map(([title, items]) =>
              (items as PaletteItem[]).length > 0 ? (
                <div key={title as string}>
                  <p className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-fg-subtle">
                    {title as string}
                  </p>
                  <ul className="flex flex-col gap-0.5">{(items as PaletteItem[]).map(renderItem)}</ul>
                </div>
              ) : null,
            )
          )}
        </div>

        <div className="flex items-center justify-between border-t border-border bg-bg-subtle px-3.5 py-2 text-[11px] text-fg-subtle">
          <div className="flex items-center gap-3">
            <span className="flex items-center gap-1">
              <Kbd>Enter</Kbd>
              <span>{t.copyPasswordHint}</span>
            </span>
            <span className="flex items-center gap-1">
              <Kbd>Ctrl+Enter</Kbd>
              <span>{t.openEntryHint}</span>
            </span>
          </div>
          <span className="flex items-center gap-1">
            <Kbd>↑</Kbd>
            <Kbd>↓</Kbd>
          </span>
        </div>
      </div>
    </Dialog>
  );
}
