import { installWorkerScope, type WorkerNatives } from '@acde/dom/worker'
import { bare } from '../primordials'
import { reportingHost, type J8Host, type J8Tasks, Tasks, unregistered } from './host'
import { workerSide } from './workers'

interface J8WorkerNatives extends WorkerNatives {
  readonly host: J8Host
  readonly tasks: J8Tasks
}

let booted = false

export default function boot(natives: J8WorkerNatives): void {
  if (booted) throw new TypeError('the worker is already running')
  booted = true
  const tasks = new Tasks(natives.tasks, () => natives.host.now())
  void tasks.run().finally(() => natives.tasks.close())
  const host = bare({
    ...reportingHost(natives.host, tasks, unregistered),
    onTaskEnd: (fn: () => void) => {
      tasks.ended = fn
    },
  })
  installWorkerScope(globalThis, host, { ...natives, worker: workerSide(natives.worker) })
}
