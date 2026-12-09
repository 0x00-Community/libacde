import type {
  AppBackend, AppFrame, AppLifecycle, AppManifest as AppEntry, Capabilities, DesktopBackend, PackageManifest, WindowMaterial,
} from '../acde-api/src/index'
import { API_LEVEL, MIN_API_LEVEL } from './level.ts'
import { FS_ROOTS, SHARED_PLACES } from './places.ts'
import { actions as appActions } from './actions.ts'
import legacyIcons from '../acde-api/legacy-icons.json' with { type: 'json' }

export type { Capabilities, PackageManifest } from '../acde-api/src/index'
export type { CapabilityState, CapabilityStatus, PlatformSupport, RunningMode, WindowFeatures } from '../acde-api/src/index'
export { API_LEVEL, FS_ROOTS, MIN_API_LEVEL, SHARED_PLACES }
export type { FsRootName, PlaceCapability, SharedPlace } from '../acde-api/src/index'
export { PLATFORM_SUPPORT, RUNNING_MODES, platformSupport } from './platforms.ts'
export { TOOL_NAME, TOOL_RISKS } from '../acde-api/vendor/plugin-api/src/tools'

export const LEGACY_ICONS: Readonly<Record<string, string>> = legacyIcons


export const SHELL_MODULES = [
  'windows', 'packages', 'session', 'desktops', 'inspect', 'desktop', 'setDefault', 'permissions', 'voice', 'software', 'ime',
] as const

export const APP_MODULES = ['launch', 'apps', 'open', 'openPath', 'handlers', 'window', 'services', 'actions', 'icons', 'sounds'] as const

export type ShellModule = (typeof SHELL_MODULES)[number]

export const SYSTEM_APPS: readonly string[] = ['community-store']

export const SYSTEM_CAPABILITIES = [
  'fs', 'terminal', 'network', 'system', 'processes', 'bluetooth', 'audio', 'devices', 'power', 'input', 'display',
  'office', 'launch', 'slots', 'open', 'openFiles', 'camera', 'microphone', 'idleDetection',
] as const

export const WEB_CAPABILITIES = ['notifications'] as const

export const CAPABILITY_MODULES = [
  'fs', 'terminal', 'network', 'system', 'processes', 'bluetooth', 'audio', 'devices', 'power', 'input', 'display', 'office',
] as const

export const APPROVAL_CAPABILITIES = ['camera', 'microphone', 'idleDetection'] as const

export interface ImportRule {
  readonly allowed: boolean
  readonly missing: string | null
  readonly reason: string | null
  readonly unverified: string | null
}

export const RESERVED_NAMES: ReadonlySet<string> = new Set([...SYSTEM_CAPABILITIES, ...WEB_CAPABILITIES, ...SHELL_MODULES, ...APP_MODULES, 'capabilities'])

export interface DesktopServiceGrant {
  readonly name: string
  readonly modules: ShellModule[]
  readonly backend?: string
}

export interface ConfiguredService extends DesktopServiceGrant {
  readonly module: string
}

export type AppManifest = Required<Omit<AppEntry, 'backend' | 'size' | 'sensitive' | 'window' | 'lifecycle' | 'fallback'>> & {
  readonly fallback: string | null
  readonly lifecycle: Required<AppLifecycle>
  readonly backend: Required<AppBackend> | null
  readonly size: readonly [number, number] | null
  readonly window: { readonly material: WindowMaterial | null; readonly preload?: string; readonly hidden?: boolean; readonly world?: 'main' | 'isolated' }
}

export interface Findings {
  readonly errors: string[]
  readonly warnings: string[]
}

// biome-ignore lint/complexity/noStaticOnlyClass: moved unchanged from @acde/api's validate.ts
/** What the launcher gives every backend itself: an app's backend.env cannot replace these. */
const BACKEND_ENV_RESERVED: ReadonlySet<string> = new Set(['PORT', 'PATH', 'HOME', 'USER', 'XDG_RUNTIME_DIR', 'BASH_ENV', 'ENV'])
/**
 * Families an app's backend.env cannot set: the launcher's own (ACDE_*), and the ones that make the dynamic loader
 * (LD_*, DYLD_*) or the backend's runtime (NODE_*, BUN_*) run other code before the launcher's preload does.
 */
const BACKEND_ENV_RESERVED_PREFIX = /^(ACDE_|LD_|DYLD_|NODE_|BUN_)/i

export class Manifest {
  static readonly HEAP_MB = 256
  static readonly MAX_ID_BYTES = 48
  static readonly MIN_HEAP_MB = 32
  static readonly CAPABILITIES: ReadonlySet<string> = new Set([...SYSTEM_CAPABILITIES, ...SHELL_MODULES])
  static readonly #SHELL: ReadonlySet<string> = new Set(SHELL_MODULES)
  static readonly #PLACES: ReadonlySet<string> = new Set(SHARED_PLACES)
  static readonly #ROOTS: ReadonlySet<string> = new Set(FS_ROOTS)
  static readonly #MIME = /^[\w.+-]+\/([\w.+-]+|\*)$/
  static readonly #ICON_NAME = /^[a-z0-9]+(?:[._-][a-z0-9]+)*$/
  static readonly #ICON_IMAGE = /^\/(?!\/)[^\s\0?#]*\.(svg|png)$/i

  static places(caps: Capabilities): string[] {
    const fs = caps.fs
    return typeof fs === 'object' && fs && Array.isArray(fs.roots) ? fs.roots.filter((root) => Manifest.#ROOTS.has(root)) : []
  }

  static paths(app: Pick<AppManifest, 'capabilities' | 'backend'>): boolean {
    const fs = app.capabilities.fs
    return app.backend !== null && typeof fs === 'object' && fs !== null && fs.paths === true
  }

  static place(capability: string): string | null {
    const name = capability.startsWith('fs.') ? capability.slice(3) : ''
    return Manifest.#ROOTS.has(name) ? name : null
  }

  static #roots(fs: unknown): string[] {
    if (typeof fs !== 'object' || !fs) return []
    const shared = FS_ROOTS.join(', ')
    const { roots, paths } = fs as { roots?: unknown; paths?: unknown }
    if (paths !== undefined && typeof paths !== 'boolean') return ['fs.paths is true or false']
    if (roots === undefined && paths !== undefined) return []
    if (!Array.isArray(roots)) return [`fs.roots lists shared places (${shared})`]
    return roots.filter((root) => !Manifest.#ROOTS.has(root)).map((root) => {
      const named = Manifest.#placeIn(root)
      const fix = named
        ? `: write "${named}", the runtime finds that folder through the system (also when it was moved)`
        : ` (${shared}); any other folder is one the user picks (showDirectoryPicker() with "fs": true)`
      return `fs.roots ${JSON.stringify(root)} is not a shared place${fix}`
    })
  }

  static signals(caps: Capabilities): boolean {
    const processes = caps.processes
    return typeof processes === 'object' && processes !== null && processes.signal === true
  }

  static #processes(processes: unknown): string[] {
    if (processes === undefined || typeof processes === 'boolean') return []
    const shape = 'processes is true or {"signal": true} (signal lets the app end the user\'s own processes)'
    if (typeof processes !== 'object' || processes === null || Array.isArray(processes)) return [shape]
    const extra = Object.keys(processes).filter((key) => key !== 'signal')
    const signal = (processes as { signal?: unknown }).signal
    return extra.length > 0 || (signal !== undefined && typeof signal !== 'boolean') ? [shape] : []
  }

  static #placeIn(root: unknown): string | null {
    if (typeof root !== 'string') return null
    const last = root.split(/[\\/]+/).filter(Boolean).at(-1)?.toLowerCase() ?? ''
    return Manifest.#PLACES.has(last) ? last : null
  }

  static iconName(icon: string): boolean {
    return Manifest.#ICON_NAME.test(icon)
  }

  static icon(icon: string): string {
    return LEGACY_ICONS[icon] ?? icon
  }

  static iconImage(icon: string): boolean {
    return Manifest.#ICON_IMAGE.test(icon)
  }

  static apiLevel(raw: unknown): number | null | string {
    if (raw === undefined) return null
    return Number.isInteger(raw) && (raw as number) > 0 ? (raw as number) : 'acde.apiLevel must be a positive whole number (the contract level)'
  }

  static shellModules(caps: Capabilities): ShellModule[] {
    return SHELL_MODULES.filter((name) => !!caps[name])
  }

  static desktopServices(raw: unknown): DesktopServiceGrant[] | null | string {
    if (raw === undefined || raw === null) return null
    if (!Array.isArray(raw)) return 'services lists service names or {name, modules}'
    const grants: DesktopServiceGrant[] = []
    for (const entry of raw as unknown[]) {
      if (typeof entry === 'string' && entry) {
        grants.push({ name: entry, modules: [] })
        continue
      }
      const fields = (typeof entry === 'object' && entry !== null ? entry : {}) as { name?: unknown; modules?: unknown; backend?: unknown }
      const { name, modules = [], backend } = fields
      if (typeof name !== 'string' || !name) return 'services lists service names or {name, modules}'
      if (!Array.isArray(modules) || modules.some((m) => !Manifest.#SHELL.has(m)))
        return `service ${JSON.stringify(name)}: modules lists shell modules (${SHELL_MODULES.join(', ')})`
      if (backend !== undefined && (typeof backend !== 'string' || !backend))
        return `service ${JSON.stringify(name)}: backend is the name of its role toward the desktop backend`
      const grant = { name, modules: [...(modules as ShellModule[])] }
      grants.push(backend === undefined ? grant : { ...grant, backend: backend as string })
    }
    return grants
  }

  static readonly #BACKEND = 'backend is {unit, program?}: unit the systemd unit template the backend runs as, ending in @ (such as "acdes-session-agent@")'
  static readonly #PROGRAM = 'backend.program is {entry, args?}: entry the module Bun runs as the backend where there is no systemd, a path inside the package (such as dist/backend/main.js), args a list of strings'

  static desktopBackend(raw: unknown): DesktopBackend | null | string {
    if (raw === undefined) return null
    const fields = typeof raw === 'object' && raw !== null && !Array.isArray(raw) ? (raw as { unit?: unknown; program?: unknown }) : {}
    const { unit, program } = fields
    if (typeof unit !== 'string' || unit.length < 2 || !unit.endsWith('@') || unit.includes('/')) return Manifest.#BACKEND
    if (program === undefined) return { unit }
    const given = typeof program === 'object' && program !== null && !Array.isArray(program) ? (program as { entry?: unknown; args?: unknown }) : {}
    const { entry, args = [] } = given
    if (!Manifest.packagePath(entry)) return Manifest.#PROGRAM
    if (!Array.isArray(args) || args.some((arg) => typeof arg !== 'string' || arg.includes('\0'))) return Manifest.#PROGRAM
    return { unit, program: { entry, args: [...(args as string[])] } }
  }

  static configServices(raw: unknown): ConfiguredService[] | string {
    if (raw === undefined || raw === null) return []
    if (typeof raw !== 'object' || Array.isArray(raw)) return 'services maps each service name to its module or {module, modules}'
    const services: ConfiguredService[] = []
    for (const [name, entry] of Object.entries(raw)) {
      const at = `service ${JSON.stringify(name)}`
      if (typeof entry === 'string' && entry) {
        services.push({ name, module: entry, modules: [] })
        continue
      }
      const fields = (typeof entry === 'object' && entry !== null && !Array.isArray(entry) ? entry : {}) as Record<string, unknown>
      const { module, modules, ...rest } = fields
      if (typeof module !== 'string' || !module) return `${at}: a service is its module or {module, modules}`
      const [unknown] = Object.keys(rest)
      if (unknown !== undefined) return `${at}: ${JSON.stringify(unknown)} is not a field of a service (module, modules)`
      const grants = Manifest.desktopServices([{ name, modules }])
      if (!Array.isArray(grants)) return grants ?? `${at}: a service is its module or {module, modules}`
      services.push({ name, module, modules: grants[0]!.modules })
    }
    return services
  }

  static readonly UNVERSIONED = `no acde.apiLevel: a package built before contract levels; rebuild it with the current acde (level ${API_LEVEL})`

  static supports(level: number): boolean {
    return level >= MIN_API_LEVEL && level <= API_LEVEL
  }

  static levelRefusal(raw: unknown): string | null {
    const level = Manifest.apiLevel(raw)
    if (level === null) return Manifest.UNVERSIONED
    return typeof level === 'string' ? level : Manifest.refusal(level)
  }

  static refusal(level: number): string | null {
    if (Manifest.supports(level)) return null
    const runtime = MIN_API_LEVEL === API_LEVEL ? `is level ${API_LEVEL}` : `supports levels ${MIN_API_LEVEL}–${API_LEVEL}`
    return `needs level ${level}, runtime ${runtime}`
  }

  static heapMb(value: unknown, fallback: number): number {
    const mb = Number(value)
    return Number.isFinite(mb) && mb >= Manifest.MIN_HEAP_MB ? mb : fallback
  }

  static idTooLong(id: string): string | null {
    const bytes = new globalThis.TextEncoder().encode(id).length
    if (bytes <= Manifest.MAX_ID_BYTES) return null
    return `the id is ${bytes} bytes, over the limit of ${Manifest.MAX_ID_BYTES}: the app's Unix sockets live under `
      + 'ACDE_APP_SOCKETS, a path that ends in the id, and a socket path holds at most 107 bytes'
  }

  static app(raw: unknown): AppManifest | string {
    const incomplete = 'an app needs id, label, icon and entry'
    if (typeof raw !== 'object' || raw === null) return incomplete
    const field = (key: string) => (raw as Record<string, unknown>)[key]
    const text = (key: string) => (typeof field(key) === 'string' && field(key) ? (field(key) as string) : null)
    const id = text('id'),
      label = text('label'),
      icon = text('icon'),
      entry = text('entry')
    if (!id || !label || !icon || !entry || !/^[\w-]+$/.test(id) || !entry.startsWith('/')) return incomplete
    const long = Manifest.idTooLong(id)
    if (long) return `app ${id}: ${long}`
    const backend = Manifest.#backend(field('backend'), id)
    if (typeof backend === 'string') return `app ${id}: ${backend}`
    if (entry.endsWith('/') && !backend)
      return `app ${id}: an entry ending in / is a page the backend renders: it needs a backend`
    const fallback = Manifest.fallback(field('fallback'))
    if (fallback === undefined) return `app ${id}: fallback is the path of an HTML file in the assets, such as /app/${id}/index.html`
    if (fallback && entry.endsWith('/')) return `app ${id}: fallback is for an HTML entry; the backend renders every page of this app`
    const capabilities =
      typeof field('capabilities') === 'object' && field('capabilities') !== null
        ? (field('capabilities') as Capabilities)
        : {}
    const types = field('mimeTypes')
    if (
      types !== undefined &&
      (!Array.isArray(types) || types.some((t) => typeof t !== 'string' || !Manifest.#MIME.test(t)))
    )
      return `app ${id}: mimeTypes must be MIME types (type/subtype, or type/* for all of a type)`
    const mimeTypes = (types as string[] | undefined) ?? []
    const schemes = Manifest.#schemes(field('schemes'))
    if (typeof schemes === 'string') return `app ${id}: ${schemes}`
    const requests = Manifest.#requests(field('requests'))
    if (typeof requests === 'string') return `app ${id}: ${requests}`
    const size = Manifest.#size(field('size'))
    if (size === undefined) return `app ${id}: size must be [width, height] in whole logical pixels`
    const windowField = field('window') as { material?: unknown; preload?: unknown; hidden?: unknown; world?: unknown } | undefined
    const material = Manifest.material(windowField?.material)
    if (typeof material === 'string') return `app ${id}: window.material ${material}`
    const preload = Manifest.preload(windowField?.preload)
    if (preload === undefined) return `app ${id}: window.preload is the path of a JavaScript module in the assets, such as /app/${id}/preload.js`
    const hidden = windowField?.hidden
    if (hidden !== undefined && typeof hidden !== 'boolean') return `app ${id}: window.hidden is true or false`
    const world = windowField?.world ?? 'main'
    if (world !== 'main' && world !== 'isolated') return `app ${id}: window.world is 'main' (the default) or 'isolated'`
    const services = Manifest.#services(field('services'))
    if (typeof services === 'string') return `app ${id}: ${services}`
    const optional = Manifest.#optional(field('optional'), capabilities)
    if (typeof optional === 'string') return `app ${id}: ${optional}`
    const frame = Manifest.frame(field('frame'))
    if (frame === null) return `app ${id}: frame is true, false or 'overlay'`
    const lifecycle = Manifest.lifecycle(field('lifecycle'))
    if (typeof lifecycle === 'string') return `app ${id}: ${lifecycle}`
    const actions = appActions(field('actions'))
    if (typeof actions === 'string') return `app ${id}: ${actions}`
    return {
      id,
      label,
      icon,
      entry,
      fallback,
      capabilities,
      heapMb: Manifest.heapMb(field('heapMb'), Manifest.HEAP_MB),
      multiple: field('multiple') === true,
      frame,
      mimeTypes,
      schemes,
      requests,
      backend,
      size,
      optional,
      services,
      window: { material, ...(preload && { preload }), ...(hidden === true && { hidden }), ...(preload && world === 'isolated' && { world }) },
      lifecycle,
      actions,
    }
  }

  static frame(raw: unknown): AppFrame | null {
    if (raw === undefined) return true
    return typeof raw === 'boolean' || raw === 'overlay' ? raw : null
  }

  static lifecycle(raw: unknown): Required<AppLifecycle> | string {
    if (raw === undefined) return { suspendable: false, endsAnytime: false }
    if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return 'lifecycle is {suspendable?, endsAnytime?}'
    const { suspendable = false, endsAnytime = false } = raw as { suspendable?: unknown; endsAnytime?: unknown }
    if (typeof suspendable !== 'boolean') return 'lifecycle.suspendable is true or false'
    if (typeof endsAnytime !== 'boolean') return 'lifecycle.endsAnytime is true or false'
    return { suspendable, endsAnytime }
  }

  // biome-ignore lint/complexity/noExcessiveCognitiveComplexity: moved unchanged from @acde/api's validate.ts
  static importRule(name: string, app: AppManifest | null, origin: { readonly system: boolean }): ImportRule {
    const allowed: ImportRule = { allowed: true, missing: null, reason: null, unverified: null }
    if (!app) return allowed
    const caps = app.capabilities
    const declared = `the capabilities of ${app.label}`
    const refuse = (missing: string | null, reason: string): ImportRule => ({ allowed: false, missing, reason, unverified: null })
    if (Manifest.#SHELL.has(name)) {
      if (!origin.system) {
        const why = `only the desktop, its services and system apps may import it, and ${app.label} is not a system app`
        return refuse(null, `acde:${name} is a shell module: ${why}`)
      }
      return caps[name] ? allowed : refuse(name, `acde:${name} is a shell module: declare "${name}" in ${declared}`)
    }
    if (name === 'launch') return caps.launch || caps.slots ? allowed : refuse('launch', `acde:launch needs "launch" or "slots" in ${declared}`)
    if (name === 'openPath' || name === 'handlers') return caps.openFiles ? allowed : refuse('openFiles', `acde:${name} needs "openFiles" in ${declared}`)
    if ((CAPABILITY_MODULES as readonly string[]).includes(name)) return caps[name] ? allowed : refuse(name, `acde:${name} needs "${name}" in ${declared}`)
    if ((APP_MODULES as readonly string[]).includes(name) || name === 'capabilities') return allowed
    if (app.services.includes(name)) return allowed
    if (app.services.length > 0) {
      const listed = app.services.map((service) => JSON.stringify(service)).join(', ')
      const one = app.services.length === 1 ? 'the service' : 'one of the services'
      return { ...allowed, unverified: `acde:${name} resolves only if ${one} ${app.label} lists (${listed}) provides the "${name}" namespace` }
    }
    return refuse(null, `acde:${name} is not a system module; if a desktop service provides it, list that service's name in the services of ${app.label}`)
  }

  static reserved(name: string): string | null {
    return RESERVED_NAMES.has(name) ? `service ${JSON.stringify(name)} has the name of a system module (acde:${name}); system module names are reserved` : null
  }

  // biome-ignore lint/complexity/noExcessiveCognitiveComplexity: moved unchanged from @acde/api's validate.ts
  static check(
    manifest: PackageManifest,
    isDir: (path: string) => boolean,
    resolve: (url: string) => boolean,
    isFile?: (path: string) => boolean,
  ): Findings {
    const findings: Findings = { errors: [], warnings: [] }
    const { errors, warnings } = findings
    const apps = manifest.apps ?? []
    const level = Manifest.apiLevel(manifest.apiLevel)
    if (level === null) errors.push(Manifest.UNVERSIONED)
    else if (typeof level === 'string') errors.push(level)
    else if (Manifest.refusal(level)) errors.push(`acde.apiLevel ${level}: ${Manifest.refusal(level)}`)
    if (apps.length === 0 && (manifest.desktops ?? []).length === 0) errors.push('acde.apps is empty: no app')
    for (const [prefix, dirs] of Object.entries(manifest.assets ?? {})) {
      if (!prefix.startsWith('/') || !prefix.endsWith('/'))
        errors.push(`assets ${JSON.stringify(prefix)}: a prefix is /…/`)
      for (const dir of dirs.filter((d) => !isDir(d)))
        errors.push(`assets ${JSON.stringify(prefix)}: no directory ${JSON.stringify(dir)}`)
    }
    const services = new Set((manifest.services ?? []).map((service) => service.name))
    for (const name of services) {
      const reserved = Manifest.reserved(name)
      if (reserved) errors.push(reserved)
    }
    for (const desktop of manifest.desktops ?? []) {
      const at = `desktop ${JSON.stringify(desktop?.id)}`
      if (desktop && typeof desktop === 'object' && 'frame' in desktop) errors.push(`${at}: frame is not a desktop field (only apps have a frame)`)
      for (const field of ['entry', 'lock'] as const) {
        const path: unknown = desktop?.[field]
        if (field === 'lock' && path === undefined) continue
        const example = `desktop/${field === 'lock' ? 'lock' : 'index'}.html`
        if (!Manifest.packagePath(path)) errors.push(`${at}: ${field} must be a path inside the package, such as ${example}`)
        else if (isFile && !isFile(path)) errors.push(`${at}: no ${field} ${path}`)
      }
      const icon: unknown = desktop?.icon
      if (icon !== undefined && !Manifest.desktopIcon(icon)) errors.push(`${at}: icon must be a .svg or .png inside the package, such as desktop/icon.svg`)
      else if (icon !== undefined && isFile && !isFile(icon as string)) errors.push(`${at}: no icon ${icon}`)
      const backend = Manifest.desktopBackend(desktop?.backend)
      if (typeof backend === 'string') errors.push(`${at}: ${backend}`)
      else if (backend?.program && isFile && !isFile(backend.program.entry)) errors.push(`${at}: no backend.program.entry ${backend.program.entry}`)
      const grants = Manifest.desktopServices(desktop?.services)
      if (typeof grants === 'string') errors.push(`${at}: ${grants}`)
      for (const grant of Array.isArray(grants) ? grants : []) {
        if (!services.has(grant.name)) warnings.push(`${at}: no service ${JSON.stringify(grant.name)} in acde.services`)
        if (grant.backend !== undefined && desktop?.backend === undefined)
          warnings.push(`${at}: service ${JSON.stringify(grant.name)} has a backend role, but the desktop has no backend`)
      }
    }
    const system =
      (manifest.desktops ?? []).length > 0 ||
      (apps.length > 0 && apps.every((raw) => SYSTEM_APPS.includes(String((raw as { id?: unknown }).id))))
    const shellFindings = errors
    const seen = new Set<string>()
    for (const raw of apps) {
      const app = Manifest.app(raw)
      if (typeof app === 'string') {
        errors.push(app)
        continue
      }
      const at = `app ${JSON.stringify(app.id)}`
      if (seen.has(app.id)) errors.push(`${at}: twice`)
      seen.add(app.id)
      if (!app.entry.endsWith('/') && !resolve(app.entry))
        errors.push(`${at}: entry ${JSON.stringify(app.entry)} is in no assets directory`)
      if (app.fallback && !resolve(app.fallback))
        errors.push(`${at}: fallback ${JSON.stringify(app.fallback)} is in no assets directory`)
      if (app.window?.preload && !resolve(app.window.preload))
        errors.push(`${at}: window.preload ${JSON.stringify(app.window.preload)} is in no assets directory`)
      if (app.backend && !resolve(app.backend.entry))
        errors.push(`${at}: backend.entry ${JSON.stringify(app.backend.entry)} is in no assets directory`)
      if (Manifest.iconImage(app.icon)) {
        if (!resolve(app.icon)) errors.push(`${at}: icon ${JSON.stringify(app.icon)} is in no assets directory`)
      } else if (Object.hasOwn(LEGACY_ICONS, app.icon)) {
        warnings.push(
          `${at}: icon ${JSON.stringify(app.icon)} is an old Dopame icon name, taken for this version only: ` +
            `write the freedesktop name ${JSON.stringify(LEGACY_ICONS[app.icon])}`,
        )
      } else if (!Manifest.iconName(app.icon)) {
        warnings.push(
          `${at}: icon ${JSON.stringify(app.icon)} is neither a freedesktop icon name (lower case, like accessories-calculator) ` +
            `nor an image (.svg or .png) under the assets, such as /app/${app.id}/icon.svg`,
        )
      }
      if (raw.heapMb !== undefined && Manifest.heapMb(raw.heapMb, 0) === 0)
        warnings.push(`${at}: heapMb below ${Manifest.MIN_HEAP_MB} is ignored (${Manifest.HEAP_MB} then)`)
      if (!system) {
        for (const name of Manifest.shellModules(app.capabilities))
          shellFindings.push(`${at}: acde:${name} is a shell module: only system apps (of a desktop package, or the community store) may declare it`)
      }
      for (const finding of Manifest.#roots(app.capabilities.fs)) shellFindings.push(`${at}: ${finding}`)
      const fs = app.capabilities.fs
      if (typeof fs === 'object' && fs !== null && fs.paths === true && !app.backend)
        errors.push(`${at}: fs.paths gives the app host file paths; only an app with a backend (which reads any file already) may declare it`)
      for (const finding of Manifest.#processes(app.capabilities.processes)) shellFindings.push(`${at}: ${finding}`)
      for (const name of Object.keys(app.capabilities).filter((k) => !Manifest.CAPABILITIES.has(k))) {
        if (services.has(name)) errors.push(`${at}: capability ${JSON.stringify(name)} is a desktop service: list it under services`)
        else shellFindings.push(`${at}: capability ${JSON.stringify(name)} is not a system capability; list desktop services under services`)
      }
    }
    return findings
  }

  static readonly SYSTEM_REQUESTS: readonly string[] = ['open-file', 'open-link']

  static #requests(raw: unknown): string[] | string {
    if (raw === undefined || raw === null) return []
    const valid = (s: unknown) => typeof s === 'string' && /^[a-z][a-z0-9-]*$/.test(s) && !Manifest.SYSTEM_REQUESTS.includes(s)
    const system = Manifest.SYSTEM_REQUESTS.join(' and ')
    if (!Array.isArray(raw) || !raw.every(valid)) return `requests lists private request kinds (lower-case words such as task); ${system} are system requests`
    return [...(raw as string[])]
  }

  static #schemes(raw: unknown): string[] | string {
    if (raw === undefined || raw === null) return []
    const valid = (s: unknown) => typeof s === 'string' && /^[a-z][a-z0-9+.-]*$/.test(s) && s !== 'file'
    if (!Array.isArray(raw) || !raw.every(valid)) return 'schemes lists lower-case URL schemes without the colon (https, mailto); file is not one'
    return [...(raw as string[])]
  }

  static desktopIcon(raw: unknown): raw is string {
    return Manifest.packagePath(raw) && /\.(svg|png)$/i.test(raw)
  }

  static packagePath(raw: unknown): raw is string {
    if (typeof raw !== 'string' || !raw || raw.startsWith('/') || raw.includes('\\') || raw.includes('\0')) return false
    return raw.split('/').every((part) => part !== '..')
  }

  static #services(raw: unknown): string[] | string {
    if (raw === undefined || raw === null) return []
    if (!Array.isArray(raw) || raw.some((name) => typeof name !== 'string' || !name)) return 'services lists desktop service names'
    for (const name of raw as string[]) {
      const reserved = Manifest.reserved(name)
      if (reserved) return reserved
    }
    return [...(raw as string[])]
  }

  static #optional(raw: unknown, capabilities: Capabilities): string[] | string {
    if (raw === undefined || raw === null) return []
    if (!Array.isArray(raw) || raw.some((name) => typeof name !== 'string' || !name)) return 'optional lists capability names'
    const missing = (raw as string[]).find((name) => !capabilities[name])
    if (missing) return `optional ${JSON.stringify(missing)} is not in capabilities (optional lists declared capabilities that the app can run without)`
    return [...(raw as string[])]
  }

  static readonly #MATERIAL_NAME = /^[a-z0-9._-]{1,64}$/

  static material(raw: unknown): WindowMaterial | null | string {
    if (raw === undefined || raw === null) return null
    const given = typeof raw === 'string' ? { name: raw } : raw
    if (typeof given !== 'object' || Array.isArray(given)) return 'is a material name or {name, role?, group?, spacing?, overrides?, region?}'
    const { name, role, group, spacing, overrides, region } = given as Record<string, unknown>
    if (typeof name !== 'string' || !Manifest.#MATERIAL_NAME.test(name)) return 'name is [a-z0-9._-], at most 64 bytes (glass, blur, none)'
    if (role !== undefined && role !== 'regular' && role !== 'clear') return 'role is regular or clear'
    if (group !== undefined && (typeof group !== 'string' || !Manifest.#MATERIAL_NAME.test(group))) return 'group is [a-z0-9._-], at most 64 bytes'
    if (spacing !== undefined && !(typeof spacing === 'number' && spacing >= 0 && spacing <= 256)) return 'spacing is 0 to 256 logical pixels'
    const texts = typeof overrides === 'object' && overrides !== null && Object.values(overrides).every((v) => typeof v === 'string')
    if (overrides !== undefined && !texts) return 'overrides maps parameter names to CSS strings'
    if (region !== undefined && region !== 'window' && region !== 'titlebar') return 'region is window or titlebar'
    return given as WindowMaterial
  }

  static fallback(raw: unknown): string | null | undefined {
    if (raw === undefined || raw === null) return null
    if (typeof raw !== 'string' || !raw.startsWith('/') || !/\.html?$/i.test(raw) || /[?#\\\0]/.test(raw)) return undefined
    return raw.split('/').every((part) => part !== '..' && part !== '.') ? raw : undefined
  }

  static preload(raw: unknown): string | null | undefined {
    if (raw === undefined || raw === null) return null
    if (typeof raw !== 'string' || !raw.startsWith('/') || raw.endsWith('/') || !/\.m?js$/.test(raw)) return undefined
    return raw.split('/').every((part) => part !== '..' && part !== '.') && !raw.includes('\\') && !raw.includes('\0') ? raw : undefined
  }

  static #size(raw: unknown): readonly [number, number] | null | undefined {
    if (raw === undefined || raw === null) return null
    return Array.isArray(raw) && raw.length === 2 && raw.every((n) => Number.isInteger(n) && n > 0)
      ? [raw[0], raw[1]]
      : undefined
  }

  static #backend(raw: unknown, id: string): Required<AppBackend> | null | string {
    if (raw === undefined || raw === null) return null
    if (typeof raw !== 'object' || Array.isArray(raw)) return 'backend must be an object {entry, port?, lifetime?, env?}'
    const unknown = Object.keys(raw).find((key) => !['entry', 'port', 'lifetime', 'env'].includes(key))
    if (unknown !== undefined) return `backend: unknown field ${JSON.stringify(unknown)}`
    const { entry, port = 3000, lifetime = 'window', env = {} } = raw as {
      entry?: unknown
      port?: unknown
      lifetime?: unknown
      env?: unknown
    }
    if (
      typeof entry !== 'string' ||
      !entry.startsWith(`/app/${id}/backend/`) ||
      entry.split('/').some((part) => part === '.' || part === '..') ||
      /[%\\]/.test(entry) ||
      /[\s\0?#]/.test(entry) ||
      !/\.m?js$/.test(entry)
    )
      return 'backend.entry must be a same-origin URL of a .js module under the assets (/app/<id>/backend/server.js)'
    if (typeof port !== 'number' || !Number.isInteger(port) || port < 0 || port > 65535)
      return 'backend.port must be a port number (0 to 65535)'
    if (lifetime !== 'window' && lifetime !== 'app' && lifetime !== 'self') return "backend.lifetime is 'window' (the default), 'app' or 'self'"
    const variables = Manifest.#backendEnv(env)
    if (typeof variables === 'string') return variables
    return { entry, port, lifetime, env: variables }
  }

  /** Variables the app's backend starts with, on top of the launcher's own (which they cannot replace). A value may
   * say `${ACDE_APP_DATA}`, the app's data folder, which only the launcher knows. */
  /** Whether `name` is a variable an app's backend.env cannot set (the launcher checks it again when it starts a backend) */
  static reservedBackendEnv(name: string): boolean {
    return BACKEND_ENV_RESERVED_PREFIX.test(name) || BACKEND_ENV_RESERVED.has(name.toUpperCase())
  }

  static #backendEnv(raw: unknown): Readonly<Record<string, string>> | string {
    if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return 'backend.env must be an object of variable names to strings'
    const out: Record<string, string> = {}
    for (const [name, value] of Object.entries(raw)) {
      if (!/^[A-Za-z_][A-Za-z0-9_]{0,127}$/.test(name)) return `backend.env: ${JSON.stringify(name)} is not a variable name`
      if (Manifest.reservedBackendEnv(name))
        return `backend.env: ${name} is not an app's to set (ACDE_*, LD_*, DYLD_*, NODE_*, BUN_*, ${[...BACKEND_ENV_RESERVED].join(', ')})`
      if (typeof value !== 'string' || value.length > 4096 || value.includes('\0')) return `backend.env.${name} must be a string of at most 4096 characters, without NUL`
      const unknown = /\$\{(?!ACDE_APP_DATA\})[^}]*\}?/.exec(value)
      if (unknown) return `backend.env.${name}: ${unknown[0]} is not known; \${ACDE_APP_DATA} is the one variable a value can name`
      out[name] = value
    }
    return out
  }
}
