import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { check } from '@tauri-apps/plugin-updater';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import './style.css';

const get = (id) => document.getElementById(id);
const form = get('connection-form');
const dialog = get('connection-dialog');
const fields = form.elements;
const sessions = new Map();
const native = isTauri();
let profiles = [];
let editing = null;
let mode = 'connect';
let fingerprint = null;
let activeSession = null;
let connecting = false;
let installingUpdate = false;
let ctrlPressed = false;

function setStatus(message) {
  get('status').textContent = message;
}
function failure(error) {
  return typeof error === 'string' ? error : error?.message ?? 'Une erreur est survenue.';
}
function setDialogError(message = '') {
  get('dialog-error').textContent = message;
  get('dialog-error').hidden = !message;
}
function clearTrust() {
  fingerprint = null;
  fields.trust.checked = false;
  get('host-warning').hidden = true;
  get('submit-connection').disabled = connecting;
}
function selectedProfile() {
  return {
    label: fields.label.value.trim() || fields.host.value.trim(),
    host: fields.host.value.trim(),
    port: Number(fields.port.value),
    username: fields.username.value.trim(),
  };
}

function showDialog(action, index = null) {
  if (connecting || installingUpdate) return;
  mode = action;
  editing = index;
  form.reset();
  const profile = profiles[index];
  if (profile) {
    for (const [key, value] of Object.entries(profile)) {
      fields.namedItem(key).value = value;
    }
  }
  const saving = action === 'save';
  get('dialog-title').textContent = saving
    ? (profile ? 'Modifier le profil' : 'Nouveau profil SSH')
    : 'Connexion SSH';
  get('credentials').hidden = saving;
  get('label-field').hidden = !saving;
  fields.label.required = saving;
  get('delete-profile').hidden = !saving || index === null;
  get('submit-connection').textContent = saving ? 'Enregistrer' : 'Se connecter';
  setAuthentication();
  setDialogError();
  clearTrust();
  dialog.showModal();
  (saving ? fields.label : profile ? fields.password : fields.host).focus();
}
function setAuthentication() {
  const withKey = fields.method.value === 'key';
  get('password-field').hidden = withKey;
  get('key-fields').hidden = !withKey;
  fields.keyFile.required = mode === 'connect' && withKey;
  fields.password.required = mode === 'connect' && !withKey;
}
async function credentials() {
  if (fields.method.value === 'password') {
    return { method: 'password', password: fields.password.value };
  }
  const file = fields.keyFile.files[0];
  if (!file || file.size > 65536) throw new Error('Choisissez un fichier de clé privée de 64 Ko maximum.');
  return { method: 'key', privateKey: await file.text(), passphrase: fields.passphrase.value || null };
}

function renderProfiles() {
  const container = get('profiles');
  container.replaceChildren();
  get('profile-count').textContent = String(profiles.length);
  if (!profiles.length) {
    const empty = document.createElement('p');
    empty.className = 'quiet profile-empty';
    empty.textContent = 'Les hôtes enregistrés apparaîtront ici.';
    container.append(empty);
  }
  profiles.forEach((profile, index) => {
    const row = document.createElement('div');
    row.className = 'profile';
    const connect = document.createElement('button');
    connect.type = 'button';
    connect.className = 'profile-connect';
    connect.addEventListener('click', () => showDialog('connect', index));
    const glyph = document.createElement('span');
    glyph.className = 'profile-glyph';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.textContent = '›_';
    const info = document.createElement('span');
    info.className = 'profile-info';
    const name = document.createElement('strong');
    name.textContent = profile.label;
    const target = document.createElement('small');
    target.textContent = `${profile.username}@${profile.host}:${profile.port}`;
    info.append(name, target);
    connect.append(glyph, info);
    const edit = document.createElement('button');
    edit.type = 'button';
    edit.className = 'icon-button';
    edit.textContent = '⋯';
    edit.setAttribute('aria-label', `Modifier ${profile.label}`);
    edit.addEventListener('click', () => showDialog('save', index));
    row.append(connect, edit);
    container.append(row);
  });
}

async function persistProfiles(next) {
  if (!native) throw new Error('L’enregistrement des profils est disponible dans l’application.');
  await invoke('save_profiles', { profiles: next });
  profiles = next;
  renderProfiles();
}

function updateTabVisibility() {
  get('welcome').hidden = Boolean(activeSession);
  get('tabs').hidden = sessions.size === 0;
  get('mobile-keys').hidden = !activeSession?.connected;
  const count = sessions.size;
  get('session-count').textContent = `${count} session${count > 1 ? 's' : ''}`;
}

function activate(session) {
  activeSession = session;
  resetCtrl();
  for (const candidate of sessions.values()) {
    candidate.pane.hidden = candidate !== session;
    candidate.tab.classList.toggle('active', candidate === session);
    candidate.label.setAttribute('aria-pressed', String(candidate === session));
  }
  updateTabVisibility();
  if (session) {
    session.fit.fit();
    session.terminal.focus();
    setStatus(session.connected ? session.target : 'Session terminée.');
  }
}

function terminalInput(session, text) {
  if (!session.connected) return;
  if (ctrlPressed && text.length === 1) {
    const code = text.toUpperCase().charCodeAt(0);
    if (code >= 64 && code <= 95) text = String.fromCharCode(code - 64);
    resetCtrl();
  }
  session.inputQueue = session.inputQueue
    .then(async () => {
      for (let start = 0; start < text.length && session.connected;) {
        let end = Math.min(start + 8192, text.length);
        const last = text.charCodeAt(end - 1);
        if (end < text.length && last >= 0xD800 && last <= 0xDBFF) end -= 1;
        await invoke('terminal_input', { id: session.id, data: text.slice(start, end) });
        start = end;
      }
    })
    .catch((error) => { if (session.connected) setStatus(failure(error)); });
}

function createTerminal(profile) {
  const pane = document.createElement('div');
  pane.className = 'terminal-pane';
  pane.hidden = true;
  get('panes').append(pane);
  const terminal = new Terminal({
    allowProposedApi: false,
    cursorBlink: true,
    convertEol: false,
    fontFamily: '"Cascadia Mono", "SFMono-Regular", Consolas, monospace',
    fontSize: 14,
    scrollback: 10000,
    theme: {
      background: '#101018', foreground: '#eeeaf9', cursor: '#b7aaff',
      selectionBackground: '#423368', blue: '#8faeff', brightBlue: '#b2c5ff',
      black: '#1e1e2a', white: '#e5e2ef', green: '#8ce3af', red: '#ff8b9b',
    },
  });
  const fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(pane);

  const tab = document.createElement('div');
  tab.className = 'tab';
  const label = document.createElement('button');
  label.className = 'tab-label';
  label.textContent = profile.label;
  const close = document.createElement('button');
  close.className = 'icon-button';
  close.textContent = '×';
  close.setAttribute('aria-label', `Fermer ${profile.label}`);
  tab.append(label, close);

  const session = {
    id: crypto.randomUUID(), pane, terminal, fit, tab, label,
    target: `${profile.username}@${profile.host}:${profile.port}`,
    connected: false, ended: false, inputQueue: Promise.resolve(),
    events: new Channel(),
  };
  terminal.onData((data) => terminalInput(session, data));
  terminal.onResize(({ cols, rows }) => {
    if (session.connected) {
      invoke('terminal_resize', { id: session.id, columns: cols, rows }).catch((error) => {
        if (session.connected) setStatus(failure(error));
      });
    }
  });
  label.addEventListener('click', () => activate(session));
  close.addEventListener('click', () => {
    session.connected = false;
    invoke('close_session', { id: session.id }).catch((error) => setStatus(failure(error)));
    sessions.delete(session.id);
    pane.remove();
    tab.remove();
    terminal.dispose();
    if (activeSession === session) activate(Array.from(sessions.values()).at(-1) ?? null);
    updateTabVisibility();
  });

  session.events.onmessage = (event) => {
    if (event.type === 'output') {
      terminal.write(Uint8Array.from(atob(event.data), (character) => character.charCodeAt(0)));
    } else if (event.type === 'closed') {
      session.ended = true;
      session.connected = false;
      label.title = event.message;
      if (activeSession === session) setStatus(event.message);
      updateTabVisibility();
    }
  };
  return session;
}

async function connect() {
  if (!native) throw new Error('Les connexions SSH sont disponibles dans l’application.');
  const profile = selectedProfile();
  const auth = await credentials();
  const session = createTerminal(profile);
  try {
    await invoke('open_session', {
      id: session.id, profile, credentials: auth, fingerprint,
      columns: session.terminal.cols, rows: session.terminal.rows,
      events: session.events,
    });
  } catch (error) {
    session.pane.remove();
    session.terminal.dispose();
    throw error;
  }
  session.connected = !session.ended;
  sessions.set(session.id, session);
  get('tabs').append(session.tab);
  dialog.close();
  activate(session);
}

function showHostError(error) {
  get('host-warning').hidden = false;
  get('fingerprint').textContent = error.fingerprint;
  const changed = error.kind === 'changedHost';
  get('host-warning-title').textContent = changed ? 'La clé de cet hôte a changé' : 'Vérifiez la clé d’hôte';
  get('host-warning-detail').textContent = changed
    ? `Empreinte enregistrée : ${error.expected}. La connexion a été bloquée.`
    : 'Comparez cette empreinte avec celle de votre serveur avant de continuer.';
  get('trust-label').hidden = changed;
  fingerprint = changed ? null : error.fingerprint;
  fields.trust.checked = false;
  get('submit-connection').disabled = true;
}

form.addEventListener('submit', async (event) => {
  event.preventDefault();
  if (connecting || installingUpdate) return;
  connecting = true;
  get('submit-connection').disabled = true;
  get('cancel-dialog').disabled = true;
  get('delete-profile').disabled = true;
  setDialogError();
  const hostWarning = get('host-warning');
  try {
    if (mode === 'save') {
      const next = [...profiles];
      if (editing === null) next.push(selectedProfile());
      else next[editing] = selectedProfile();
      await persistProfiles(next);
      dialog.close();
      setStatus('Profil enregistré.');
    } else {
      await connect();
    }
  } catch (error) {
    if (['unknownHost', 'changedHost'].includes(error?.kind)) showHostError(error);
    else setDialogError(failure(error));
  } finally {
    connecting = false;
    get('cancel-dialog').disabled = false;
    get('delete-profile').disabled = false;
    get('submit-connection').disabled = !hostWarning.hidden && (!fingerprint || !fields.trust.checked);
  }
});
get('delete-profile').addEventListener('click', async () => {
  if (editing === null || connecting) return;
  connecting = true;
  get('delete-profile').disabled = true;
  get('submit-connection').disabled = true;
  get('cancel-dialog').disabled = true;
  try {
    await persistProfiles(profiles.filter((_, index) => index !== editing));
    dialog.close();
    setStatus('Profil supprimé.');
  } catch (error) {
    setDialogError(failure(error));
  } finally {
    connecting = false;
    get('delete-profile').disabled = false;
    get('submit-connection').disabled = false;
    get('cancel-dialog').disabled = false;
  }
});
dialog.addEventListener('cancel', (event) => { if (connecting) event.preventDefault(); });
dialog.addEventListener('close', () => form.reset());
get('cancel-dialog').addEventListener('click', () => dialog.close());
for (const name of ['host', 'port']) fields.namedItem(name).addEventListener('input', clearTrust);
fields.trust.addEventListener('change', () => {
  get('submit-connection').disabled = !fingerprint || !fields.trust.checked;
});
fields.method.addEventListener('change', setAuthentication);
get('new-profile').addEventListener('click', () => showDialog('save'));
for (const id of ['quick-connect', 'welcome-connect']) {
  get(id).addEventListener('click', () => showDialog('connect'));
}
get('toggle-sidebar').addEventListener('click', () => {
  const visible = get('sidebar').classList.toggle('open');
  get('toggle-sidebar').setAttribute('aria-expanded', String(visible));
});
document.addEventListener('keydown', (event) => {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k' && !dialog.open) {
    event.preventDefault();
    showDialog('connect');
  }
});
new ResizeObserver(() => activeSession?.fit.fit()).observe(get('panes'));

function resetCtrl() {
  ctrlPressed = false;
  get('mobile-keys').querySelector('[data-key="ctrl"]').setAttribute('aria-pressed', 'false');
}
const terminalKeys = { esc: '\x1b', tab: '\t', up: '\x1b[A', down: '\x1b[B', left: '\x1b[D', right: '\x1b[C' };
get('mobile-keys').addEventListener('click', (event) => {
  const key = event.target.closest('button')?.dataset.key;
  if (!activeSession || !key) return;
  if (key === 'ctrl') {
    ctrlPressed = !ctrlPressed;
    event.target.setAttribute('aria-pressed', String(ctrlPressed));
  } else {
    terminalInput(activeSession, terminalKeys[key]);
  }
  activeSession.terminal.focus();
});

async function updateApp(automatic = false) {
  const button = get('updates');
  if (button.disabled) return;
  button.disabled = true;
  if (!automatic) setStatus('Recherche de mises à jour…');
  let update;
  try {
    update = await check();
    if (!update) {
      if (!automatic) setStatus('Avenzia SSH est à jour.');
      return;
    }
    const busy = connecting || dialog.open || [...sessions.values()].some((session) => session.connected);
    if (busy) {
      setStatus(`Version ${update.version} disponible. Fermez les connexions pour l’installer.`);
      return;
    }
    if (!window.confirm(`Installer la version ${update.version} d’Avenzia SSH ?`)) return;
    installingUpdate = true;
    setStatus(`Installation de la version ${update.version}…`);
    await update.downloadAndInstall();
  } catch (error) {
    if (!automatic || installingUpdate) setStatus(failure(error));
  } finally {
    await update?.close().catch(() => {});
    installingUpdate = false;
    button.disabled = false;
  }
}
get('updates').addEventListener('click', () => updateApp());
if (native) {
  invoke('settings').then((settings) => {
    profiles = settings.profiles;
    renderProfiles();
    get('app-mode').textContent = settings.portable ? `Portable · ${settings.version}` : `Avenzia SSH · ${settings.version}`;
    get('updates').hidden = !settings.updater;
    if (settings.updater) updateApp(true);
  }).catch((error) => setStatus(failure(error)));
} else {
  get('app-mode').textContent = 'Aperçu de l’interface';
  setStatus('Interface de démonstration');
}
