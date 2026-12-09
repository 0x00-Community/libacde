import { installApplicationBackend, type ApplicationBackendNative } from '../application-backend'
import { nativeRegistry, reportingHost, type J8Host, type J8Tasks, Tasks } from './host'

interface BackendNatives {
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly applicationBackend: ApplicationBackendNative
}

let booted = false

export default function boot(native: BackendNatives): Promise<void> {
  if (booted) throw new TypeError('the application backend is already running')
  booted = true
  const tasks = new Tasks(native.tasks, () => native.host.now())
  void tasks.run().finally(() => native.tasks.close())
  return installApplicationBackend(reportingHost(native.host, tasks, nativeRegistry(native.host), 'app backend'), native.applicationBackend)
}
