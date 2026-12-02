import type { GroupNode } from './tauri';

/** Pontua o quão bem `text` casa com `query` (0 = sem match). Maior = melhor. */
export function matchScore(text: string, query: string): number {
  if (!query) return 1;
  if (!text) return 0;
  const hay = text.toLowerCase();
  const needle = query.toLowerCase();
  const idx = hay.indexOf(needle);
  if (idx === 0) return 100 - Math.min(hay.length, 50) / 10;
  if (idx > 0) {
    const prev = hay[idx - 1];
    const wordStart = prev === ' ' || prev === '/' || prev === '.' || prev === '-' || prev === '_' || prev === '@';
    return (wordStart ? 80 : 60) - Math.min(idx, 30) / 10;
  }
  // Subsequência: letras na ordem, quanto mais coladas melhor.
  let qi = 0;
  let last = -1;
  let gaps = 0;
  for (let i = 0; i < hay.length && qi < needle.length; i += 1) {
    if (hay[i] === needle[qi]) {
      if (last >= 0) gaps += i - last - 1;
      last = i;
      qi += 1;
    }
  }
  if (qi < needle.length) return 0;
  return Math.max(1, 40 - gaps);
}

export interface FlatGroup {
  uuid: string;
  name: string;
  path: string;
  entryCount: number;
  ancestors: string[]; // uuids dos ancestrais (sem a raiz)
  iconId?: number | null;
  customIconUuid?: string | null;
}

/** Achata a árvore de grupos (ignora a raiz e a lixeira). */
export function flattenGroups(root: GroupNode | undefined): FlatGroup[] {
  const out: FlatGroup[] = [];
  const walk = (node: GroupNode, ancestors: string[]) => {
    for (const child of node.children) {
      if (child.isRecycleBin) continue;
      out.push({
        uuid: child.uuid,
        name: child.name,
        path: child.path,
        entryCount: child.entryCount,
        ancestors,
        iconId: child.iconId,
        customIconUuid: child.customIconUuid,
      });
      walk(child, [...ancestors, child.uuid]);
    }
  };
  if (root) walk(root, []);
  return out;
}

/** UUIDs dos grupos que precisam estar expandidos para mostrar `path` na sidebar. */
export function ancestorUuidsForPath(root: GroupNode | undefined, path: string): string[] {
  if (!root || !path) return [];
  const found = flattenGroups(root).find((g) => g.path === path);
  return found ? found.ancestors : [];
}
