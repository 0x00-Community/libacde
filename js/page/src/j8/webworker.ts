import { installWorkerScope, type WorkerNatives } from '@acde/dom/worker'
import { reportingHost, type J8Host, type J8Tasks, Tasks } from './host'
import { workerSide } from './workers'

interface J8WorkerNatives extends WorkerNatives {
  readonly host: J8Host
  readonly tasks: J8Tasks
}

const natives = (globalThis as unknown as { __j8_native: J8WorkerNatives }).__j8_native
const tasks = new Tasks(natives.tasks, () => natives.host.now())
void tasks.run().finally(() => natives.tasks.close())
const host = {
  ...reportingHost(natives.host, tasks, {}),
  onTaskEnd: (fn: () => void) => {
    tasks.ended = fn
  },
}
installWorkerScope(globalThis, host, { ...natives, worker: workerSide(natives.worker) })
