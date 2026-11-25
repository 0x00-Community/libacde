import { installWorkerScope, type OffscreenNative, type WorkerSideNative } from '@acde/dom/worker'
import type { BackendTransport, HostNative } from '@acde/dom'

interface WorkerNatives {
  readonly host: HostNative
  readonly worker: WorkerSideNative
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly offscreen: OffscreenNative
}

export default function boot(natives: WorkerNatives): void {
  installWorkerScope(globalThis, natives.host, natives.worker, natives.backend, natives.offscreen)
}
