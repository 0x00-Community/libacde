import { installApplicationBackend, type ApplicationBackendNative } from '../application-backend'
import { reportingHost, type J8Host, type J8Tasks, Tasks } from './host'

interface BackendNatives {
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly applicationBackend: ApplicationBackendNative
  modules: Record<string, object>
}

const native = (globalThis as unknown as { __j8_native: BackendNatives }).__j8_native
native.modules = Object.create(null)
const tasks = new Tasks(native.tasks, () => native.host.now())
void tasks.run().finally(() => native.tasks.close())
await installApplicationBackend(reportingHost(native.host, tasks, native.modules, 'app backend'), native.applicationBackend)
