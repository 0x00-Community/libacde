import type { AppManifest } from '@acde/api/manifest'
import type { ShellEvent } from '../app/events'
import { appIconFile } from '../app/app'
import { openedCall, openedGone, type OpenedWindow } from '../app/opened'
import { ownWindowPath, pagePath, placingOf, UNPLACED, WindowPlaces, type Placing } from '../app/placing'
import type { AppearancePortal } from '../app/appearance'
import { SharedBackend } from '../backend/backend'
import { BackendCallsHost, hostChoose, hostMessageBox } from '../backend/calls'
import type { LaunchArgs } from '../args'
import type { NativeDevTools } from '../dev/devtools'
import { windowGrant, type Session } from '../manager/manager'
import type { GrantOptions, LauncherShell } from '../shell'
import { SessionAppearance } from '../local/appearance'
import { SessionDevTools } from '../local/dev/devtools'
import { gatherPages, gatherWebs } from '../local/dev/gather'
import { mayOpen } from '../local/grants'
import { ShellHub, type ShellView } from '../local/hub'
import { badRequest, forbidden, notFound, refusal } from '../local/link'
import type { Seat, SeatedLauncher, SessionWindows } from '../local/session'
import { onceSignal, process } from '../../../page/src/sys/process'

export interface SingleHost {
  readonly shell: LauncherShell
  readonly devtools?: NativeDevTools
  readonly nativeAppearance?: AppearancePortal
  session(): Session
  launcher(session: Session, seat: Seat): SeatedLauncher
}

interface Opened extends OpenedWindow {
  readonly id: number
  readonly peer: { readonly id: number }
  readonly app: { readonly app: AppManifest }
  readonly view: ShellView
  readonly launcher: SeatedLauncher
  readonly instance: number
  readonly opener: number | null
  readonly web: string
  window: number
  ran: Promise<void>
}

const WEB_SCHEMES: ReadonlySet<string> = new Set(['http', 'https'])

export class SingleSession {
  readonly hub: ShellHub
  readonly #windows: Opened[] = []
  readonly #places = new WindowPlaces()
  readonly #devtools: SessionDevTools
  readonly #appearance: SessionAppearance
  readonly #backend: BackendCallsHost
  #main: Opened | null = null
  #next = 0
  #instance = 0
  #ended: ((code: number) => void) | null = null
  #ending = false
  readonly #refs = new Map<number, string>()
  #nextRef = 1
  readonly windows: SessionWindows = {
    web: (window) => this.#ownerOf(window)?.launcher.page().rpc ?? null,
    record: (window) => {
      const owner = this.#ownerOf(window)
      return owner ? owner.launcher.page().record : null
    },
    close: (window) => this.#ownerOf(window)?.launcher.close(false) ?? Promise.resolve(this.host.shell.close(window)),
    records: () => this.#windows.map((w) => w.launcher.page().window),
    ref: (window) => {
      let ref = this.#refs.get(window)
      if (!ref) this.#refs.set(window, (ref = `w${this.#nextRef++}`))
      return ref
    },
  }

  constructor(readonly host: SingleHost) {
    this.#devtools = new SessionDevTools(host.devtools)
    this.#appearance = new SessionAppearance(null, host.nativeAppearance, (line) => void process.stderr.write(`acdev: ${line}\n`))
    this.#backend = new BackendCallsHost({
      app: () => this.#main?.app.app,
      choose: hostChoose,
      messageBox: hostMessageBox,
      open: ({ request, options }) => {
        const main = this.#main
        if (!main) throw refusal(503, 'unavailable', 'open: the app has no window yet')
        return this.#open(main, [main.app.app.id, request, { ...options, newWindow: true }])
      },
      ended: () => this.end(0),
    })
    this.hub = new ShellHub(host.shell, (event, owner) => this.#route(event, owner), {
      ask: (window) => this.#close(window, false),
      force: (window) => this.#close(window, true),
    })
  }

  async run(): Promise<number> {
    const done = new Promise<number>((resolve) => {
      this.#ended = resolve
    })
    this.#start(this.host.session(), UNPLACED, null)
    const code = await done
    await this.#shutdown()
    return code
  }

  end(code: number): void {
    const ended = this.#ended
    this.#ended = null
    ended?.(code)
  }

  async #shutdown(): Promise<void> {
    this.#ending = true
    const all = [...this.#windows]
    await Promise.allSettled(all.map((w) => w.launcher.close(true)))
    await Promise.allSettled(all.map((w) => w.ran))
    await SharedBackend.stopAll()
  }

  #start(given: Session, placing: Placing, opener: number | null): Opened {
    const found = given.found!
    const main = this.#main === null
    const id = ++this.#next
    const instance = ++this.#instance
    const view = this.hub.view()
    const sized: GrantOptions = main
      ? { window: 1, mode: 'fullscreen', host: true, ...windowGrant(undefined, found.app.size) }
      : {
        mode: 'free',
        ...windowGrant(undefined, placing.size ?? found.app.size),
        ...(placing.parent !== null && { parent: placing.parent, modal: placing.modal }),
        ...((placing.hidden ?? found.app.window.hidden) === true && { hidden: true }),
      }
    let record: Opened | null = null
    const seat: Seat = {
      shell: view.shell,
      devtools: this.#devtools.for(id),
      windows: this.windows,
      appearance: this.#appearance.portalFor(id),
      backend: this.#backend,
      mode: 'standalone',
      opens: (service, method, args) => this.#opens(record!, service, method, args),
      grant: () => {
        this.hub.flush()
        const place = record ? this.#places.rect(record.window) : undefined
        return place && placing.parent === null && !main ? { ...sized, rect: [...place] } : sized
      },
      fresh: () => {
        const now = this.host.session()
        return now.found && now.grants ? { found: now.found, grants: now.grants, tier: null } : null
      },
    }
    const session: Session = { ...given, instance, ...(placing.path !== undefined && { path: placing.path }) }
    const launcher = this.host.launcher(session, seat)
    record = { id, peer: { id }, app: { app: found.app }, view, launcher, instance, opener, web: `${found.app.id}#${instance}`, window: 0, ran: Promise.resolve() }
    this.#windows.push(record)
    if (main) this.#main = record
    try {
      launcher.start()
    } catch (error) {
      this.#gone(record)
      if (main) throw error
      throw refusal(503, 'unavailable', `${found.app.id}: ${(error as Error).message}`)
    }
    record.window = [...view.windows][0] ?? 0
    const opened = record
    record.ran = launcher.run().then(
      (code) => (main ? this.end(code) : this.#gone(opened)),
      (error: Error) => {
        process.stderr.write(`acdev: ${opened.web}: ${error.message}\n`)
        if (main) this.end(1)
        else this.#gone(opened)
      },
    )
    return record
  }

  #gone(record: Opened): void {
    const at = this.#windows.indexOf(record)
    if (at < 0) return
    this.#windows.splice(at, 1)
    record.view.releaseAll()
    this.#places.forget(record.window)
    this.#appearance.forget(record.id)
    this.#devtools.forget(record.id)
    if (!this.#ending) openedGone(record, this.#windows.find((w) => w.id === record.opener) ?? null)
  }

  #ownerOf(window: number): Opened | null {
    return this.#windows.find((w) => w.window === window || w.view.windows.has(window)) ?? null
  }

  #close(window: number, force: boolean): boolean {
    const owner = this.#ownerOf(window)
    if (!owner) return false
    void owner.launcher.close(force)
    return true
  }

  #route(event: ShellEvent, owner: ShellView | null): void {
    if (this.#places.take(event, this.host.shell)) return
    switch (event.type) {
      case 'devrequest':
        return void this.#devRequest(String(event['key'] ?? ''))
      case 'devreload':
      case 'devbuild':
        for (const record of [...this.#windows]) record.view.push(event)
        return
    }
    ;(owner ?? this.#main?.view)?.push(event)
  }

  #byWeb(name: unknown): Opened | null {
    if (name === undefined || name === null || name === '') return this.#main
    const wanted = String(name)
    return this.#windows.find((w) => w.web === wanted) ?? (this.#main?.app.app.id === wanted ? this.#main : null)
  }

  #focused(): Opened | null {
    const row = this.host.shell.windows().find((r) => r.focus)
    const window = row ? (row.window ?? row.id) : null
    return (window === null ? null : this.#ownerOf(window)) ?? this.#main
  }

  async #devRequest(line: string): Promise<void> {
    let id: number | null = null
    let request: Record<string, unknown>
    try {
      request = JSON.parse(line) as Record<string, unknown>
      id = typeof request['id'] === 'number' ? request['id'] : null
    } catch {
      return
    }
    const respond = (ok: boolean, payload: string) => {
      if (id !== null) this.host.shell.devRespond?.(id, ok, payload)
    }
    const op = String(request['op'] ?? '')
    try {
      if (op === 'webs') return respond(true, JSON.stringify(await gatherWebs(this.#windows)))
      if ((op === 'console' || op === 'network') && request['pages'] === true) return respond(true, JSON.stringify(await gatherPages(this.#windows, request)))
      const target = op === 'snapshot' && request['web'] === undefined ? this.#focused() : this.#byWeb(request['web'])
      if (!target) throw notFound(`no web ${String(request['web'])} (webs: ${this.#windows.map((w) => w.web).join(', ')}; a web name or the app id)`)
      target.view.push({ type: 'devrequest', key: line })
    } catch (error) {
      respond(false, (error as Error).message)
    }
  }

  #opens(caller: Opened, service: string, method: string, args: readonly unknown[]): unknown {
    switch (`${service}.${method}`) {
      case 'window.openUrl':
        return this.#openLink(String(args[0] ?? ''))
      case 'window.open':
        return this.#openWindow(caller, args)
      case 'window.opened':
        return openedCall({ find: (window) => this.#windows.find((w) => w.window === window) ?? null, focus: (window) => this.host.shell.focus(window) }, caller.id, args)
      case 'apps.open':
        mayOpen(caller.app.app, args)
        return this.#open(caller, args)
    }
    throw refusal(501, 'unsupported', `acdev: ${service}.${method} is not supported in this session`)
  }

  #openWindow(caller: Opened, args: readonly unknown[]): unknown {
    const app = caller.app.app
    const path = ownWindowPath(app, args[0])
    if (!app.multiple) throw refusal(409, 'not_multiple', `window.open: ${app.id} is not "multiple" in its manifest, so it has one window`)
    const opened = this.#start(this.host.session(), { ...UNPLACED, path }, caller.id)
    return { window: opened.window }
  }

  #open(caller: Opened, args: readonly unknown[]): unknown {
    const own = caller.app.app.id
    const [target, rawRequest] = typeof args[0] === 'string' ? [args[0], args[1]] : [null, args[0]]
    const request = rawRequest && typeof rawRequest === 'object' ? { ...(rawRequest as Record<string, unknown>) } : null
    const options = (typeof args[0] === 'string' ? args[2] : args[1]) as Record<string, unknown> | undefined
    if (options?.['root'] !== undefined && options['root'] !== null) throw forbidden('only the desktop lends an app a folder (options.root)')
    const kind = request?.['kind']
    if (target === null) {
      if (kind === 'open-link') return this.#openLink(String(request!['url'] ?? ''))
      if (kind === 'open-file') throw refusal(501, 'unsupported', 'apps.open: a single-app session (acdev dev --app) opens no files by type; run a desktop session (acdev dev --desktop)')
      throw badRequest('apps.open needs an app id or a system request')
    }
    if (target !== own) {
      throw refusal(501, 'unsupported', `apps.open: a single-app session (acdev dev --app) runs only ${own}; open ${target} in a desktop session (acdev dev --desktop)`)
    }
    const app = caller.app.app
    if (request && kind !== 'open-link' && kind !== 'open-file') {
      if (typeof kind !== 'string') throw refusal(400, 'untyped_request', `a request to ${target} needs a kind`)
      if (!app.requests.includes(kind)) throw refusal(409, 'not_accepted', `${target} does not accept ${kind} requests (its manifest's requests)`)
    }
    const placing = placingOf({ desktop: false, app: own }, options, target, (window) => (this.#ownerOf(window) ? own : undefined))
    const path = pagePath({ desktop: false, app: own }, app, options?.['path'])
    const running = options?.['newWindow'] === true && app.multiple ? null : this.#main
    if (running) {
      if (request) running.launcher.deliver(request)
      this.host.shell.focus(running.window)
      return { kind: 'acde', id: own, app: own, window: running.window, pid: process.pid, instance: running.instance, running: true }
    }
    const opened = this.#start({ ...this.host.session(), request }, { ...placing, ...(path !== null && { path }) }, null)
    return { kind: 'acde', id: own, app: own, window: opened.window, pid: process.pid, instance: opened.instance }
  }

  async #openLink(url: string): Promise<unknown> {
    const colon = url.indexOf(':')
    if (colon <= 0) throw badRequest(`${url} is not a URL`)
    const scheme = url.slice(0, colon).toLowerCase()
    if (!WEB_SCHEMES.has(scheme) || !this.host.shell.openDefault) throw refusal(404, 'no_app', `no app opens ${scheme}: links (${url})`)
    let href: string
    try {
      href = new globalThis.URL(url).href
    } catch {
      throw badRequest(`${url} is not a URL`)
    }
    await this.host.shell.openDefault(href)
    return { kind: 'native', id: null, window: 0, pid: 0 }
  }
}

export interface SingleAppParts {
  shell(title: string, icon: string | null): LauncherShell
  readonly devtools?: NativeDevTools
  readonly nativeAppearance?: AppearancePortal
  launcher(session: Session, seat: Seat): SeatedLauncher
  readonly signals: readonly ('SIGTERM' | 'SIGINT' | 'SIGHUP')[]
}

export async function singleApp(args: LaunchArgs, parts: SingleAppParts, session: () => Session): Promise<number> {
  const first = session()
  const shell = parts.shell(first.label, first.found ? appIconFile(first.found) : null)
  let given: Session | null = first
  const single = new SingleSession({
    shell,
    ...(parts.devtools && { devtools: parts.devtools }),
    ...(parts.nativeAppearance && { nativeAppearance: parts.nativeAppearance }),
    session: () => {
      const now = given ?? session()
      given = null
      return now
    },
    launcher: parts.launcher,
  })
  for (const signal of parts.signals) onceSignal(signal, () => single.end(0))
  if (args.seconds !== null) setTimeout(() => single.end(0), args.seconds * 1000)
  if (args.shot) {
    const file = args.shot
    setTimeout(() => {
      shell.screenshot(file).then(
        ({ width, height }) => process.stderr.write(`acdev: screenshot ${width}x${height} -> ${file}\n`),
        (error: Error) => process.stderr.write(`acdev: screenshot: ${error.message}\n`),
      )
    }, args.shotAfterMs)
  }
  return single.run()
}
