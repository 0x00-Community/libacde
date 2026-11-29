import { CALLBACK, type ServiceShape } from '../manager/manager'
import { process } from '../../../page/src/sys/process'
import type { LocalApp, LocalService } from './registry'
import { forbidden, refusal, type LocalLink, type Peer } from './link'

export const RESERVED = new Set(['lock', 'supervisor', 'windows', 'apps', 'window', 'open', 'desktop', 'desktops', 'session', 'debug', 'inspect',
  'packages', 'launch', 'openPath', 'handlers', 'setDefault', 'capabilities', 'permissions', 'icons', 'sounds', 'dev'])
export const SYSTEM_CAPABILITIES = new Set(['fs', 'terminal', 'network', 'system', 'processes', 'bluetooth', 'audio', 'devices', 'power', 'input', 'display',
  'office', 'launch', 'slots', 'open', 'openFiles', 'camera', 'microphone', 'idleDetection'])
const SERVICE_ANSWER_MS = 30000

export interface DesktopService {
  readonly peer: Peer
  readonly link: LocalLink
  readonly spec: LocalService
  readonly ended: Promise<void>
}

export interface ServicesHost {
  next(): number
  app(id: string): LocalApp | undefined
  pageLink(page: Peer): LocalLink | null
  shapesChanged(): void
}

interface Provided {
  readonly namespace: string
  readonly service: string
  readonly peer: Peer
  readonly shape: ServiceShape
}

interface Forward {
  readonly caller: Peer
  readonly resolve: (value: unknown) => void
  readonly reject: (error: Error) => void
  readonly service: Peer
}

interface LentFn {
  readonly page: Peer
  readonly number: number
  readonly services: Set<number>
}

export class LocalServices {
  readonly running = new Map<string, DesktopService>()
  readonly #provided: Provided[] = []
  readonly #forwards = new Map<number, Forward>()
  readonly #functions = new Map<number, LentFn>()

  constructor(readonly host: ServicesHost) {}

  shapes(kind: 'desktop' | 'app', app: LocalApp | null): Record<string, ServiceShape> {
    const allowed = (service: string) => kind === 'desktop' || (app?.app.services ?? []).includes(service)
    return Object.fromEntries(this.#provided.filter((p) => allowed(p.service)).map((p) => [p.namespace, p.shape]))
  }

  call(caller: Peer, namespace: string, method: string, args: readonly unknown[]): Promise<unknown> {
    const app = caller.app ? this.host.app(caller.app) : null
    const allowed = (service: string) => caller.kind !== 'app' || (app?.app.services ?? []).includes(service)
    const provided = this.#provided.find((p) => p.namespace === namespace && allowed(p.service))
    if (!provided) {
      if (caller.kind !== 'app' || (app?.app.services ?? []).includes(namespace)) {
        return Promise.reject(refusal(503, 'unavailable', `acde.${namespace} is not running`))
      }
      const label = app?.app.label ?? 'the desktop'
      const how = `if a desktop service provides it, list that service's name in the services of ${label}`
      return Promise.reject(forbidden(`acde:${namespace} is not a system module; ${how}`))
    }
    const service = this.running.get(provided.service)
    if (!service) return Promise.reject(refusal(503, 'unavailable', `acde.${namespace} is not running`))
    const forward = this.host.next()
    const lent = args.map((a) => this.#lendFunctions(caller, provided.peer, a))
    const callerJson = caller.kind === 'app' ? { kind: 'app', app: caller.app, instance: caller.instance } : { kind: 'desktop' }
    return new Promise<unknown>((resolve, reject) => {
      this.#forwards.set(forward, { caller, resolve, reject, service: provided.peer })
      const timer = setTimeout(() => {
        if (this.#forwards.delete(forward)) reject(refusal(504, 'timeout', `acde.${namespace}.${method} did not answer within ${SERVICE_ANSWER_MS} ms`))
      }, SERVICE_ANSWER_MS)
      const settle = this.#forwards.get(forward)!
      this.#forwards.set(forward, {
        ...settle,
        resolve: (value) => {
          clearTimeout(timer)
          resolve(value)
        },
        reject: (error) => {
          clearTimeout(timer)
          reject(error)
        },
      })
      service.link.push({ type: 'call', id: forward, service: namespace, method, args: lent, caller: callerJson })
    })
  }

  #lendFunctions(page: Peer, service: Peer, value: unknown): unknown {
    if (Array.isArray(value)) return value.map((v) => this.#lendFunctions(page, service, v))
    if (typeof value !== 'object' || value === null) return value
    const record = value as Record<string, unknown>
    const keys = Object.keys(record)
    if (keys.length === 1 && typeof record[CALLBACK] === 'number') {
      const number = record[CALLBACK] as number
      const known = [...this.#functions].find(([, f]) => f.page.id === page.id && f.number === number)
      if (known) {
        known[1].services.add(service.id)
        return { [CALLBACK]: known[0] }
      }
      const global = this.host.next()
      this.#functions.set(global, { page, number, services: new Set([service.id]) })
      return { [CALLBACK]: global }
    }
    return Object.fromEntries(Object.entries(record).map(([k, v]) => [k, this.#lendFunctions(page, service, v)]))
  }

  frame(peer: Peer, frame: Record<string, unknown>): void {
    const ready = frame['ready'] as { provides?: Record<string, ServiceShape> } | undefined
    if (ready) return this.#ready(peer, ready.provides ?? {})
    const invoke = frame['invoke'] as { fn?: unknown; args?: unknown } | undefined
    if (invoke && typeof invoke.fn === 'number') return this.#invoke(peer, invoke.fn, invoke.args ?? [])
    if (typeof frame['id'] === 'number') {
      const forward = this.#forwards.get(frame['id'])
      if (!forward || forward.service.id !== peer.id) return
      this.#forwards.delete(frame['id'])
      if (Object.hasOwn(frame, 'error')) {
        const e = (frame['error'] ?? {}) as { status?: number; code?: string; message?: string }
        forward.reject(refusal(e.status ?? 500, e.code ?? 'internal', e.message ?? 'the service failed'))
      } else forward.resolve(frame['ok'] ?? null)
    }
  }

  #ready(peer: Peer, provides: Record<string, ServiceShape>): void {
    const name = peer.service!
    for (let i = this.#provided.length - 1; i >= 0; i--) if (this.#provided[i]!.peer.id === peer.id) this.#provided.splice(i, 1)
    for (const [namespace, shape] of Object.entries(provides)) {
      const other = this.#provided.find((p) => p.namespace === namespace)
      const system = RESERVED.has(namespace) || SYSTEM_CAPABILITIES.has(namespace)
      if (system) process.stderr.write(`acdev: service ${name}: acde:${namespace} is a system module's name: dropped\n`)
      else if (other) process.stderr.write(`acdev: service ${name}: acde:${namespace} is already service ${other.service}'s: dropped\n`)
      else this.#provided.push({ namespace, service: name, peer, shape })
    }
    this.host.shapesChanged()
  }

  #invoke(service: Peer, fn: number, args: unknown): void {
    const lent = this.#functions.get(fn)
    if (!lent || !lent.services.has(service.id)) return this.running.get(service.service ?? '')?.link.push({ type: 'release', fn })
    this.host.pageLink(lent.page)?.push({ type: 'invoke', fn: lent.number, args })
  }

  release(page: Peer, number: number): void {
    const found = [...this.#functions].find(([, f]) => f.page.id === page.id && f.number === number)
    if (!found) return
    this.#functions.delete(found[0])
    for (const id of found[1].services) [...this.running.values()].find((s) => s.peer.id === id)?.link.push({ type: 'release', fn: found[0] })
  }

  forget(page: Peer): void {
    for (const [, f] of [...this.#functions]) if (f.page.id === page.id) this.release(page, f.number)
    for (const [id, f] of [...this.#forwards]) if (f.caller.id === page.id) this.#forwards.delete(id)
  }

  gone(peer: Peer): void {
    for (const [id, f] of [...this.#forwards]) {
      if (f.service.id !== peer.id) continue
      this.#forwards.delete(id)
      f.reject(refusal(503, 'unavailable', 'the desktop service ended before it answered'))
    }
    for (const f of this.#functions.values()) f.services.delete(peer.id)
    const had = this.#provided.length
    for (let i = this.#provided.length - 1; i >= 0; i--) if (this.#provided[i]!.peer.id === peer.id) this.#provided.splice(i, 1)
    if (this.running.get(peer.service ?? '')?.peer.id === peer.id) this.running.delete(peer.service ?? '')
    if (this.#provided.length !== had) this.host.shapesChanged()
  }
}
