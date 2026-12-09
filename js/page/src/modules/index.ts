import { BluetoothModule, type BluetoothNatives } from '../bluetooth'
import { DevicesModule, type DevicesNatives } from '../devices'
import { FsModule, type FsWatchNatives } from '../fsmodule'
import { HostStrings } from '../language'
import { Level, Log } from '../log'
import type { Notices } from '../notices'
import { OfficePage } from '../office'
import { checkedModule, SystemWatch, type SystemSource } from '../sysmodules'
import { Watched, type WatchFeed, type WatchNatives } from '../watched'

export interface ModuleNatives {
  readonly fs?: Parameters<typeof FsModule.typed>[0]
  readonly terminal?: object
  readonly network?: object
  readonly system?: object
  readonly processes?: object
  readonly bluetooth?: BluetoothNatives
  readonly sound?: WatchNatives
  readonly devices?: DevicesNatives
  readonly power?: WatchNatives
  readonly input?: WatchNatives
  readonly display?: WatchNatives
  readonly office?: object
}

export interface ModuleSetup {
  language(): string | null | undefined
  readonly power: WatchFeed
  readonly roots: Notices
  unlend(root: string): Promise<void>
  choose(options: object): Promise<unknown>
  lentFile(handle: unknown): string | null
}

type Modules = Record<string, unknown>

function fsModule(natives: NonNullable<ModuleNatives['fs']>, setup: ModuleSetup): object {
  const typed = FsModule.typed(natives)
  const roots = (handler: unknown) => {
    if (typeof handler !== 'function') throw new TypeError('acde:fs on: the handler is not a function')
    return setup.roots.on('roots', handler as (detail: unknown) => void)
  }
  const on = (type: string, handler: unknown) => {
    if (type !== 'roots') throw new TypeError(`acde:fs has no ${String(type)} event (roots)`)
    return roots(handler)
  }
  const listed = async () => HostStrings.roots(await (typed as unknown as { roots(): Promise<unknown> }).roots(), setup.language())
  const revoke = (root: string) => setup.unlend(String(root))
  const watching = natives as unknown as FsWatchNatives
  const warn = (error: unknown) => Log.write(Level.Warn, 'acde_host', `acde:fs watch: ${(error as Error)?.message ?? String(error)}`)
  const watch = (root: unknown, path: unknown, handler: unknown) => FsModule.watch(watching, root, path, handler, warn)
  const choose = (options: unknown) => setup.choose(options && typeof options === 'object' ? options : {})
  const module: Modules = { ...typed, roots: listed, on, revoke, watch, choose }
  delete module['unwatch']
  return module
}

function systemModule(natives: object): object {
  type Setters = Record<'setHostname' | 'setTimezone' | 'setNtp' | 'setTime' | 'syncNow', (value?: unknown) => Promise<unknown>>
  const system = natives as SystemSource & Setters & Modules & { readonly changes?: boolean }
  const { changes, setHostname: _h, setTimezone: _z, setNtp: _n, setTime: _t, syncNow: _s, ...reads } = system
  const watch = new SystemWatch(system)
  const setters = {
    setHostname: (name: unknown) => watch.after(system.setHostname(name)),
    setTimezone: (zone: unknown) => watch.after(system.setTimezone(zone)),
    setNtp: (on: unknown) => watch.after(system.setNtp(on)),
    setTime: (epochMs: unknown) => watch.after(system.setTime(epochMs)),
    syncNow: () => watch.after(system.syncNow()),
  }
  return { ...reads, ...(changes === true && setters), on: (type: string, handler: unknown) => watch.on(type, handler) }
}

function officeModule(natives: object, setup: ModuleSetup): object {
  const editorPage = async (page: { api: string; config: unknown }, theme: 'light' | 'dark') => OfficePage.write(page, theme)
  const office = natives as { state(...args: unknown[]): Promise<unknown>; openLent(name: string): Promise<unknown> }
  const state = (root?: unknown, ...rest: unknown[]) => {
    if (root === undefined || root === null || typeof root === 'string') return office.state(root, ...rest)
    const name = setup.lentFile(root)
    if (name === null) return Promise.reject(new TypeError('acde:office state: not a file handle this page was given (picked, dropped or handed to it)'))
    return office.openLent(name)
  }
  const labelled = async (...args: Parameters<typeof state>) => {
    const result = (await state(...args)) as { roots?: unknown } | null
    return result && typeof result === 'object' && 'roots' in result ? { ...result, roots: HostStrings.roots(result.roots, setup.language()) } : result
  }
  const { openLent: _openLent, ...exposed } = natives as Modules
  return { ...exposed, state: labelled, editorPage }
}

export function nativeModules(natives: ModuleNatives, setup: ModuleSetup): Modules {
  const modules: Modules = {}
  const checked = (name: string, value: object) => {
    modules[name] = checkedModule(name, value)
  }
  if (natives.fs) modules['fs'] = fsModule(natives.fs, setup)
  if (natives.terminal) modules['terminal'] = { ...natives.terminal }
  if (natives.network) {
    const network = natives.network as WatchNatives & Modules
    checked('network', { ...Watched.module('network', network), watch: network.watch })
  }
  if (natives.system) checked('system', systemModule(natives.system))
  if (natives.processes) checked('processes', natives.processes)
  if (natives.bluetooth) checked('bluetooth', BluetoothModule.wrap(natives.bluetooth))
  if (natives.sound) checked('audio', Watched.module('audio', natives.sound))
  if (natives.devices) checked('devices', DevicesModule.wrap(natives.devices))
  if (natives.power) checked('power', Watched.typed('power', setup.power.feed(natives.power), ['changed', 'prompt', 'critical']))
  if (natives.input) checked('input', Watched.module('input', natives.input))
  if (natives.display) checked('display', Watched.module('display', natives.display))
  if (natives.office) modules['office'] = officeModule(natives.office, setup)
  return modules
}
