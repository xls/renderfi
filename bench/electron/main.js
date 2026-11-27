// Main process: picks the scenario, opens the window, prints RFBENCH lines.
// See ../SCENARIOS.md for the contract.
const { app, BrowserWindow, Menu, ipcMain } = require('electron');
const path = require('path');

const SCENARIOS = ['hello', 'list', 'form', 'dashboard', 'editor', 'cards', 'app'];

const env = process.env;
const scenario =
  process.argv.slice(1).find((a) => SCENARIOS.includes(a)) ||
  (SCENARIOS.includes(env.BENCH_SCENARIO) ? env.BENCH_SCENARIO : 'hello');
const mode = env.BENCH_MODE || 'script';
const frames = env.BENCH_FRAMES || ''; // empty: the page uses its default
const vsync = env.BENCH_VSYNC === '1';
const idleS = Number(env.BENCH_IDLE_S || 15);

// Throughput mode: no frame rate limit, no vsync. GPU rendering stays on.
if (!vsync) {
  app.commandLine.appendSwitch('disable-frame-rate-limit');
  app.commandLine.appendSwitch('disable-gpu-vsync');
}

Menu.setApplicationMenu(null);

function print(line, then) {
  process.stdout.write('RFBENCH ' + line + '\n', then);
}

function quit() {
  // Wait until stdout has the last line, then leave at once.
  process.stdout.write('', () => app.exit(0));
}

// The renderer sends lines and 'quit' on one channel, so they stay in order.
ipcMain.on('rfbench', (_event, kind, text) => {
  if (kind === 'line') {
    print(text);
    if (mode === 'idle' && text.startsWith('first_frame ')) {
      // The only timer in idle mode: the quit at the end.
      setTimeout(quit, idleS * 1000);
    }
  } else if (kind === 'quit') {
    quit();
  }
});

app.whenReady().then(() => {
  const win = new BrowserWindow({
    width: 1280,
    height: 800,
    useContentSize: true,
    resizable: false,
    title: 'bench ' + scenario,
    backgroundColor: '#1d1f23',
    show: true,
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      backgroundThrottling: false,
      spellcheck: false,
    },
  });
  win.loadFile(path.join(__dirname, 'src', scenario + '.html'), {
    query: { mode, frames, vsync: vsync ? '1' : '0' },
  });
});

app.on('window-all-closed', () => app.quit());
