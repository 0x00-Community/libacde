import { API_LEVEL, Manifest, SHARED_PLACES, SHELL_MODULES, type AppManifest } from '@acde/api/manifest'
import type { Welcome } from '../manager/manager'
import { join } from '../../../page/src/sys/path'
import { xdgHome } from '../../../page/src/sys/os'
import { mkdirSync } from '../../../page/src/sys/fs'
import { process } from '../../../page/src/sys/process'
import type { RuntimeSettings } from '../../../page/src/sys/settings'
import { badRequest, forbidden, unsupported, type Peer } from './link'
import type { LocalApp, LocalRegistry, LocalService } from './registry'
import type { WallpaperAsk } from './wallpapers'
import { RESERVED, SYSTEM_CAPABILITIES, type LocalServices } from './services'

const PRIVILEGED = ['terminal', 'system', 'bluetooth', 'devices', 'power', 'input', 'display', 'office'] as const

export function declares(app: LocalApp, capability: string): boolean {
  return !!(app.app.capabilities as Record<string, unknown>)[capability]
}

export class LocalGrants {
  readonly #registry: () => LocalRegistry
  readonly #services: LocalServices
  readonly #backendUp: () => boolean
  readonly #settings: () => RuntimeSettings

  constructor(registry: () => LocalRegistry, services: LocalServices, backendUp: () => boolean, given: () => RuntimeSettings) {
    this.#registry = registry
    this.#services = services
    this.#backendUp = backendUp
    this.#settings = given
  }

  #grants(app: LocalApp | null, key: string): Record<string, unknown> {
    const trusted = app === null || app.package.system
    const has = (capability: string) => app === null || declares(app, capability)
    const privileged = (capability: (typeof PRIVILEGED)[number]) => trusted && has(capability)
    const root = this.#settings().storage || join(xdgHome('data'), 'acde', 'storage')
    const sandbox = !!this.#settings().places
    const places = app === null ? [...SHARED_PLACES] : Manifest.places(app.app.capabilities)
    const fs = app === null || declares(app, 'fs') ? { places: sandbox ? places : [], paths: app !== null && Manifest.paths(app.app) } : null
    return {
      app: app?.app.id ?? null, fs, network: has('network'), audio: has('audio'),
      processes: trusted && has('processes') ? { signal: app !== null && Manifest.signals(app.app.capabilities) } : null,
      ...Object.fromEntries(PRIVILEGED.map((capability) => [capability, privileged(capability)])),
      camera: app !== null && has('camera'), microphone: app !== null && has('microphone'),
      storage: { key, dir: join(root, key), legacy: null },
    }
  }

  desktopWelcome(): Welcome {
    const { desktop } = this.#registry()
    const pkg = desktop.package
    return {
      api: API_LEVEL, kind: 'desktop', level: 'desktop', dir: pkg.dir, desktop: desktop.desktop,
      resources: [...pkg.resources, ...this.#registry().packageResources()],
      tier: { level: API_LEVEL, system: true, shell: [...SHELL_MODULES], refused: {} } as unknown as Welcome['tier'],
      grants: this.#grants(null, `desktop-${desktop.desktop.id}`) as unknown as Welcome['grants'],
      request: null, services: this.#services.shapes('desktop', null), session: { own: true },
    }
  }

  appWelcome(app: LocalApp, instance: number, request: Record<string, unknown> | null): Welcome {
    const system = app.package.system
    const caps = app.app.capabilities as Record<string, unknown>
    const shell = SHELL_MODULES.filter((m) => system && !!caps[m])
    const tier = { level: API_LEVEL, system, shell, refused: {} }
    const welcome: Welcome = {
      api: API_LEVEL, kind: 'app', level: system ? 'system' : 'third-party', dir: app.dir, app: app.app, resources: app.resources,
      tier: tier as unknown as Welcome['tier'], grants: this.#grants(app, `app-${app.app.id}`) as unknown as Welcome['grants'], request, instance,
      services: this.#services.shapes('app', app),
    }
    return shell.includes('session') ? { ...welcome, session: { own: true } } : welcome
  }

  wallpaperWelcome(ask: WallpaperAsk, instance: number): Welcome {
    const raw = Manifest.app({ id: ask.id, label: ask.id, icon: 'preferences-desktop-wallpaper', entry: `/${ask.entry}` })
    if (typeof raw === 'string') throw badRequest(`backend.openWallpaper: ${raw}`)
    const app = { ...raw, id: `backend:${ask.id}`, capabilities: {} } as Welcome['app'] & object
    const resources = [{ prefix: '/', dirs: [join(ask.dir, '/')] }, ...(ask.media ? [{ prefix: '/media/', dirs: [join(ask.media, '/')] }] : [])]
    const nothing = Object.fromEntries(PRIVILEGED.map((capability) => [capability, false]))
    const grants = {
      app: app.id, fs: null, network: false, audio: false, processes: null, ...nothing, camera: false, microphone: false,
      storage: { key: `backend-${ask.id}`, dir: '', legacy: null },
    }
    return {
      api: API_LEVEL, kind: 'app', level: 'third-party', dir: ask.dir, app, resources,
      tier: { level: API_LEVEL, system: false, shell: [], refused: {} } as unknown as Welcome['tier'],
      grants: grants as unknown as Welcome['grants'], request: null, instance, services: {}, port: { data: ask.data },
    }
  }

  serviceWelcome(spec: LocalService): Welcome {
    const { desktop } = this.#registry()
    const pkg = desktop.package
    const state = join(xdgHome('state'), 'acde', pkg.name, spec.grant.name)
    try {
      mkdirSync(state, { recursive: true, mode: 0o700 })
    } catch (error) {
      process.stderr.write(`acdev: the state folder of service ${spec.grant.name}: ${(error as Error).message}\n`)
    }
    return {
      api: API_LEVEL, kind: 'service', level: 'service', name: `${desktop.desktop.id}.${spec.grant.name}`, dir: pkg.dir,
      module: spec.module, modules: spec.grant.modules,
      stateDir: state, resources: pkg.resources,
      tier: { level: API_LEVEL, system: true, shell: spec.grant.modules, refused: {} } as unknown as Welcome['tier'],
      grants: this.#grants(null, `service-${spec.grant.name}`) as unknown as Welcome['grants'], request: null,
      ...(spec.grant.backend && { backend: { role: spec.grant.backend, up: this.#backendUp() } }),
    }
  }

  admit(peer: Peer, service: string, method: string, args: readonly unknown[]): 'manager' | 'service' {
    const desktop = peer.kind === 'desktop'
    const app = peer.app ? (this.#registry().app(peer.app) ?? null) : null
    const label = app?.app.label ?? 'the desktop'
    const holds = (capability: string) => desktop || (app !== null && declares(app, capability))
    const needs = (what: string, capability: string) => forbidden(`${what} needs "${capability}" in the capabilities of ${label}`)
    const shell = (module: string) => {
      if (desktop) return
      const only = 'only the desktop, its services and system apps may import it'
      if (!app?.package.system) throw forbidden(`acde:${module} is a shell module: ${only}, and ${label} is not a system app`)
      if (!holds(module)) throw forbidden(`acde:${module} is a shell module: declare "${module}" in the capabilities of ${label}`)
    }
    const call = `${service}.${method}`
    if (service === 'session' || service === 'desktops') {
      shell(service)
      return 'manager'
    }
    const plain = ['window.ready', 'window.setTitle', 'window.setMenus', 'window.requestAttention', 'window.openUrl', 'window.open', 'window.opened', 'page.shown', 'page.notify', 'apps.list']
    if (plain.includes(call)) return 'manager'
    if (call === 'actions.event') {
      if (!app) throw forbidden('actions.event: only an app\'s page answers the operations handed to it')
      return 'manager'
    }
    if (call === 'apps.open') {
      if (!desktop) mayOpen(app?.app ?? null, args)
      return 'manager'
    }
    if (call === 'apps.openPath' || call === 'apps.handlers') {
      if (!holds('openFiles')) throw needs(`acde:${method}`, 'openFiles')
      return 'manager'
    }
    if (call === 'apps.setDefault') return shell('setDefault'), 'manager'
    if (service === 'apps' || service === 'packages') return shell('packages'), 'manager'
    if (call === 'capabilities.request') {
      const name = args[0]
      if (typeof name !== 'string') throw badRequest('capabilities.request needs a capability name')
      if (!holds(name)) throw needs(`capabilities.request(${JSON.stringify(name)})`, name)
      return 'manager'
    }
    if (service === 'launch') {
      if (!holds('launch') && !holds('slots')) throw needs('acde:launch', 'launch" or "slots')
      return 'manager'
    }
    if (service === 'windows' || service === 'permissions' || service === 'software') return shell(service), 'manager'
    if ((SHELL_MODULES as readonly string[]).includes(service)) return shell(service), 'manager'
    if (service === 'inspect' || service === 'debug' || service === 'dev') {
      if (!desktop) throw forbidden(`${call}: only the desktop or a development session`)
      return 'manager'
    }
    if (RESERVED.has(service) || SYSTEM_CAPABILITIES.has(service)) throw unsupported(service, method)
    if (desktop || (app?.app.services ?? []).length > 0) return 'service'
    throw forbidden(`acde:${service} is not a system module; if a desktop service provides it, list that service's name in the services of ${label}`)
  }

  serviceMay(peer: Peer, service: string, method: string): void {
    if (service === 'apps' && method === 'list') return
    const granted = this.#services.running.get(peer.service ?? '')?.spec.grant.modules ?? []
    if ((SHELL_MODULES as readonly string[]).includes(service) && (granted as readonly string[]).includes(service)) return
    throw forbidden(`service ${peer.service} may call acde:${service} only if the desktop lists it in the service's modules`)
  }
}

export function mayOpen(caller: AppManifest | null, args: readonly unknown[]): void {
  const label = caller?.label ?? 'this caller'
  const holds = (capability: string) => !!(caller?.capabilities as Record<string, unknown> | undefined)?.[capability]
  const [target, request] = typeof args[0] === 'string' ? [args[0], args[1]] : [null, args[0]]
  const kind = (request as { kind?: unknown } | null | undefined)?.kind
  if (target === null) {
    if (kind !== 'open-file' && kind !== 'open-link') throw badRequest('apps.open needs an app id or a system request (open-file, open-link)')
    if (holds('openFiles')) return
    throw forbidden(`opening files and links by type needs "openFiles" in the capabilities of ${label}`)
  }
  if (kind === 'open-file' && !holds('openFiles')) throw forbidden(`handing a file to ${target} needs "openFiles" in the capabilities of ${label}`)
  const open = (caller?.capabilities as Record<string, unknown> | undefined)?.['open']
  if (open === true || (Array.isArray(open) && open.includes(target))) return
  throw forbidden(`open ${target} needs "open" (true or a list with ${target}) in the capabilities of ${label}`)
}
