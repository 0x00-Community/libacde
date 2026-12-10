import type { InspectAction, InspectArg, InspectMatch, InspectNode, InspectWindow, WindowState } from '@acde/api'
import { Outline, type Line } from './outline'
import { looked, type ActResult, type InspectStep, type Query, type QueryOptions, type Snapshot, type SnapshotOptions } from './answers'
import { chordCodes, keyCode } from '../../../page/src/keys'
import type { PageNode, PagePoint, PageQuery, PageTree } from '../../../page/src/dev/inspect'
import type { Rpc } from '../../../page/src/rpc'
import { Placing } from './inspect/place'
import { Hit, type HitAnswer } from './inspect/hit'
import { playEvent } from './inspect/events'
import { header, menubar, outline } from './inspect/text'
import {
  MODIFIERS,
  type Aliases,
  type Box,
  type InspectHost,
  type InspectInput,
  type MenuGeometry,
  type NativeNode,
  type PlayEvent,
  type Point,
  type ShellWindow,
  type Tree,
} from './inspect/types'

export type { InjectEvent, InspectHost, InspectInput, InspectShell, NativeAccessibility, PlaceChange, PlayEvent, ShellWindow } from './inspect/types'

export class Inspect {
  static readonly LIMIT = 600
  static readonly PAGE_GONE = 'the page went away (it reloaded or loaded another document)'
  static readonly SETTLE_MS = 400
  static readonly QUIET_MS = 200
  static readonly BUSY_MS = 3000
  static readonly OPEN_MS = 5000
  static readonly FIND_LIMIT = 3000
  static readonly DRAG_STEPS = 10
  static readonly GLIDE_STEPS = 8
  static readonly GLIDE_MS = 16
  static readonly GENERIC = new Set([
    ...['generic', 'filler', 'panel', 'section', 'unknown', 'redundant-object', 'split-pane', 'layered-pane'],
    ...['scroll-pane', 'viewport', 'internal-frame', 'root-pane', 'glass-pane', 'option-pane', 'window'],
  ])

  readonly #host: InspectHost

  readonly #refs = new Map<number, string>()
  readonly #native = new Map<number, Aliases>()
  readonly #seen = new Map<string, Line[]>()
  #headers = ''
  #at: { x: number; y: number } | null = null
  #next = 1

  constructor(host: InspectHost) {
    this.#host = host
  }

  readonly api = {
    snapshot: (options?: SnapshotOptions): Promise<Snapshot> => this.snapshot(options ?? {}),
    act: (ref: string, action: InspectAction, arg?: InspectArg, guard?: string | null, token?: string | null): Promise<ActResult> =>
      this.act(String(ref), action, arg ?? null, guard ?? null, token ?? null),
    run: (steps: readonly InspectStep[], guard?: string | null, token?: string | null): Promise<ActResult> =>
      this.run(
        Array.isArray(steps) ? steps.map((s) => ({ ref: String(s?.ref ?? ''), action: s?.action, text: s?.text ?? null })) : [],
        guard ?? null,
        token ?? null,
      ),
    open: (name: string): Promise<ActResult> => this.open(String(name)),
    query: (options: QueryOptions): Promise<Query> => this.query(options),
    input: (window: number, events: readonly InspectInput[]): Promise<ActResult> => this.input(window, events),
  }

  windows(): InspectWindow[] {
    const rows = this.#host.shell.windows()
    const out: InspectWindow[] = []
    for (const row of rows) {
      const id = row.window ?? row.id
      if (id !== 0 && this.#host.panel(id)) continue
      const record = id === 0 ? null : this.#host.record(id)
      if (id !== 0 && !record) continue
      const state = this.#state(row)
      out.push({
        ref: this.#ref(id),
        id,
        kind: id === 0 ? 'desktop' : record!.kind,
        app: record?.app ?? null,
        title: record?.title ?? null,
        mode: row.mode,
        state,
        rect: [row.x, row.y, row.width, row.height],
        z: row.z,
        focus: row.focus,
        hidden: Inspect.#offScreen(row, state),
        pid: row.pid ?? null,
        parent: row.parent ?? null,
        modal: !!row.modal,
        ...(row.stage ? { stage: true } : {}),
        ...(row.topmost ? { topmost: true } : {}),
      })
    }
    return out.sort((a, b) => b.z - a.z)
  }

  #state(row: ShellWindow): WindowState {
    const id = row.window ?? row.id
    return row.state ?? (id === 0 ? undefined : this.#host.record(id)?.state) ?? 'normal'
  }

  static #offScreen(row: ShellWindow, state: WindowState): boolean {
    return !!row.hidden || state === 'minimized'
  }

  static #minimized(window: InspectWindow): string {
    return `${window.ref} is minimized; act restore on it first`
  }

  async snapshot(options: SnapshotOptions): Promise<Snapshot> {
    const windows = this.windows()
    const find = options.find?.trim().toLowerCase() || null
    const limit = find ? Inspect.FIND_LIMIT : Math.max(20, Math.min(Number(options.limit) || Inspect.LIMIT, 3000))
    const parsed = options.ref ? Inspect.#parse(options.ref) : null
    const wanted = parsed ? `w${parsed.window}` : options.window
    const targets = Inspect.#targets(windows, options, wanted, find)
    if (wanted && !targets.length) throw Object.assign(new Error(`no window ${wanted}`), { status: 404 })
    const headers = windows.map((w) => header(w))
    const same = options.diff && this.#headers === headers.join('\n')
    this.#headers = headers.join('\n')
    const trees: Record<string, readonly InspectNode[]> = {}
    const bodies = new Map<string, string[]>()
    for (const window of targets) {
      const { nodes, notes } = await this.#tree(window, parsed?.node ?? null, limit, options.offscreen === true, options.all === true)
      const shown = find ? Inspect.#found(nodes, find) : this.#shown(window, nodes, notes, parsed?.node ?? null, options.diff === true)
      if (!shown) continue
      trees[window.ref] = shown.nodes
      bodies.set(window.ref, shown.lines)
    }
    const lines = outline(windows, headers, bodies, same === true)
    const hint = options.offscreen ? '' : '; elements outside the visible area are left out: scroll, add offscreen, or try another window'
    if (find && !Object.keys(trees).length) lines.push(`(no element contains ${JSON.stringify(options.find!.trim())}${hint})`)
    const unsearched = find ? targets.filter((w) => w.kind !== 'native' && this.#elsewhere(w)).map((w) => w.ref) : []
    if (unsearched.length) lines.push(`(not searched, their pages run in other processes: ${unsearched.join(', ')}; find in each with window set)`)
    return { text: lines.join('\n'), windows, trees }
  }


  static #targets(windows: InspectWindow[], options: SnapshotOptions, wanted: string | undefined, find: string | null): InspectWindow[] {
    if (options.tree === false) return []
    if (wanted) return windows.filter((w) => w.ref === wanted)
    if (options.all || find) return windows.filter((w) => !w.hidden)
    const front = windows.find((w) => w.focus && !w.hidden) ?? windows.find((w) => w.kind === 'desktop')
    return front ? [front] : []
  }

  static #found(nodes: InspectNode[], find: string): { nodes: InspectNode[]; lines: string[] } | null {
    const found = Outline.find(nodes, find)
    if (!found.length) return null
    const body: Line[] = []
    Outline.lines(found, 0, body)
    return { nodes: found, lines: body.map(([, line]) => line) }
  }

  #shown(window: InspectWindow, nodes: InspectNode[], notes: string[], node: number | null, diff: boolean): { nodes: InspectNode[]; lines: string[] } {
    const body: Line[] = []
    Outline.lines(nodes, 0, body)
    const key = node === null ? window.ref : `${window.ref}.${node}`
    const before = this.#seen.get(key)
    this.#seen.set(key, body)
    const plain = body.length ? body.map(([, line]) => line) : ['(empty)']
    const shown = diff && before ? Outline.diff(before, body) : plain
    return { nodes, lines: [...shown, ...notes] }
  }

  act(ref: string, action: InspectAction, arg: InspectArg, guard: string | null = null, token: string | null = null): Promise<ActResult> {
    return this.run([{ ref, action, text: arg }], guard, token)
  }

  async run(steps: readonly InspectStep[], guard: string | null = null, token: string | null = null): Promise<ActResult> {
    if (!steps.length) return { ok: false, text: 'no steps to do' }
    const before = Inspect.#shape(this.windows())
    const opening = this.#opening()
    const said: string[] = []
    let last: InspectWindow | null = null
    let failed = false
    for (const [i, step] of steps.entries()) {
      const done = await this.#step(step, guard, token)
      said.push(steps.length > 1 ? `${i + 1}. ${done.text}` : done.text)
      if (!done.ok || !done.window) {
        failed = true
        break
      }
      last = done.window
      if (step.action === 'close') await Inspect.#sleep(Inspect.SETTLE_MS)
      else await this.#settle(done.window)
    }
    if (!last) return { ok: false, text: said.join('\n') }
    if (failed && steps.length > 1) said.push('(the remaining steps were not done)')
    await Inspect.#until(() => [...this.#opening()].every((id) => opening.has(id)))
    const windows = this.windows()
    const moved = Inspect.#shape(windows) !== before
    if (moved) {
      const focused = windows.find((w) => w.focus && !w.hidden)
      if (focused && focused.id !== last.id) await this.#settle(focused)
    }
    const after = moved ? await this.snapshot({ diff: true }) : await this.snapshot({ window: last.ref, diff: true })
    return { ok: !failed, text: `${said.join('\n')}${moved ? ' (the windows changed)' : ''}\n\n${after.text}`, ...looked(after) }
  }

  async open(name: string): Promise<ActResult> {
    try {
      const before = Inspect.#shape(this.windows())
      const opened = await this.#host.open(name)
      await Inspect.#until(() => Inspect.#shape(this.windows()) !== before)
      const focused = this.windows().find((w) => w.focus && !w.hidden)
      if (focused) await this.#settle(focused)
      const after = await this.snapshot({})
      return { ok: true, text: `${opened}\n\n${after.text}`, ...looked(after) }
    } catch (error) {
      return { ok: false, text: (error as Error).message ?? String(error) }
    }
  }

  async #step(step: InspectStep, guard: string | null, token: string | null): Promise<ActResult & { window?: InspectWindow }> {
    const parsed = Inspect.#parse(step.ref)
    if (!parsed) return { ok: false, text: `cannot read ref ${step.ref} (expected like w3, w3.12 or a menu, w3.m1 or w3.m1.2)` }
    const window = this.windows().find((w) => w.ref === `w${parsed.window}`)
    if (!window) return { ok: false, text: `no window w${parsed.window}` }
    const arg = step.text ?? null
    try {
      const refused = guard === null || parsed.menu !== null ? null : await this.#guarded(window, parsed.node, step.action, guard)
      if (refused) return { ok: false, text: `${step.action} on ${step.ref}: only the user may act on ${refused}` }
      const done =
        parsed.menu !== null
          ? await this.#menuAct(window, parsed.menu, parsed.item, step.action)
          : parsed.node === null
          ? await this.#windowAct(window, step.action, arg, token)
          : window.kind === 'native'
            ? await this.#nativeAct(window, parsed.node, step.action, arg)
            : await this.#webAct(window, parsed.node, step.action, arg, token)
      return { ...done, window }
    } catch (error) {
      const said = (error as Error).message ?? String(error)
      if (said === Inspect.PAGE_GONE) return { ok: true, text: `${step.action} on ${step.ref}: the page loaded another document`, window }
      return { ok: false, text: said }
    }
  }

  static readonly POINTER: ReadonlySet<string> = new Set(['click', 'double', 'right', 'hover', 'scroll', 'drag'])
  static readonly KEYBOARD: ReadonlySet<string> = new Set(['key', 'type', 'settext', 'focus'])

  async #guarded(window: InspectWindow, node: number | null, action: InspectAction, guard: string): Promise<string | null> {
    if (window.kind === 'native') return null
    const rpc = this.#host.web(window.id)
    if (!rpc) return `${window.ref}, whose page cannot be checked`
    const how = Inspect.KEYBOARD.has(action) ? 'keyboard' : node !== null || Inspect.POINTER.has(action) ? 'pointer' : 'none'
    return (await rpc.call('inspect', 'guarded', [guard, node ?? -1, how])) as string | null
  }

  async #settle(window: InspectWindow): Promise<void> {
    const rpc = window.kind === 'native' ? null : this.#host.web(window.id)
    if (!rpc) return Inspect.#sleep(Inspect.SETTLE_MS)
    await rpc.call('inspect', 'settle', [Inspect.QUIET_MS, Inspect.BUSY_MS]).catch(() => Inspect.#sleep(Inspect.SETTLE_MS))
  }

  #opening(): Set<number> {
    const shown = new Set(this.#host.shell.windows().map((r) => r.window ?? r.id))
    return new Set(this.#host.records().filter((id) => !shown.has(id)))
  }

  static async #until(done: () => boolean): Promise<void> {
    const started = Date.now()
    while (!done() && Date.now() - started < Inspect.OPEN_MS) await Inspect.#sleep(100)
  }

  async #windowAct(window: InspectWindow, action: InspectAction, arg: InspectArg, token: string | null): Promise<ActResult> {
    const managed = Placing.managed(window, action)
    if (managed) return { ok: false, text: managed }
    switch (action) {
      case 'focus':
      case 'restore':
        if (window.hidden) this.#host.hide(window.id, false)
        if (action === 'restore' && (window.state === 'filled' || window.state === 'fullscreen')) this.#host.shell.setState?.(window.id, 'normal')
        this.#focus(window)
        return { ok: true, text: `${window.ref} is in front` }
      case 'fill':
      case 'fullscreen':
        return this.#placing().fill(window, action === 'fill' ? 'filled' : 'fullscreen')
      case 'minimize':
        return this.#placing().minimize(window)
      case 'move':
        return this.#placing().move(window, arg)
      case 'resize':
        return this.#placing().resize(window, arg)
      case 'raise':
        return this.#placing().raise(window)
      case 'topmost': {
        if (window.kind === 'desktop') return { ok: false, text: 'the desktop stays behind every window' }
        const on = !['off', 'false', '0'].includes(String(arg ?? 'on'))
        const kept = this.#host.shell.setTopmost?.(window.id, on)
        if (!kept) return { ok: false, text: 'this window system keeps no window on top (acompositor_window_v1 before version 10)' }
        return { ok: true, text: `${window.ref} is ${on ? 'kept on top' : 'back among the windows'}` }
      }
      case 'close':
        if (window.kind === 'desktop') return { ok: false, text: 'the desktop cannot be closed' }
        await this.#host.close(window.id)
        return { ok: true, text: `closed ${window.ref}` }
      case 'key':
        this.#focus(window)
        await this.#press(window, String(arg ?? ''), token)
        return { ok: true, text: `pressed ${arg} in ${window.ref}` }
      case 'click':
      case 'double':
      case 'right':
      case 'hover':
      case 'scroll': {
        const [x, y, width, height] = window.rect
        return this.#pointer(window, x + width / 2, y + height / 2, action, arg)
      }
      default:
        return { ok: false, text: `a window cannot ${action}; give an element ref` }
    }
  }

  #placing(): Placing {
    return new Placing(this.#host, () => this.windows(), (window) => this.#focus(window))
  }

  async #webAct(window: InspectWindow, node: number, action: InspectAction, arg: InspectArg, token: string | null): Promise<ActResult> {
    const rpc = this.#host.web(window.id)
    if (!rpc) return { ok: false, text: this.#absent(window) }
    if (Inspect.KEYBOARD.has(action) || action === 'select') await this.#reach(window, await this.#measure(window, rpc, node))
    switch (action) {
      case 'type':
      case 'settext': {
        this.#focus(window)
        const { value } = (await rpc.call('inspect', 'type', [node, String(arg ?? ''), action === 'settext', token])) as { value: string | null }
        return { ok: true, text: `typed, the value is now ${JSON.stringify(value ?? '')}` }
      }
      case 'focus':
        this.#focus(window)
        await rpc.call('inspect', 'focus', [node])
        return { ok: true, text: `focused ${window.ref}.${node}` }
      case 'key':
        this.#focus(window)
        await rpc.call('inspect', 'focus', [node])
        await this.#press(window, String(arg ?? ''), token)
        return { ok: true, text: `pressed ${arg}` }
      case 'select': {
        const values = Inspect.#values(arg)
        if (!values) return { ok: false, text: 'select needs the value or text of an option (a string, or a list of strings for a multiple select)' }
        const { selected } = (await rpc.call('inspect', 'select', [node, values])) as { selected: string[] }
        return { ok: true, text: `selected ${JSON.stringify(selected)}` }
      }
      case 'drag': {
        const point = await this.#measure(window, rpc, node)
        if ('error' in point) return { ok: false, text: point.error }
        return this.#drag(window, window.rect[0] + point.x, window.rect[1] + point.y, arg)
      }
      default: {
        const point = await this.#measure(window, rpc, node)
        if ('error' in point) return { ok: false, text: point.error }
        const [x, y] = window.rect
        return this.#pointer(window, x + point.x, y + point.y, action, arg)
      }
    }
  }

  async #nativeAct(window: InspectWindow, node: number, action: InspectAction, arg: InspectArg): Promise<ActResult> {
    const entry = this.#native.get(window.id)?.byNumber.get(node)
    if (!entry) return { ok: false, text: `unknown ref ${window.ref}.${node}; snapshot ${window.ref} first` }
    const access = await this.#host.accessibility()
    const at = (): [number, number] | null => {
      if (!entry.rect) return null
      const [x, y, w, h] = entry.rect
      return [window.rect[0] + x + w / 2, window.rect[1] + y + h / 2]
    }
    const spot = at()
    if (spot) await this.#reach(window, { x: spot[0] - window.rect[0], y: spot[1] - window.rect[1] })
    switch (action) {
      case 'click':
        if (access && (await access.act(entry.key, 'click').catch(() => false))) return { ok: true, text: `clicked ${window.ref}.${node}` }
        break
      case 'type':
      case 'settext':
        if (access && (await access.act(entry.key, action, String(arg ?? '')).catch(() => false))) {
          return { ok: true, text: `typed ${JSON.stringify(String(arg ?? ''))}` }
        }
        return { ok: false, text: 'cannot type into this element directly; click it, then use key or type on the window' }
      case 'focus':
        if (access && (await access.act(entry.key, 'focus').catch(() => false))) return { ok: true, text: `focused ${window.ref}.${node}` }
        break
      case 'key':
        this.#focus(window)
        if (access) await access.act(entry.key, 'focus').catch(() => false)
        this.#keys(String(arg ?? ''))
        return { ok: true, text: `pressed ${arg}` }
      default:
        break
    }
    const point = at()
    if (!point) return { ok: false, text: `${window.ref}.${node} has no position, cannot ${action}` }
    if (action === 'drag') return this.#drag(window, point[0], point[1], arg)
    return this.#pointer(window, point[0], point[1], action === 'focus' ? 'click' : action, arg)
  }

  async #pointer(window: InspectWindow, x: number, y: number, action: InspectAction, arg: InspectArg): Promise<ActResult> {
    if (window.hidden) return { ok: false, text: Inspect.#minimized(window) }
    const cover = this.#cover(window, x, y)
    if (cover) {
      if (window.kind === 'desktop') return { ok: false, text: `covered there by ${Inspect.#label(cover)}; minimize or close it first` }
      this.#focus(window)
    }
    const held = action === 'scroll' ? [] : Inspect.#modifiers(arg)
    const keys = 'shift, ctrl, alt, meta, joined with +'
    if (held === null) return { ok: false, text: `${action} takes the modifier keys to hold (${keys}), not ${JSON.stringify(arg)}` }
    const pressed = Inspect.#pressed(action, x, y, arg)
    if (!pressed) return { ok: false, text: `unsupported action ${action}` }
    const down = held.map((key): PlayEvent => ({ type: 'keydown', ...key }))
    const up = held.toReversed().map((key): PlayEvent => ({ type: 'keyup', ...key }))
    await this.#host.shell.play([...this.#glide(x, y), ...down, ...pressed.events, ...up])
    const at = `${Math.round(x)},${Math.round(y)}`
    return { ok: true, text: `${pressed.done} ${at}${held.length ? ` (holding ${String(arg)})` : ''}` }
  }

  static #modifiers(arg: InspectArg): { key: string; code: number }[] | null {
    if (arg === null || arg === undefined || arg === '') return []
    if (typeof arg !== 'string') return null
    const names = arg.toLowerCase().split('+').map((n) => n.trim()).filter(Boolean)
    if (!names.every((n) => MODIFIERS.has(n))) return null
    const keys = names.map((key) => ({ key, code: keyCode(key) }))
    return keys.every((k): k is { key: string; code: number } => k.code !== null) ? keys : null
  }

  static #pressed(action: InspectAction, x: number, y: number, arg: InspectArg): { events: PlayEvent[]; done: string } | null {
    const press = (button: 'left' | 'right'): PlayEvent[] => [{ type: 'down', x, y, button }, { type: 'up', x, y, button }]
    switch (action) {
      case 'hover':
        return { events: [], done: 'moved the pointer to' }
      case 'right':
        return { events: press('right'), done: 'right-clicked' }
      case 'double':
        return { events: [...press('left'), ...press('left')], done: 'double-clicked' }
      case 'scroll':
        return { events: [{ type: 'wheel', x, y, dx: 0, dy: Number(arg) || 400 }], done: `scrolled ${Number(arg) || 400} at` }
      case 'click':
        return { events: press('left'), done: 'clicked' }
      default:
        return null
    }
  }

  async #drag(window: InspectWindow, x: number, y: number, to: InspectArg): Promise<ActResult> {
    const spot = typeof to === 'string' ? Inspect.#spot(to) : null
    const parsed = typeof to === 'string' && !spot ? Inspect.#parse(to) : null
    const where = 'the target ref (like w3.12, or a window w3), or screen x,y'
    if (typeof to !== 'string' || (!parsed && !spot)) return { ok: false, text: `drag needs where to drop: ${where}` }
    if (window.hidden) return { ok: false, text: Inspect.#minimized(window) }
    const onto = parsed && this.windows().find((w) => w.ref === `w${parsed.window}`)
    if (onto?.hidden) return { ok: false, text: `cannot drop: ${Inspect.#minimized(onto)}` }
    const cover = this.#cover(window, x, y)
    if (cover) {
      if (window.kind === 'desktop') return { ok: false, text: `covered there by ${Inspect.#label(cover)}; minimize or close it first` }
      this.#focus(window)
    }
    const target = spot ?? (await this.#point(to))
    if ('error' in target) return { ok: false, text: `cannot drop: ${target.error}` }
    const path = Array.from({ length: Inspect.DRAG_STEPS }, (_, i) => (i + 1) / Inspect.DRAG_STEPS)
      .map((t): InspectInput => ({ type: 'move', x: x + (target.x - x) * t, y: y + (target.y - y) * t }))
    const events: InspectInput[] = [{ type: 'down', x, y }, ...path, { type: 'up', x: target.x, y: target.y }]
    const glide = this.#glide(x, y)
    await this.#host.shell.play([...glide, ...events.map((e) => playEvent(e, (p) => ({ x: p.x, y: p.y })))])
    this.#at = { x: target.x, y: target.y }
    return { ok: true, text: `dragged from ${Math.round(x)},${Math.round(y)} to ${to} (${Math.round(target.x)},${Math.round(target.y)})` }
  }

  async #point(ref: string): Promise<Point> {
    const parsed = Inspect.#parse(ref)
    const window = parsed && this.windows().find((w) => w.ref === `w${parsed.window}`)
    if (!parsed || !window) return { error: `no ${ref}` }
    const [wx, wy, ww, wh] = window.rect
    if (parsed.node === null) return this.#uncovered(window, wx + ww / 2, wy + wh / 2)
    if (window.kind === 'native') {
      const rect = this.#native.get(window.id)?.byNumber.get(parsed.node)?.rect
      if (!rect) return { error: `${ref} has no position` }
      return this.#uncovered(window, wx + rect[0] + rect[2] / 2, wy + rect[1] + rect[3] / 2)
    }
    const rpc = this.#host.web(window.id)
    if (!rpc) return { error: this.#absent(window) }
    const point = await this.#measure(window, rpc, parsed.node)
    return 'error' in point ? point : this.#uncovered(window, wx + point.x, wy + point.y)
  }

  #glide(x: number, y: number): PlayEvent[] {
    const from = this.#at
    this.#at = { x, y }
    if (!from || (from.x === x && from.y === y)) return [{ type: 'move', x, y }]
    return Array.from({ length: Inspect.GLIDE_STEPS }, (_, i) => (i + 1) / Inspect.GLIDE_STEPS).flatMap((t): PlayEvent[] => [
      { type: 'move', x: from.x + (x - from.x) * t, y: from.y + (y - from.y) * t },
      ...(t < 1 ? [{ type: 'wait', ms: Inspect.GLIDE_MS } as PlayEvent] : []),
    ])
  }

  async #reach(window: InspectWindow, point: PagePoint): Promise<void> {
    if ('error' in point || window.hidden) return
    await this.#host.shell.play(this.#glide(window.rect[0] + point.x, window.rect[1] + point.y))
  }

  async #measure(window: InspectWindow, rpc: Rpc, node: number): Promise<PagePoint> {
    if (window.hidden) return { error: Inspect.#minimized(window) }
    const point = (await rpc.call('inspect', 'point', [node])) as PagePoint
    return window.kind === 'desktop' && !('error' in point) ? this.#placed(point) : point
  }

  #placed(point: { readonly x: number; readonly y: number }): PagePoint {
    const { x, y } = point
    const inside = ([left, top, width, height]: readonly number[]) => x >= left! && y >= top! && x < left! + width! && y < top! + height!
    const row = this.#host.shell.windows().find((r) => r.asked && this.#host.panel(r.window ?? r.id) && inside(r.asked))
    return row?.asked ? { x: x + row.x - row.asked[0], y: y + row.y - row.asked[1] } : point
  }

  #uncovered(window: InspectWindow, x: number, y: number): Point {
    if (window.hidden) return { error: Inspect.#minimized(window) }
    const cover = this.#cover(window, x, y)
    return cover ? { error: `${window.ref} is covered there by ${Inspect.#label(cover)}` } : { x, y }
  }

  static #label(w: InspectWindow): string {
    return `${w.ref} (${w.title ?? w.app ?? w.kind})`
  }

  static #values(arg: InspectArg): string[] | null {
    if (typeof arg === 'string') return [arg]
    if (Array.isArray(arg) && arg.every((v) => typeof v === 'string')) return [...arg]
    return null
  }

  #cover(window: InspectWindow, x: number, y: number): InspectWindow | null {
    const rows = this.#host.shell.windows()
    const own = rows.find((r) => (r.window ?? r.id) === window.id)
    const at = (row: (typeof rows)[number]) => x >= row.x && y >= row.y && x < row.x + row.width && y < row.y + row.height
    const away = (row: ShellWindow) => Inspect.#offScreen(row, this.#state(row))
    const panel = window.kind === 'desktop' ? rows.find((row) => !away(row) && this.#host.panel(row.window ?? row.id) && at(row)) : undefined
    for (const row of rows) {
      const id = row.window ?? row.id
      if (id === window.id || away(row) || (own && row.z <= own.z)) continue
      if (window.kind === 'desktop' && this.#host.panel(id)) continue
      if (panel && !(row.mode === 'pinned' && row.z > panel.z)) continue
      if (!at(row)) continue
      if (this.#host.panel(id)) {
        const rect: [number, number, number, number] = [row.x, row.y, row.width, row.height]
        const title = 'desktop panel'
        return { ref: 'w0', id: 0, kind: 'desktop', app: null, title, mode: row.mode, rect, z: row.z, focus: row.focus, hidden: false, pid: null }
      }
      return this.windows().find((w) => w.id === id) ?? null
    }
    return null
  }

  #focus(window: InspectWindow): void {
    if (window.focus) return
    this.#host.shell.focus(window.id)
  }

  static #chords(spec: string): number[][] {
    const chords = spec.trim().split(/\s+/).filter(Boolean).map((chord) => ({ chord, codes: chordCodes(chord) }))
    const unknown = chords.filter((c) => !c.codes).map((c) => c.chord)
    if (unknown.length) throw new Error(`unknown key${unknown.length > 1 ? 's' : ''}: ${unknown.join(' ')} (nothing was pressed)`)
    return chords.map((c) => c.codes!)
  }

  #keys(spec: string): void {
    for (const codes of Inspect.#chords(spec)) {
      for (const code of codes) this.#host.shell.inject({ type: 'keydown', code })
      for (const code of [...codes].reverse()) this.#host.shell.inject({ type: 'keyup', code })
    }
  }

  async #press(window: InspectWindow, spec: string, token: string | null): Promise<void> {
    const rpc = token === null || window.kind === 'native' ? null : this.#host.web(window.id)
    if (rpc) await rpc.call('inspect', 'keys', [Inspect.#chords(spec), token])
    else this.#keys(spec)
  }

  async input(id: number, events: readonly InspectInput[]): Promise<ActResult> {
    const window = this.windows().find((w) => w.id === id)
    if (!window) return { ok: false, text: `window ${id} is gone` }
    const rpc = this.#host.web(window.id)
    if (!rpc) return { ok: false, text: this.#absent(window) }
    if (!Array.isArray(events) || !events.length) return { ok: false, text: 'input needs a list of events' }
    const [ox, oy, zoom = 1] = (await rpc.call('inspect', 'offset', [])) as [number, number, number?]
    const at = (e: { x: number; y: number }) => {
      if (!Number.isFinite(e.x) || !Number.isFinite(e.y)) throw new Error('input: x and y are page coordinates (numbers)')
      return { x: window.rect[0] + ox + e.x * zoom, y: window.rect[1] + oy + e.y * zoom }
    }
    this.#focus(window)
    await this.#play(events, rpc, at)
    await this.#settle(window)
    return { ok: true, text: `sent ${events.length} input events to ${window.ref}` }
  }

  async #play(events: readonly InspectInput[], rpc: Rpc | null, at: (e: { x: number; y: number }) => { x: number; y: number }): Promise<void> {
    let run: PlayEvent[] = []
    const flush = async () => {
      if (run.length) await this.#host.shell.play(run)
      run = []
    }
    for (const event of events) {
      if (event?.type !== 'text') {
        run.push(playEvent(event, at))
        continue
      }
      await flush()
      if (this.#host.shell.commit?.(String(event.text ?? ''))) continue
      if (!rpc) throw new Error('input: text needs a page')
      await rpc.call('inspect', 'text', [String(event.text ?? '')])
    }
    await flush()
  }

  hit(x: number, y: number): Promise<HitAnswer> {
    return new Hit(this.#host, this.windows(), (window, n) => Inspect.#node(window, n.id, n, n.states, n.rect, [])).at(x, y)
  }

  async query(options: QueryOptions): Promise<Query> {
    const selector = String(options?.selector ?? '').trim()
    if (!selector) throw Object.assign(new Error('query needs a CSS selector'), { status: 400 })
    const parsed = options.ref ? Inspect.#parse(options.ref) : null
    if (options.ref && !parsed) throw Object.assign(new Error(`cannot read ref ${options.ref} (expected like w3 or w3.12)`), { status: 400 })
    const windows = this.windows()
    const wanted = parsed ? `w${parsed.window}` : options.window
    const window = wanted ? windows.find((w) => w.ref === wanted) : (windows.find((w) => w.focus && !w.hidden) ?? windows.find((w) => w.kind === 'desktop'))
    if (!window) throw Object.assign(new Error(wanted ? `no window ${wanted}` : 'no window'), { status: 404 })
    if (window.kind === 'native') throw Object.assign(new Error(`${window.ref} is a native window; CSS selectors work only in pages`), { status: 400 })
    const rpc = this.#host.web(window.id)
    if (!rpc) throw Object.assign(new Error(this.#absent(window)), { status: 409 })
    const limit = Math.max(1, Math.min(Number(options.limit) || Inspect.LIMIT, Inspect.FIND_LIMIT))
    const attributes = Array.isArray(options.attributes) ? options.attributes.filter((a): a is string => typeof a === 'string' && !!a).slice(0, 20) : []
    const found = (await rpc.call('inspect', 'query', [selector, parsed?.node ?? -1, limit, attributes])) as PageQuery
    const nodes = found.nodes.map((n): InspectMatch => {
      const node = Inspect.#node(window, n.id, n, n.states, n.rect, [])
      return { ...node, tag: n.tag, visible: n.visible && !window.hidden, ...(n.attributes && { attributes: n.attributes }) }
    })
    return { window: window.ref, count: found.count, nodes, windows: [window] }
  }

  async #tree(window: InspectWindow, node: number | null, limit: number, offscreen = false, invisible = false): Promise<Tree> {
    if (window.hidden) return { nodes: [], notes: ['(minimized; act restore on it to see its elements)'] }
    if (window.kind === 'native') return this.#nativeTree(window, limit)
    const rpc = this.#host.web(window.id)
    if (!rpc) return { nodes: [], notes: [`(${this.#absent(window)})`] }
    const tree = (await rpc.call('inspect', 'tree', [node ?? -1, limit, offscreen, invisible])) as PageTree | null
    if (!tree) return { nodes: [], notes: ['(the page gave no element tree)'] }
    const convert = (n: PageNode): InspectNode => Inspect.#node(window, n.id, n, n.states, n.rect, (n.children ?? []).map(convert))
    const notes: string[] = []
    if (tree.hidden) notes.push(`(${tree.hidden} more outside the visible area; scroll, or add offscreen)`)
    if (tree.truncated) notes.push(`(too many elements, listed ${limit}; snapshot a ref to see what is under it)`)
    const menus = node === null ? this.#menus(window) : null
    return { nodes: [...(menus ? [menubar(window, menus)] : []), ...tree.nodes.map(convert)], notes }
  }

  #elsewhere(window: InspectWindow): boolean {
    return this.#host.elsewhere?.(window.id) === true
  }

  #absent(window: InspectWindow): string {
    return this.#elsewhere(window)
      ? `the page of ${window.ref} runs in another process: look at ${window.ref} or act on its refs by themselves`
      : `the page of ${window.ref} is not running`
  }

  #menus(window: InspectWindow): MenuGeometry | null {
    const text = this.#host.shell.menus?.(window.id)
    if (!text) return null
    const geometry = JSON.parse(text) as MenuGeometry
    return geometry.menus.length ? geometry : null
  }


  async #menuAct(window: InspectWindow, menu: number, item: number | null, action: InspectAction): Promise<ActResult> {
    const ref = `${window.ref}.m${menu}${item === null ? '' : `.${item}`}`
    if (action !== 'click' && action !== 'hover') return { ok: false, text: `a menu can be clicked or hovered, not ${action}` }
    const geometry = this.#menus(window)
    if (!geometry) return { ok: false, text: `${window.ref} shows no menus (menus show on the window frame only when no desktop does)` }
    const label = geometry.menus[menu - 1]
    if (!label) return { ok: false, text: `no menu ${ref}; ${window.ref} has ${geometry.menus.length}` }
    const centre = ([x, y, w, h]: Box): [number, number] => [window.rect[0] + x + w / 2, window.rect[1] + y + h / 2]
    if (item === null) return this.#pointer(window, ...centre(label.rect), action, null)
    const shown = await this.#openMenu(window, geometry, menu, centre(label.rect))
    if ('ok' in shown) return shown
    const open = shown
    const row = open.items[item - 1]
    if (!row || row.separator) return { ok: false, text: `no item ${ref}` }
    if (row.disabled && action === 'click') return { ok: false, text: `${ref} (${row.label}) is disabled` }
    const done = await this.#pointer(window, ...centre(row.rect), action, null)
    return done.ok ? { ok: true, text: `${action === 'click' ? 'chose' : 'hovered'} ${label.label} › ${row.label}` } : done
  }

  async #openMenu(window: InspectWindow, geometry: MenuGeometry, menu: number, at: [number, number]): Promise<NonNullable<MenuGeometry['open']> | ActResult> {
    if (geometry.open?.index === menu - 1) return geometry.open
    const opened = await this.#pointer(window, ...at, geometry.open ? 'hover' : 'click', null)
    if (!opened.ok) return opened
    const started = Date.now()
    while (Date.now() - started < Inspect.OPEN_MS) {
      await Inspect.#sleep(20)
      const now = this.#menus(window)?.open
      if (now?.index === menu - 1 && now.items.length) return now
    }
    return { ok: false, text: `${window.ref}.m${menu} did not open` }
  }

  async #nativeTree(window: InspectWindow, limit: number): Promise<Tree> {
    const access = await this.#host.accessibility()
    if (!access) return { nodes: [], notes: ['(this session has no AT-SPI, so native windows show no elements)'] }
    if (!window.pid) return { nodes: [], notes: ['(the process of this window is unknown)'] }
    const json = await access.tree(window.pid, window.title, limit)
    if (!json) return { nodes: [], notes: ['(this program reports no accessibility information)'] }
    const root = JSON.parse(json) as NativeNode
    const table = this.#native.get(window.id) ?? { byKey: new Map(), byNumber: new Map(), next: 1 }
    this.#native.set(window.id, table)
    const convert = (n: NativeNode): InspectNode[] => {
      let number = table.byKey.get(n.id)
      if (number === undefined) {
        number = table.next++
        table.byKey.set(n.id, number)
      }
      table.byNumber.set(number, { key: n.id, rect: n.rect ?? null })
      const children = (n.children ?? []).flatMap(convert)
      if (Inspect.GENERIC.has(n.role) && !n.name && !n.more) return children
      const plain = !['button', 'link', 'menuitem', 'checkbox', 'radio', 'tab'].includes(n.role)
      const states = [...(n.states ?? []), ...(n.actions?.length && plain ? ['clickable'] : [])]
      return [Inspect.#node(window, number, n, states, n.rect, children)]
    }
    return { nodes: (root.children ?? []).flatMap(convert), notes: [] }
  }

  static #node(
    window: InspectWindow,
    id: number,
    n: { role: string; name?: string; value?: string; level?: number; more?: number },
    states: readonly string[] | undefined,
    rect: readonly [number, number, number, number] | null | undefined,
    children: InspectNode[],
  ): InspectNode {
    const [ox, oy] = window.rect
    return {
      ref: `${window.ref}.${id}`,
      role: n.role,
      ...(n.name ? { name: n.name } : {}),
      ...(n.value !== undefined ? { value: n.value } : {}),
      ...(states?.length ? { states } : {}),
      ...(n.level ? { level: n.level } : {}),
      ...(rect ? { rect: [rect[0] + ox, rect[1] + oy, rect[2], rect[3]] as const } : {}),
      ...(n.more ? { more: n.more } : {}),
      ...(children.length ? { children } : {}),
    }
  }

  #ref(id: number): string {
    if (id === 0) return 'w0'
    const given = this.#host.ref?.(id)
    if (given) return given
    const known = this.#refs.get(id)
    if (known) return known
    const ref = `w${this.#next++}`
    this.#refs.set(id, ref)
    return ref
  }

  static #spot(text: string): { x: number; y: number } | null {
    const m = /^\s*(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)\s*$/.exec(text)
    return m ? { x: Number(m[1]), y: Number(m[2]) } : null
  }

  static #parse(ref: string): { window: number; node: number | null; menu: number | null; item: number | null } | null {
    const m = /^w(\d+)(?:\.(\d+)|\.m([1-9]\d*)(?:\.([1-9]\d*))?)?$/.exec(ref.trim())
    if (!m) return null
    const number = (v: string | undefined) => (v === undefined ? null : Number(v))
    return { window: Number(m[1]), node: number(m[2]), menu: number(m[3]), item: number(m[4]) }
  }

  static #shape(windows: readonly InspectWindow[]): string {
    return windows.map((w) => `${w.ref}${w.focus ? '*' : ''}${w.hidden ? '-' : ''}`).join(' ')
  }


  static #sleep(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms))
  }
}
