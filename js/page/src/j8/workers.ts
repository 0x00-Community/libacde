import type { WorkersNative } from '@acde/dom'
import type { WorkerSideNative } from '@acde/dom/worker'
import { StructuredClone } from './clone'

function opened(kind: string, payload: unknown): [string, unknown] {
  if (kind !== 'message') return [kind, payload]
  try {
    return ['message', StructuredClone.deserialize(payload as Uint8Array)]
  } catch {
    return ['messageerror', undefined]
  }
}

export function pageWorkers(n: WorkersNative): WorkersNative {
  return {
    spawn: (id, name) => n.spawn(id, name),
    load: (id, url, source, module, env) => n.load(id, url, source, module, env),
    post: (id, message, transfer) => n.post(id, StructuredClone.serialize(message), transfer),
    terminate: (id) => n.terminate(id),
    frame: (id, time) => n.frame(id, time),
    onEvent: (fn) => n.onEvent((id, kind, payload) => fn(id, ...opened(kind, payload))),
  }
}

export function workerSide(n: WorkerSideNative): WorkerSideNative {
  return {
    post: (message, transfer) => n.post(StructuredClone.serialize(message), transfer),
    onEvent: (fn) => n.onEvent((kind, payload) => fn(...opened(kind, payload))),
    close: () => n.close(),
    error: (message, filename, lineno, colno) => n.error(message, filename, lineno, colno),
    wantFrame: () => n.wantFrame(),
  }
}
