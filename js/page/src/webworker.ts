import { installWorkerScope, type WorkerNatives } from '@acde/dom/worker'
import type { HostNative } from '@acde/dom'

export default function boot(natives: WorkerNatives & { readonly host: HostNative }): void {
  installWorkerScope(globalThis, natives.host, natives)
}
