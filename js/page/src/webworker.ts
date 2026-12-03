import { installApplicationBackend, type ApplicationBackendNative } from './application-backend'
import { installWorkerScope, type WorkerNatives } from '@acde/dom/worker'
import type { HostNative } from '@acde/dom'

export default function boot(natives: (WorkerNatives | { readonly applicationBackend: ApplicationBackendNative }) & { readonly host: HostNative }): void {
  if ('applicationBackend' in natives) void installApplicationBackend(natives.host, natives.applicationBackend)
  else installWorkerScope(globalThis, natives.host, natives)
}
