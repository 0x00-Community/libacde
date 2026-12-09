import type { Env } from '../../../page/src/language'
import { sys } from './natives'

export type { Env }

let env: Env | null = null

export const process = {
  get env(): Env {
    return (env ??= sys().env())
  },
  get argv(): readonly string[] {
    return sys().argv
  },
  get platform(): string {
    return sys().platform
  },
  get pid(): number {
    return sys().pid
  },
  getuid(): number {
    return sys().getuid()
  },
  exit(code = 0): never {
    return sys().exit(code)
  },
  kill(pid: number, signal: string = 'SIGTERM'): true {
    if (!sys().kill(pid, signal)) throw Object.assign(new Error(`kill ${pid}: no such process`), { code: 'ESRCH' })
    return true
  },
  stdout: { write: (text: string): boolean => (sys().stdout(text), true) },
  stderr: { write: (text: string): boolean => (sys().stderr(text), true) },
}

const GROUP_POLL_MS = 50
const GROUP_KILL_WAIT_MS = 1000

export function endGroup(pid: number, ms: number): Promise<boolean> {
  const alive = () => sys().kill(-pid, '0')
  if (!alive()) return Promise.resolve(true)
  sys().kill(-pid, 'SIGTERM')
  const killAt = Date.now() + ms
  return new Promise((done) => {
    const check = () => {
      if (!alive()) return done(true)
      const late = Date.now() - killAt
      if (late >= 0) sys().kill(-pid, 'SIGKILL')
      if (late >= GROUP_KILL_WAIT_MS) return done(false)
      setTimeout(check, GROUP_POLL_MS)
    }
    setTimeout(check, GROUP_POLL_MS)
  })
}

export function stopGroup(pid: number, alive: () => boolean, ms: number): ReturnType<typeof setTimeout> {
  sys().kill(-pid, 'SIGTERM')
  return setTimeout(() => {
    if (alive()) sys().kill(-pid, 'SIGKILL')
  }, ms)
}

const signalListeners = new Map<string, (() => void)[]>()
let listening = false
export function onceSignal(name: 'SIGINT' | 'SIGTERM' | 'SIGHUP', listener: () => void): void {
  signalListeners.set(name, [...(signalListeners.get(name) ?? []), listener])
  if (listening) return
  listening = true
  sys().onSignal((signal) => {
    const listeners = signalListeners.get(signal) ?? []
    signalListeners.delete(signal)
    if (!listeners.length && signal !== 'SIGHUP') sys().exit(signal === 'SIGINT' ? 130 : 143)
    for (const run of listeners) run()
  })
}
