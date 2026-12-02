import { sendBkpRequest, type HostResponse, type LoginCandidate } from '../../lib/protocol';

const statusBadge = document.getElementById('status-badge') as HTMLElement;
const originLabel = document.getElementById('origin-label') as HTMLElement;
const view = document.getElementById('view') as HTMLElement;
const refreshBtn = document.getElementById('refresh-btn') as HTMLButtonElement;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { class?: string } = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  const { class: cls, ...rest } = props;
  if (cls) node.className = cls;
  Object.assign(node, rest);
  node.append(...children);
  return node;
}

function setBadge(text: string, state: 'idle' | 'ok' | 'warn' | 'err', title = '') {
  statusBadge.textContent = text;
  statusBadge.dataset.state = state;
  statusBadge.title = title;
}

function empty(title: string, text: string, ...extra: Node[]) {
  view.replaceChildren(el('div', { class: 'empty' }, el('strong', {}, title), text, ...extra));
}

function browserName(): string {
  const ua = navigator.userAgent;
  if (ua.includes('Firefox/')) return 'Firefox';
  if (ua.includes('Edg/')) return 'Edge';
  if (ua.includes('Brave')) return 'Brave';
  if (ua.includes('Chrome/')) return 'Chrome / Chromium';
  return 'Navegador';
}

function activeTab(): Promise<{ id?: number; url: string }> {
  return new Promise((resolve) => {
    chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
      resolve({ id: tabs?.[0]?.id, url: tabs?.[0]?.url ?? '' });
    });
  });
}

function originOf(url: string): string {
  try {
    const o = new URL(url);
    return o.protocol === 'https:' || o.hostname === 'localhost' ? o.origin : '';
  } catch {
    return '';
  }
}

const PAIR_KEY = 'bkpPendingPairing';
// Mesmo TTL do app desktop (PAIRING_TTL em ipc.rs).
const PAIR_TTL_MS = 5 * 60 * 1000;

interface StoredPairing {
  browserId: string;
  createdAt: number;
  draft: string;
}

async function loadPairing(): Promise<StoredPairing | null> {
  const got = await chrome.storage.local.get(PAIR_KEY);
  const p = got[PAIR_KEY] as StoredPairing | undefined;
  if (!p || Date.now() - p.createdAt > PAIR_TTL_MS) {
    if (p) await chrome.storage.local.remove(PAIR_KEY);
    return null;
  }
  return p;
}

async function savePairing(p: StoredPairing) {
  await chrome.storage.local.set({ [PAIR_KEY]: p });
}

async function clearPairing() {
  await chrome.storage.local.remove(PAIR_KEY);
}

async function showPairing() {
  setBadge('Não pareado', 'warn');
  // O popup fecha ao trocar de janela: retoma o pedido em andamento em vez de gerar outro código.
  const pending = await loadPairing();
  if (pending) {
    showCodeEntry(pending);
    return;
  }
  const btn = el('button', { class: 'btn', type: 'button' }, 'Parear com o BetterKeePass');
  btn.addEventListener('click', () => void startPairing(btn));
  empty(
    'Pareie este navegador',
    'Um código de 6 dígitos aparecerá no app desktop. Digite-o aqui para autorizar.',
    btn,
  );
}

async function startPairing(btn: HTMLButtonElement) {
  btn.disabled = true;
  const resp = await sendBkpRequest({
    type: 'PairInit',
    browser_name: browserName(),
    client_public_key_b64: '', // o app usa a chave autenticada pelo handshake Noise
  });
  if (resp.type !== 'PairChallenge') {
    btn.disabled = false;
    view.append(el('p', { class: 'error' }, resp.type === 'Error' ? resp.message : 'Falha ao iniciar'));
    return;
  }
  const pending: StoredPairing = { browserId: resp.challenge.browserId, createdAt: Date.now(), draft: '' };
  await savePairing(pending);
  showCodeEntry(pending);
}

function showCodeEntry(pending: StoredPairing) {
  const input = el('input', {
    class: 'code-input',
    type: 'text',
    inputMode: 'numeric',
    maxLength: 6,
    placeholder: '••••••',
    autocomplete: 'off',
    value: pending.draft,
  });
  const confirm = el('button', { class: 'btn', type: 'button' }, 'Confirmar');
  const renew = el('button', { class: 'btn btn-ghost', type: 'button' }, 'Gerar novo código');
  const error = el('p', { class: 'error' });
  input.addEventListener('input', () => {
    input.value = input.value.replace(/\D/g, '');
    pending.draft = input.value;
    void savePairing(pending);
  });
  const submit = async () => {
    if (input.value.trim().length !== 6) return;
    confirm.disabled = true;
    const r = await sendBkpRequest({
      type: 'PairConfirm',
      browser_id: pending.browserId,
      confirmation_code: input.value.trim(),
    });
    if (r.type === 'Paired') {
      await clearPairing();
      await refresh();
    } else {
      confirm.disabled = false;
      error.textContent = r.type === 'Error' ? r.message : 'Falha ao confirmar';
      input.select();
    }
  };
  confirm.addEventListener('click', () => void submit());
  renew.addEventListener('click', async () => {
    await clearPairing();
    await showPairing();
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') void submit();
  });
  view.replaceChildren(
    el(
      'div',
      { class: 'pair' },
      el('strong', {}, 'Digite o código mostrado no app desktop'),
      input,
      error,
      confirm,
      renew,
    ),
  );
  input.focus();
}

async function fill(tabId: number | undefined, candidate: LoginCandidate) {
  if (tabId === undefined) return;
  chrome.tabs.sendMessage(tabId, { bkpFill: candidate }, () => {
    void chrome.runtime.lastError; // sem content script na aba: ignora
    window.close();
  });
}

function renderCandidates(
  origin: string,
  tabId: number | undefined,
  candidates: LoginCandidate[],
) {
  if (candidates.length === 0) {
    empty('Nenhuma entrada', 'Não há entradas no cofre para este site.');
    return;
  }
  const list = el('ul', { class: 'list' });
  for (const c of candidates) {
    const row = el(
      'button',
      { class: 'item', type: 'button' },
      el('span', { class: 'avatar' }, (c.title || c.username || '?').charAt(0).toUpperCase()),
      el(
        'span',
        { class: 'meta' },
        el('span', { class: 't' }, c.title || '(sem título)'),
        el('span', { class: 'u' }, c.username),
      ),
    );
    row.addEventListener('click', async () => {
      // A senha só trafega agora, após o clique do usuário.
      const r = await sendBkpRequest({ type: 'GetCredential', entry_uuid: c.entryUuid, origin });
      if (r.type === 'Credential') await fill(tabId, r.candidate);
      else empty('Não foi possível obter a entrada', r.type === 'Error' ? r.message : '');
    });
    list.append(el('li', {}, row));
  }
  view.replaceChildren(list);
}

async function refresh() {
  setBadge('Verificando…', 'idle');
  view.replaceChildren();
  const tab = await activeTab();
  const origin = originOf(tab.url);
  originLabel.textContent = origin ? new URL(origin).host : 'Sem página compatível';

  const ping: HostResponse = await sendBkpRequest({ type: 'Ping' });
  if (ping.type !== 'Pong') {
    setBadge('Offline', 'err', ping.type === 'Error' ? ping.message : '');
    empty(
      'App desktop indisponível',
      'Abra o BetterKeePass para usar a extensão.',
      ...(ping.type === 'Error' ? [el('small', {}, ping.message)] : []),
    );
    return;
  }
  if (!ping.paired) return showPairing();
  await clearPairing();
  if (!ping.vault_unlocked) {
    setBadge('Bloqueado', 'warn');
    empty('Cofre bloqueado', 'Desbloqueie o cofre no app desktop e clique em Atualizar.');
    return;
  }
  setBadge('Desbloqueado', 'ok');
  if (!origin) {
    empty('Página não compatível', 'Abra um site https para ver as entradas.');
    return;
  }
  const logins = await sendBkpRequest({ type: 'GetLogins', origin });
  if (logins.type === 'Logins') renderCandidates(origin, tab.id, logins.candidates);
  else empty('Erro ao buscar entradas', logins.type === 'Error' ? logins.message : '');
}

refreshBtn.addEventListener('click', () => void refresh().catch(console.error));
void refresh().catch((e: unknown) => {
  setBadge('Erro', 'err', String(e));
  console.error(e);
});
