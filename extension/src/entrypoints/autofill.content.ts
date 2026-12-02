import { defineContentScript } from 'wxt/utils/define-content-script';
import {
  sendBkpRequest,
  type ClientRequest,
  type HostResponse,
  type LoginCandidate,
} from '../lib/protocol';

const BRIDGE_CHANNEL = 'betterkeepass-webauthn-bridge';
const ICON_SIZE = 20;

const BRAND_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="18" height="18" aria-hidden="true">
  <path d="M32 10 49 17v13c0 11-6.8 19.2-17 24C21.8 49.2 15 41 15 30V17l17-7Z" fill="none" stroke="#059669" stroke-width="5" stroke-linejoin="round"/>
  <circle cx="32" cy="29" r="4.5" fill="#059669"/>
  <path d="M32 33v8" stroke="#059669" stroke-width="5" stroke-linecap="round"/>
</svg>`;

const STYLES = `
:host { all: initial; }
* { box-sizing: border-box; font-family: system-ui, -apple-system, 'Segoe UI', sans-serif; }
.layer { position: fixed; inset: 0; pointer-events: none; z-index: 2147483647; }
.icon {
  position: fixed; width: ${ICON_SIZE}px; height: ${ICON_SIZE}px; padding: 0; border: 0; border-radius: 6px;
  background: rgba(255,255,255,0.92); display: grid; place-items: center; cursor: pointer; pointer-events: auto;
  box-shadow: 0 0 0 1px rgba(5,150,105,0.35);
}
.icon:hover { background: #ecfdf5; box-shadow: 0 0 0 1px #059669; }
.menu {
  position: fixed; pointer-events: auto; min-width: 240px; max-width: 360px; padding: 4px; border-radius: 12px;
  background: #fafbf8; color: #252d2b; border: 1px solid #d2dad3; font-size: 13px;
  box-shadow: 0 10px 30px rgba(0,0,0,0.22);
}
.head { display: flex; align-items: center; gap: 6px; padding: 6px 8px 4px; font-size: 11px; color: #607069; }
.item {
  all: unset; box-sizing: border-box; width: 100%; display: flex; align-items: center; gap: 10px;
  padding: 7px 8px; border-radius: 8px; cursor: pointer;
}
.item:hover, .item:focus-visible { background: #e7ece7; }
.avatar {
  flex: none; width: 28px; height: 28px; border-radius: 8px; display: grid; place-items: center;
  background: rgba(40,109,85,0.12); color: #286d55; font-weight: 650;
}
.meta { min-width: 0; display: flex; flex-direction: column; }
.t { font-weight: 550; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.u { font-size: 12px; opacity: 0.75; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.msg { padding: 10px 10px 12px; line-height: 1.4; }
.msg strong { display: block; margin-bottom: 2px; }
.msg small { color: #607069; }
@media (prefers-color-scheme: dark) {
  .menu { background: #292e33; color: #e4e8e7; border-color: #3b4248; }
  .item:hover, .item:focus-visible { background: #343a40; }
  .icon { background: rgba(41,46,51,0.92); }
  .icon:hover { background: #1f3a30; }
  .head, .msg small { color: #9aa9a4; }
  .avatar { background: rgba(125,186,161,0.16); color: #7dbaa1; }
}
`;

interface Field {
  password: HTMLInputElement;
  username: HTMLInputElement | null;
}

const fields = new Map<HTMLInputElement, { field: Field; button: HTMLButtonElement }>();
let layer: HTMLDivElement | null = null;
let menu: { anchor: HTMLInputElement; node: HTMLDivElement } | null = null;
let rafPending = false;

function ensureLayer(): HTMLDivElement {
  if (layer) return layer;
  const host = document.createElement('div');
  host.id = 'betterkeepass-root';
  const shadow = host.attachShadow({ mode: 'closed' });
  const style = document.createElement('style');
  style.textContent = STYLES;
  layer = document.createElement('div');
  layer.className = 'layer';
  shadow.append(style, layer);
  document.documentElement.append(host);
  // Fecha o menu ao clicar fora (o shadow DOM é "closed": detectamos pelo alvo retargetado = host).
  document.addEventListener(
    'mousedown',
    (e) => {
      if (menu && e.target !== host && !fields.has(e.target as HTMLInputElement)) closeMenu();
    },
    true,
  );
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') closeMenu();
  });
  return layer;
}

function isVisible(input: HTMLInputElement): boolean {
  const r = input.getBoundingClientRect();
  if (r.width < 40 || r.height < 16) return false;
  const cs = getComputedStyle(input);
  return cs.visibility !== 'hidden' && cs.display !== 'none' && !input.disabled;
}

function reposition() {
  rafPending = false;
  for (const [input, { button }] of fields) {
    if (!input.isConnected) {
      button.remove();
      fields.delete(input);
      continue;
    }
    if (!isVisible(input)) {
      button.style.display = 'none';
      continue;
    }
    const r = input.getBoundingClientRect();
    button.style.display = 'grid';
    button.style.left = `${Math.round(r.right - ICON_SIZE - 6)}px`;
    button.style.top = `${Math.round(r.top + (r.height - ICON_SIZE) / 2)}px`;
  }
  if (menu) {
    const r = menu.anchor.getBoundingClientRect();
    menu.node.style.top = `${Math.round(r.bottom + 4)}px`;
    menu.node.style.left = `${Math.round(Math.max(4, r.left))}px`;
    menu.node.style.minWidth = `${Math.round(Math.max(240, r.width))}px`;
  }
}

function scheduleReposition() {
  if (rafPending) return;
  rafPending = true;
  requestAnimationFrame(reposition);
}

function closeMenu() {
  menu?.node.remove();
  menu = null;
}

function openMenu(anchor: HTMLInputElement, build: (node: HTMLDivElement) => void) {
  closeMenu();
  const node = document.createElement('div');
  node.className = 'menu';
  node.setAttribute('role', 'menu');
  build(node);
  ensureLayer().append(node);
  menu = { anchor, node };
  reposition();
}

function message(node: HTMLElement, title: string, detail = '') {
  const box = document.createElement('div');
  box.className = 'msg';
  const strong = document.createElement('strong');
  strong.textContent = title;
  box.append(strong);
  if (detail) {
    const small = document.createElement('small');
    small.textContent = detail;
    box.append(small);
  }
  node.append(box);
}

function setNativeValue(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
  if (setter) setter.call(input, value);
  else input.value = value;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.dispatchEvent(new Event('change', { bubbles: true }));
}

function fillField(field: Field, candidate: LoginCandidate) {
  if (field.username && candidate.username) setNativeValue(field.username, candidate.username);
  setNativeValue(field.password, candidate.password);
}

async function pickCredential(field: Field, entryUuid: string) {
  const r = await sendBkpRequest({
    type: 'GetCredential',
    entry_uuid: entryUuid,
    origin: window.location.origin,
  });
  if (r.type === 'Credential') {
    closeMenu();
    fillField(field, r.candidate);
    return;
  }
  openMenu(field.password, (n) =>
    message(n, 'Não foi possível preencher', r.type === 'Error' ? r.message : ''),
  );
}

function errorMessage(node: HTMLElement, resp: HostResponse) {
  if (resp.type !== 'Error') return message(node, 'Resposta inesperada');
  switch (resp.code) {
    case 'AppOffline':
      return message(node, 'App BetterKeePass fechado', 'Abra o aplicativo desktop.');
    case 'VaultLocked':
      return message(node, 'Cofre bloqueado', 'Desbloqueie o cofre no app desktop.');
    case 'PairingRequired':
      return message(node, 'Navegador não pareado', 'Clique no ícone da extensão na barra para parear.');
    default:
      return message(node, 'Erro', resp.message);
  }
}

async function onIconClick(anchor: HTMLInputElement, field: Field) {
  if (menu?.anchor === anchor) return closeMenu();
  openMenu(anchor, (n) => message(n, 'Buscando entradas…'));
  const resp = await sendBkpRequest({ type: 'GetLogins', origin: window.location.origin });
  if (resp.type !== 'Logins') {
    openMenu(anchor, (n) => errorMessage(n, resp));
    return;
  }
  const { candidates } = resp;
  if (candidates.length === 0) {
    openMenu(anchor, (n) => message(n, 'Nenhuma entrada', 'Nada salvo no cofre para este site.'));
  } else if (candidates.length === 1) {
    await pickCredential(field, candidates[0].entryUuid);
  } else {
    openMenu(anchor, (n) => {
      const head = document.createElement('div');
      head.className = 'head';
      head.textContent = 'Escolha uma conta';
      n.append(head);
      for (const c of candidates) {
        const row = document.createElement('button');
        row.className = 'item';
        row.type = 'button';
        row.setAttribute('role', 'menuitem');
        const avatar = document.createElement('span');
        avatar.className = 'avatar';
        avatar.textContent = (c.title || c.username || '?').charAt(0).toUpperCase();
        const meta = document.createElement('span');
        meta.className = 'meta';
        const t = document.createElement('span');
        t.className = 't';
        t.textContent = c.title || '(sem título)';
        const u = document.createElement('span');
        u.className = 'u';
        u.textContent = c.username;
        meta.append(t, u);
        row.append(avatar, meta);
        // A senha só é buscada agora, após o clique do usuário.
        row.addEventListener('click', () => void pickCredential(field, c.entryUuid));
        n.append(row);
      }
    });
  }
}

function addIcon(input: HTMLInputElement, field: Field) {
  if (fields.has(input)) return;
  const button = document.createElement('button');
  button.className = 'icon';
  button.type = 'button';
  button.title = 'Preencher com BetterKeePass';
  button.setAttribute('aria-label', 'Preencher com BetterKeePass');
  button.innerHTML = BRAND_SVG; // constante estática
  button.addEventListener('mousedown', (e) => e.preventDefault());
  button.addEventListener('click', () => void onIconClick(input, field));
  ensureLayer().append(button);
  fields.set(input, { field, button });
}

function findUsernameInput(password: HTMLInputElement): HTMLInputElement | null {
  const scope: ParentNode = password.form ?? document;
  const candidates = [
    ...scope.querySelectorAll<HTMLInputElement>(
      'input[type="text"], input[type="email"], input[type="tel"], input:not([type])',
    ),
  ].filter(
    (i) =>
      isVisible(i) &&
      i !== password &&
      !(i.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_PRECEDING),
  );
  return candidates.at(-1) ?? null;
}

function scan() {
  for (const pw of document.querySelectorAll<HTMLInputElement>('input[type="password"]')) {
    if (fields.has(pw) || !isVisible(pw)) continue;
    const field: Field = { password: pw, username: findUsernameInput(pw) };
    addIcon(pw, field);
    if (field.username) addIcon(field.username, field);
  }
  scheduleReposition();
}

export default defineContentScript({
  matches: ['https://*/*', 'http://localhost/*'],
  runAt: 'document_idle',
  main() {
    window.addEventListener('message', async (event) => {
      if (event.source !== window) return;
      const data = event.data as { channel?: string; requestId?: string; bkpRequest?: ClientRequest };
      if (data?.channel !== `${BRIDGE_CHANNEL}:request` || !data.requestId || !data.bkpRequest) {
        return;
      }
      const response = await sendBkpRequest(data.bkpRequest);
      window.postMessage(
        { channel: `${BRIDGE_CHANNEL}:response`, requestId: data.requestId, response },
        '*',
      );
    });

    // Preenchimento disparado pelo popup (após o usuário escolher a entrada lá).
    chrome.runtime.onMessage.addListener((msg: { bkpFill?: LoginCandidate }) => {
      if (!msg?.bkpFill) return;
      const active = document.activeElement as HTMLInputElement | null;
      const entry =
        (active && fields.get(active)) ??
        [...fields.values()].find((f) => isVisible(f.field.password));
      if (entry) fillField(entry.field, msg.bkpFill);
    });

    scan();
    new MutationObserver(() => scan()).observe(document.documentElement, {
      childList: true,
      subtree: true,
    });
    window.addEventListener('scroll', scheduleReposition, true);
    window.addEventListener('resize', scheduleReposition);
    new ResizeObserver(scheduleReposition).observe(document.documentElement);
  },
});
