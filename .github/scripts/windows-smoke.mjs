import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const [exe, edition, version, updates] = process.argv.slice(2);
const expectedMode = `${edition === 'Portable' ? 'Portable' : 'Avenzia SSH'} · ${version}`;
const port = await new Promise((resolve, reject) => {
  const server = createServer().once('error', reject).listen(0, '127.0.0.1', () => {
    const { port } = server.address();
    server.close((error) => error ? reject(error) : resolve(port));
  });
});
const profile = await mkdtemp(join(tmpdir(), 'avenzia-webview-'));
const processUnderTest = spawn(exe, {
  cwd: dirname(exe),
  env: {
    ...process.env,
    WEBVIEW2_USER_DATA_FOLDER: profile,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  },
  stdio: ['ignore', 'inherit', 'inherit'],
});
const stop = new AbortController();
const exited = new Promise((_, reject) => {
  processUnderTest.once('error', reject);
  processUnderTest.once('exit', (code) => reject(new Error(`Application stopped (${code}).`)));
});

function readInterface(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    const timer = setTimeout(() => {
      socket.close();
      reject(new Error('WebView2 did not answer the startup probe.'));
    }, 2500);
    socket.addEventListener('open', () => socket.send(JSON.stringify({
      id: 1,
      method: 'Runtime.evaluate',
      params: {
        expression: `JSON.stringify({
          mode: document.getElementById('app-mode')?.textContent,
          updates: !document.getElementById('updates')?.hidden,
          terminal: Boolean(document.getElementById('welcome-connect'))
        })`,
      },
    })), { once: true });
    socket.addEventListener('message', ({ data }) => {
      const response = JSON.parse(data);
      if (response.id !== 1) return;
      clearTimeout(timer);
      socket.close();
      resolve(response.result?.result?.value);
    });
    socket.addEventListener('error', () => {
      clearTimeout(timer);
      reject(new Error('Could not connect to the WebView2 debugging endpoint.'));
    }, { once: true });
  });
}

async function verifyStartup() {
  let observed;
  const deadline = Date.now() + 60_000;
  while (!stop.signal.aborted && Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`, {
        signal: AbortSignal.any([stop.signal, AbortSignal.timeout(1500)]),
      });
      const pages = await response.json();
      const page = pages.find((candidate) => candidate.type === 'page' && candidate.title === 'Avenzia SSH');
      if (page) {
        const value = await readInterface(page.webSocketDebuggerUrl);
        if (value) observed = JSON.parse(value);
        if (observed?.mode === expectedMode
            && observed.terminal
            && observed.updates === (updates.toLowerCase() === 'true')) {
          console.log(`${edition}: window and frontend initialized (${observed.mode}).`);
          return;
        }
      }
    } catch (error) {
      observed = error.message;
    }
    await sleep(500, undefined, { signal: stop.signal });
  }
  throw new Error(`${edition}: startup not confirmed. Observed: ${JSON.stringify(observed)}`);
}

try {
  await Promise.race([verifyStartup(), exited]);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
} finally {
  stop.abort();
  processUnderTest.kill();
  await rm(profile, { force: true, recursive: true }).catch(() => {});
}
