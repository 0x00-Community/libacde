import type { ScreenshotEvent, WindowGrabEvent, WindowGrabLostEvent } from '@acde/api'
import { agentInput } from '@acde/dom'
import type { DomNative, Reporter, WebInternals } from '@acde/dom'
import { DragDrop, DragSource } from './dnd'
import type { HandOver } from './pagecalls'
import type { FrameInput } from './iframe/input'
import { ShellInput, keycodeOf } from './keys'
import { WINDOW_EVENTS, type Modifiers, type Native, type NativeSurface, type PanelEnd, type RawShellEvent, type ShellEvent, type WindowEvent } from './native'
import type { WindowList } from './remote'
import { screenshotFile } from './sys/os'
import { hasSys, sys } from './sys/natives'
import { TextEntry } from './text'
import { StartupTimeline } from './timeline'
import { Level, Log } from './log'
import { PageZoom } from './zoom'

type ResourcesChanged = { readonly resources: Parameters<NonNullable<DomNative['setResources']>>[0] }

export class Host {
  static label = ''
  static readonly NOTICES = new Map<string, readonly string[]>([
    ['appschanged', ['apps:changed']],
    ['apprunning', ['apps:running']],
    ['iconschanged', ['icons:changed']],
    ['soundschanged', ['sounds:changed']],
    ['download', ['desktop:download']],
    ['notification', ['desktop:notification']],
    ['screenedge', ['desktop:edge']],
    ['gesture', ['desktop:gesture']],
    ['windowmenu', ['desktop:windowmenu']],
    ['shortcut', ['desktop:shortcut', 'window:shortcut']],
    ['permissionprompt', ['permissions:prompt']],
    ['permissionanswered', ['permissions:answered']],
    ['softwarechanged', ['software:changed']],
    ['imechanged', ['ime:changed']],
  ])
  static readonly #WINDOW_EVENTS = new Set<string>(WINDOW_EVENTS)
  static readonly MOVES_KEPT = 1024
  readonly #page: WebInternals
  readonly #dom: DomNative
  readonly #shellInput: ShellInput
  readonly #text: TextEntry
  readonly #dnd: DragDrop
  readonly #drag: DragSource
  readonly #windows: WindowList
  readonly #frames: FrameInput | null
  readonly #zoom: PageZoom
  #surface: NativeSurface | null = null
  #closed = false
  #buttons = 0
  #moves: RawShellEvent[] = []
  #moveFrame = false
  onActivation: (active: boolean) => void = () => {}
  onPanelMove: (id: number, extent: readonly [number, number, number, number]) => void = () => {}
  onPanelEnded: (id: number, why: PanelEnd) => void = () => {}
  onGrab: (event: WindowGrabEvent | WindowGrabLostEvent) => void = () => {}
  onMenuKey: (keycode: number, modifiers: Modifiers) => boolean = () => false
  mac = false
  onFrameButton: (key: string) => void = () => {}
  onState: (state: string, previous: string) => void = () => {}
  onBounds: (bounds: { x: number; y: number; width: number; height: number }) => void = () => {}
  onHostControls: (on: boolean) => void = () => {}
  onFirstFrame: () => void = () => {}

  set handOver(handOver: HandOver) {
    this.#dnd.handOver = handOver
    this.#text.handOver = handOver
  }
  #framed = false

  constructor(page: WebInternals, dom: DomNative, scale: number, windows: WindowList, frames: FrameInput | null, zoom = new PageZoom()) {
    this.#page = page
    this.#dom = dom
    this.#zoom = zoom
    this.#windows = windows
    this.#frames = frames
    this.#shellInput = new ShellInput((x, y) => {
      const id = dom.hitTest(x, y)
      return id === -1 ? null : id
    }, scale)
    this.#text = new TextEntry(page, dom)
    this.#dnd = new DragDrop(page)
    this.#drag = new DragSource(page, (data, icon, files) => {
      this.#dnd.ownDragStarted()
      this.#surface?.startDrag(data, icon, files)
    }, (element) => {
      const id = page.idOf(element)
      try {
        return id < 0 ? null : dom.capture(id, 1)
      } catch {
        return null
      }
    })
    page.input.onKeyDefault = (target, key, code, modifiers) => this.#keyDefault(target as unknown as Element, key, code, modifiers)
  }

  #keyDefault(target: Element, key: string, code: string, modifiers: Modifiers): void {
    const editing = this.#page.editing
    const ctrl = !!(modifiers.ctrl || modifiers.meta)
    const lower = key.toLowerCase()
    const clip = ctrl && (lower === 'c' || lower === 'x' || lower === 'v') ? lower : null
    const typesNothing = !this.mac && !!modifiers.alt && !ctrl
    const copy = () => void this.#text.clipboard(target, clip!).catch((error) => Host.report(error))
    const field = !!editing.textField(target as never) || editing.editable(target as never)
    if (clip && (field || (clip !== 'v' && editing.selectedText(target as never) !== ''))) return copy()
    if (!clip && !typesNothing && editing.editKey(target as never, key, ctrl, !!modifiers.shift)) return
    const keycode = keycodeOf(code)
    if (keycode !== null && this.onMenuKey(keycode, modifiers)) return
    if (clip) return copy()
    if (typesNothing) editing.editKey(target as never, key, ctrl, !!modifiers.shift)
  }

  static onMac(): boolean {
    return hasSys() && sys().platform === 'darwin'
  }

  get zoom(): number {
    return this.#zoom.factor
  }

  setZoom(factor: number): number {
    const zoom = PageZoom.clamp(factor)
    if (zoom === this.#zoom.factor) return zoom
    this.#zoom.factor = zoom
    this.#shellInput.zoom = zoom
    this.#dom.setZoom?.(zoom)
    this.#page.resize()
    this.#text.report()
    return zoom
  }

  insertText(text: string): void {
    this.#text.commit(text)
    this.#text.report()
  }

  agentKeys(chords: readonly (readonly number[])[], token: string | null): boolean {
    const press = (codes: readonly number[]) => [
      ...codes.map((code) => ({ type: 'keydown', code })),
      ...[...codes].reverse().map((code) => ({ type: 'keyup', code })),
    ]
    const events = chords.flatMap(press)
    agentInput(token, () => this.#handle(events.map((raw) => this.#shellInput.normalize(raw)).filter((event) => event !== null)))
    return true
  }

  deliver(raw: readonly RawShellEvent[]): void {
    for (const event of raw) {
      try {
        if (event.type === 'resourceschanged') this.#dom.setResources?.((event as unknown as ResourcesChanged).resources)
        else if (Host.NOTICES.has(event.type)) for (const type of Host.NOTICES.get(event.type)!) this.#windows.notices.emit(type, event)
        else if (Host.#WINDOW_EVENTS.has(event.type)) this.#windows.deliver(event as unknown as WindowEvent)
      } catch (error) {
        Host.report(error)
      }
    }
  }

  #activation(raw: RawShellEvent): boolean {
    if (raw.type !== 'activate' && raw.type !== 'deactivate') return false
    this.setActive(raw.type === 'activate')
    return true
  }

  setActive(active: boolean): void {
    if (!active) this.#shellInput.release()
    this.#text.surfaceActive = active
    this.#page.setActive(active)
    this.onActivation(active)
  }

  #handle(events: readonly ShellEvent[]): void {
    for (const event of events) {
      try {
        this.#one(event)
      } catch (error) {
        Host.report(error)
      }
    }
  }

  #one(event: ShellEvent): void {
    const page = this.#page
    switch (event.type) {
      case 'frame':
        return this.#frame(event.time)
      case 'panelmove':
        return this.onPanelMove(event.id, [event.x, event.y, event.width, event.height])
      case 'panelended':
        this.onPanelEnded(event.id, event.why)
        return
      case 'close':
      case 'exit':
        this.#closed = true
        return
      case 'dndenter':
      case 'dndmove':
      case 'dndleave':
      case 'dnddrop':
        return this.#dnd.handle(event)
      case 'dragend':
        if (this.#drag.active) {
          this.#drag.end(event.dropped, this.#dnd.landed())
          this.#buttons = 0
        }
        return
      case 'resize':
        this.#shellInput.scale = event.scale
        this.#dom.resize?.(event.width, event.height, event.scale)
        return page.resize()
      case 'titlebararea':
        page.setTitlebarArea(event.area)
        return
      case 'keydown':
        if (event.key === 'PrintScreen') return void this.#screenshot()
    }
    this.#input(event)
  }

  #input(event: ShellEvent): void {
    const input = this.#page.input
    switch (event.type) {
      case 'pointermove': {
        const over = () => input.elementAt(event.target, event.x, event.y, true) as unknown as Element
        if ((this.#buttons & 1 || this.#drag.active) && this.#drag.move(over(), event.x, event.y, (source) => this.#cancelPointer(source))) return
        return input.pointer('pointermove', event.x, event.y, { target: event.target, modifiers: event.modifiers, movement: event.movement, time: event.time, samples: event.samples, pen: event.pen })
      }
      case 'pointerdown': {
        const button = event.button ?? 0
        if (this.#drag.active) {
          this.#drag.end(false, null)
          this.#buttons = 0
        }
        this.#buttons |= 1 << button
        input.pointer('pointerdown', event.x, event.y, { target: event.target, button, modifiers: event.modifiers, time: event.time, pen: event.pen })
        if (button === 0) this.#drag.press(input.elementAt(event.target, event.x, event.y, true) as unknown as Element, event.x, event.y)
        return
      }
      case 'pointerup': {
        const button = event.button ?? 0
        this.#buttons &= ~(1 << button)
        if (button === 0 && this.#drag.release(input.elementAt(event.target, event.x, event.y, true) as unknown as Element, event.x, event.y)) return
        return input.pointer('pointerup', event.x, event.y, { target: event.target, button, modifiers: event.modifiers, time: event.time, pen: event.pen })
      }
      case 'pointerleave':
        if (this.#buttons || this.#drag.active) return
        return input.leave({ modifiers: event.modifiers })
      case 'wheel':
        input.wheel(event.x, event.y, event.deltaX, event.deltaY, { target: event.target, modifiers: event.modifiers })
        return
      case 'keydown':
      case 'keyup':
        input.key(event.type, event.key, event.code, { modifiers: event.modifiers, repeat: event.repeat })
        return
    }
  }

  #cancelPointer(source: Element): void {
    const input = this.#page.input
    const captured = input.capture as unknown as Element | null
    input.capture = null
    const cancel = new globalThis.PointerEvent('pointercancel', { bubbles: true, composed: true, pointerId: 1, pointerType: 'mouse', isPrimary: true })
    ;(captured ?? source).dispatchEvent(cancel)
    if (captured) captured.dispatchEvent(new globalThis.PointerEvent('lostpointercapture', { pointerId: 1, pointerType: 'mouse', isPrimary: true }))
  }

  async #screenshot(): Promise<void> {
    let path = ''
    let detail: ScreenshotEvent
    try {
      path = screenshotFile()
      const { width, height } = await this.#windows.screenshot(path)
      detail = { type: 'screenshot', path, width, height }
    } catch (error) {
      detail = { type: 'screenshot', path, error: (error as Error).message }
    }
    this.#windows.notices.emit('desktop:screenshot', detail)
  }

  #frame(time: number): void {
    if (!this.#framed) {
      this.#framed = true
      StartupTimeline.mark('first frame')
      this.onFirstFrame()
    }
    this.#page.frame(time)
    this.#text.report()
  }

  async run(surface: NativeSurface): Promise<void> {
    StartupTimeline.mark('shell running')
    this.#surface = surface
    this.#text.attach(surface)
    if (surface.pointerLock && surface.lockPointer) {
      const lockPointer = surface.lockPointer.bind(surface)
      this.#page.env.pointerLock = { lock: () => lockPointer(true), unlock: () => lockPointer(false) }
    }
    surface.requestFrame()
    if (surface.waitThen) {
      const waitThen = surface.waitThen.bind(surface)
      return new Promise<void>((done) => {
        const turn = () => {
          try {
            this.#turn(surface)
          } finally {
            if (this.#closed) done()
            else waitThen(turn)
          }
        }
        turn()
      })
    }
    while (!this.#closed) {
      this.#turn(surface)
      await surface.wait()
    }
  }

  #turn(surface: NativeSurface): void {
    {
      const events: ShellEvent[] = []
      for (const raw of surface.pump()) {
        if (this.#frames?.take(raw)) {
          this.#shellInput.track(raw)
          continue
        }
        if (this.#activation(raw)) continue
        if (raw.type === 'grab') {
          this.onGrab({ kind: raw.key === 'keyboard' ? 'keyboard' : 'pointer', granted: raw.code === 1 })
          continue
        }
        if (raw.type === 'grablost') {
          this.onGrab({ kind: 'lost', reason: Host.lost(raw.title) })
          continue
        }
        if (raw.type === 'pointerlock') {
          this.#flushMove(events)
          this.#handle(events.splice(0))
          this.#page.pointerLock(raw.title === 'lost' ? 'lost' : raw.code === 1 ? 'granted' : 'denied')
          continue
        }
        if (raw.type === 'framebutton') {
          this.onFrameButton(raw.key ?? '')
          continue
        }
        if (raw.type === 'bounds') {
          this.onBounds({ x: raw.x ?? 0, y: raw.y ?? 0, width: raw.width ?? 0, height: raw.height ?? 0 })
          continue
        }
        if (raw.type === 'state') {
          this.onState(raw.state ?? 'normal', raw.previous ?? 'normal')
          continue
        }
        if (raw.type === 'hostcontrols') {
          this.onHostControls(raw.code === 1)
          continue
        }
        if (raw.type === 'imecommit' || raw.type === 'imepreedit' || raw.type === 'imedelete') {
          this.#flushMove(events)
          this.#handle(events.splice(0))
          if (raw.type === 'imecommit') this.#text.commit(raw.key ?? '')
          else if (raw.type === 'imepreedit') this.#text.preedit(raw.key ?? '')
          else this.#text.deleteSurrounding(raw.x ?? 0, raw.y ?? 0)
          continue
        }
        if (raw.type === 'pointermove') {
          if (this.#moves.length && !this.#moves[this.#moves.length - 1]!.pen !== !raw.pen) this.#flushMove(events)
          const moves = this.#moves
          const last = moves[moves.length - 1]
          if (last && moves.length >= Host.MOVES_KEPT) {
            moves[moves.length - 1] = last.deltaX !== undefined && raw.deltaX !== undefined ? { ...raw, deltaX: last.deltaX + raw.deltaX, deltaY: (last.deltaY ?? 0) + (raw.deltaY ?? 0) } : raw
          } else moves.push(raw)
          continue
        }
        this.#flushMove(events)
        const event = this.#shellInput.normalize(raw)
        if (event) events.push(event)
      }
      this.#handle(events)
    }
    if (this.#moves.length && !this.#moveFrame && (this.#buttons || this.#drag.active || this.#page.input.movesWanted())) {
      this.#moveFrame = true
      surface.requestFrame()
    }
  }

  #flushMove(events: ShellEvent[]): void {
    this.#moveFrame = false
    const moves = this.#moves
    if (!moves.length) return
    this.#moves = []
    const last = moves[moves.length - 1]!
    const deltas = moves.filter((m) => m.deltaX !== undefined)
    const merged = deltas.length && last.deltaX !== undefined ? { ...last, deltaX: deltas.reduce((sum, m) => sum + m.deltaX!, 0), deltaY: deltas.reduce((sum, m) => sum + (m.deltaY ?? 0), 0) } : last
    const event = this.#shellInput.normalize(merged)
    if (event?.type !== 'pointermove') return
    const samples = moves.map((m) => ({ x: m.x ?? 0, y: m.y ?? 0, movement: m.deltaX === undefined ? undefined : ([m.deltaX, m.deltaY ?? 0] as const), time: m.stamp, pen: m.pen }))
    events.push({ ...event, samples })
  }

  close(): void {
    this.#text.close()
  }

  static hook(host: { onTaskEnd(fn: () => void): void; setReporter(fn: Reporter): void }, page: WebInternals): void {
    host.onTaskEnd(() => page.endTask())
    host.setReporter((error, promise, at) => {
      if (promise) page.unhandledRejection(promise, error)
      else page.reportError(error, at)
    })
  }

  static lost(reason: string | undefined): WindowGrabLostEvent['reason'] {
    return reason === 'esc' || reason === 'other_window' || reason === 'focus_lost' ? reason : 'denied'
  }

  static report(error: unknown): void {
    const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
    Log.write(Level.Error, 'acde_host', `${Host.label ? `[${Host.label}] ` : ''}page error: ${text.split('\n').slice(0, 6).join('\n  ')}`)
  }
}
