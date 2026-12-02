import type { ClientRequest, HostResponse } from '../../lib/protocol';

const statusBadge = document.getElementById('status-badge');
const originLabel = document.getElementById('origin-label');
const candidatesList = document.getElementById('candidates');
const refreshBtn = document.getElementById('refresh-btn');

// No Firefox, `chrome.*` usa callbacks (não retorna Promise); por isso o wrapper explícito.
function requestBg(bkpRequest: ClientRequest): Promise<HostResponse> {
  const offline = (message: string): HostResponse => ({
    type: 'Error',
    code: 'AppOffline',
    message,
  });
  return new Promise((resolve) => {
    try {
      chrome.runtime.sendMessage({ bkpRequest }, (response?: HostResponse) => {
        const err = chrome.runtime.lastError;
        if (err) resolve(offline(err.message ?? 'Falha ao contatar a extensão'));
        else resolve(response ?? offline('Sem resposta'));
      });
    } catch (e) {
      resolve(offline(e instanceof Error ? e.message : 'Erro desconhecido'));
    }
  });
}

function activeTabUrl(): Promise<string> {
  return new Promise((resolve) => {
    chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
      resolve(tabs?.[0]?.url ?? '');
    });
  });
}

async function refresh() {
  if (!statusBadge || !originLabel || !candidatesList) return;
  const ping = await requestBg({ type: 'Ping' });
  if (ping.type === 'Pong') {
    statusBadge.textContent = ping.vault_unlocked ? 'Desbloqueado' : 'Bloqueado';
    statusBadge.dataset.state = ping.vault_unlocked ? 'ok' : 'warn';
  } else {
    statusBadge.textContent = 'Offline';
    statusBadge.title = ping.type === 'Error' ? ping.message : '';
    statusBadge.dataset.state = 'err';
  }

  const tabUrl = await activeTabUrl();
  let origin = '';
  try {
    origin = tabUrl ? new URL(tabUrl).origin : '';
  } catch {
    origin = '';
  }
  if (origin === 'null') origin = '';
  originLabel.textContent = origin || 'Sem página ativa';
  candidatesList.replaceChildren();

  if (!origin) return;
  const logins = await requestBg({ type: 'GetLogins', origin });
  if (logins.type === 'Logins') {
    for (const item of logins.candidates) {
      const li = document.createElement('li');
      li.textContent = `${item.title} — ${item.username}`;
      candidatesList.appendChild(li);
    }
  }
}

refreshBtn?.addEventListener('click', () => {
  void refresh().catch(console.error);
});

void refresh().catch((e: unknown) => {
  if (statusBadge) statusBadge.textContent = 'Erro';
  console.error(e);
});
