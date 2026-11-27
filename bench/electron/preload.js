// Gives the page two calls to the main process, and nothing else.
const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('rfbench', {
  line: (text) => ipcRenderer.send('rfbench', 'line', String(text)),
  quit: () => ipcRenderer.send('rfbench', 'quit'),
});
