// Sandboxed preload: exposes exactly three narrow functions. No Node, no ipcRenderer, no token.
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

contextBridge.exposeInMainWorld('mohan', {
  invoke: (op: string, args?: unknown) => ipcRenderer.invoke('mohan:invoke', { op, args }),
  onStatus: (cb: (s: unknown) => void) => {
    const h = (_e: IpcRendererEvent, s: unknown) => cb(s);
    ipcRenderer.on('mohan:status', h);
    return () => ipcRenderer.removeListener('mohan:status', h);
  },
  onSessionEnded: (cb: (reason: string) => void) => {
    const h = (_e: IpcRendererEvent, r: string) => cb(r);
    ipcRenderer.on('mohan:session-ended', h);
    return () => ipcRenderer.removeListener('mohan:session-ended', h);
  },
});
