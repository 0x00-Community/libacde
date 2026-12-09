import type { SysNative, WebGrants, WebThreadHandle } from '../../page/src/sys/natives'
import { StructuredClone } from '../../page/src/j8/clone'
import { reportingHost, Tasks, unregistered, type J8Host, type J8Tasks } from '../../page/src/j8/host'
import launch from './main'

interface J8Webs {
  spawnWeb(
    name: string,
    init: unknown,
    heapMb: number,
    env: Record<string, string>,
    onMessage: (bytes: Uint8Array) => void,
    onExit: (code: number, reason: string | null) => void,
    grants: WebGrants,
  ): number
  postWeb(id: number, bytes: Uint8Array): void
  dialogAnswer(id: number, token: number, answer: string): void
  activateWeb(id: number): void
  pasteWeb(id: number): void
  takeDrop(id: number): string | null
  terminateWeb(id: number): void
  webBusyMs(id: number): number
  webCpuMs(id: number): number
}

type LauncherNatives = Parameters<typeof launch>[0]

interface J8LauncherNatives {
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly sys: Omit<SysNative, 'spawnWeb'> & J8Webs
  readonly native: LauncherNatives['native']
  readonly script?: string
}

function webs(n: J8Webs) {
  return (
    name: string,
    init: { readonly token?: unknown },
    heapMb: number,
    env: Record<string, string>,
    onMessage: (message: unknown) => void,
    onExit: (code: number, reason: string | null) => void,
    grants: WebGrants,
  ): WebThreadHandle => {
    const wire = { ...init, token: String(init.token) }
    const id = n.spawnWeb(name, wire, heapMb, env, (bytes) => onMessage(StructuredClone.deserialize(bytes)), onExit, grants)
    return {
      post: (message) => n.postWeb(id, StructuredClone.serialize(message)),
      answerDialog: (token, answer) => n.dialogAnswer(id, token, answer),
      activate: () => n.activateWeb(id),
      paste: () => n.pasteWeb(id),
      dropped: () => n.takeDrop(id),
      terminate: () => n.terminateWeb(id),
      busyMs: () => n.webBusyMs(id),
      cpuMs: () => n.webCpuMs(id),
    }
  }
}

let booted = false

export default function boot(n: J8LauncherNatives): void {
  if (booted) throw new TypeError('the launcher is already running')
  booted = true
  const tasks = new Tasks(n.tasks, () => n.host.now(), false)
  const host = reportingHost(n.host, tasks, unregistered, 'launcher')
  const sys: SysNative = { ...n.sys, spawnWeb: webs(n.sys) }
  const fail = (error: unknown, kind?: string): void => {
    try {
      const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
      n.host.print(2, `launcher: ${kind ? `${kind}: ` : ''}${text}`)
    } finally {
      sys.exit(1)
    }
  }
  if (n.script !== undefined) {
    host.setReporter((error, promise) => fail(error, promise ? 'unhandled rejection' : 'uncaught exception'))
  }
  void tasks.run()
  const start = async (): Promise<void> => {
    if (n.script === undefined) return launch({ host, sys, native: n.native })
    Object.assign(globalThis, { acde_host: host, acde_sys: sys, acde_native: n.native })
    await import(n.script)
  }
  start().catch(fail)
}
