import type { ConnectionStatus, InvokeResult, OpArgs, OpName } from '../electron/ipc-contract';

declare global {
  interface Window {
    mohan: {
      invoke(op: string, args?: unknown): Promise<InvokeResult>;
      onStatus(cb: (s: ConnectionStatus) => void): () => void;
      onSessionEnded(cb: (reason: string) => void): () => void;
    };
  }
}

export type { ConnectionStatus, InvokeResult };

export function invoke<K extends OpName>(op: K, args: OpArgs<K>): Promise<InvokeResult> {
  return window.mohan.invoke(op, args);
}

export function errorText(r: InvokeResult): string {
  if (r.ok) return '';
  const issues = Array.isArray(r.error.details)
    ? ' — ' + (r.error.details as { path?: unknown[]; message?: string }[]).map(i => `${(i.path ?? []).join('.')}: ${i.message}`).join('; ')
    : '';
  return `${r.error.message}${issues}${r.error.correlationId ? ` (ref ${r.error.correlationId.slice(0, 8)})` : ''}`;
}

export const fmtTime = (iso: string | null | undefined) =>
  iso ? new Date(iso).toLocaleString('en-IN', { timeZone: 'Asia/Kolkata', dateStyle: 'medium', timeStyle: 'medium' }) : '—';
