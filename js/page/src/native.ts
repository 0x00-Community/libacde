import type { OutgoingFile } from '@acde/dom'
import type { NativeAccessibility } from './contract'
import type { DragIcon, DragInput } from './dnd'
import type { TextInputArgs } from './ime'

export interface Modifiers {
  readonly shift?: boolean
  readonly ctrl?: boolean
  readonly alt?: boolean
  readonly meta?: boolean
}

export const WINDOW_EVENTS = [
  'window', 'windowopen', 'windowclose', 'windowtitle', 'windowstate',
  'windowactivate', 'windowparent', 'windowmenus', 'windowdialog', 'windowdialoggone', 'windowcrash', 'windowhang', 'windowresponsive',
  'windowattention', 'windowready', 'windowshow', 'windowgeometry', 'windowdesk', 'currentdesk',
] as const
export const windowsEventName = (type: string): string => (type !== 'window' && type.startsWith('window') ? type.slice('window'.length) : type)
export const WINDOWS_EVENT_NAMES: readonly string[] = WINDOW_EVENTS.map(windowsEventName)
type WindowEventType = (typeof WINDOW_EVENTS)[number]
export interface WindowEvent {
  readonly type: WindowEventType
  readonly window: number
  readonly [field: string]: unknown
}

export interface DialogNatives {
  token(): number
  wait(token: number): string | null
}

export type PanelEnd = 'parent-closed' | 'refused' | 'dismissed'

export type ShellEvent =
  | { type: 'frame'; time: number }
  | { type: 'panelmove'; id: number; x: number; y: number; width: number; height: number }
  | { type: 'panelended'; id: number; why: PanelEnd }
  | { type: 'pointermove' | 'pointerdown' | 'pointerup'; target?: number | null; x: number; y: number; button?: number; movement?: readonly [number, number]; modifiers?: Modifiers; time?: number; samples?: readonly PointerSample[]; pen?: PenState }
  | { type: 'pointerleave'; modifiers?: Modifiers }
  | { type: 'wheel'; target: number | null; x: number; y: number; deltaX: number; deltaY: number; modifiers?: Modifiers }
  | { type: 'keydown' | 'keyup'; key: string; code: string; keycode?: number; repeat?: boolean; modifiers?: Modifiers }
  | { type: 'resize'; width: number; height: number; scale: number }
  | { type: 'titlebararea'; area: readonly [number, number, number, number] | null }
  | DragInput
  | { type: 'dragend'; dropped: boolean }
  | { type: 'close' }
  | { type: 'exit' }

export interface PenState {
  readonly pressure: number
  readonly tangentialPressure: number
  readonly tiltX: number
  readonly tiltY: number
  readonly twist: number
  readonly eraser: boolean
}

export interface PointerSample {
  readonly x: number
  readonly y: number
  readonly movement?: readonly [number, number]
  readonly time?: number
  readonly pen?: PenState
}

export interface RawShellEvent {
  readonly type: string
  readonly time?: number
  readonly stamp?: number
  readonly window?: number
  readonly x?: number
  readonly y?: number
  readonly button?: number
  readonly deltaX?: number
  readonly deltaY?: number
  readonly code?: number
  readonly key?: string
  readonly title?: string
  readonly appId?: string
  readonly state?: string
  readonly previous?: string
  readonly width?: number
  readonly height?: number
  readonly scale?: number
  readonly parent?: number | null
  readonly mime?: readonly string[]
  readonly data?: Readonly<Record<string, string>>
  readonly files?: readonly string[]
  readonly pen?: PenState
}

export interface NativeSurface {
  readonly window: number
  readonly hosted?: boolean
  readonly hostControls?: boolean
  readonly minimizable?: boolean
  readonly contentOffset: readonly [number, number]
  setTitle(title: string): void
  setImeArea?(x: number, y: number, width: number, height: number): void
  readonly textInput?: boolean
  setTextInput?(...args: TextInputArgs): void
  pump(): RawShellEvent[]
  wait(): Promise<void>
  waitThen?(callback: () => void): void
  requestFrame(): void
  setClipboard(entries: readonly ClipboardBytes[], files?: readonly OutgoingFile[]): void
  clipboardTypes(): Promise<string[]>
  readClipboard(type: string): Promise<Uint8Array | null>
  startDrag(data: Record<string, string>, icon?: DragIcon, files?: readonly OutgoingFile[]): void
  requestMode(mode: 'free' | 'fixed' | 'pinned'): void
  requestState(state: 'normal' | 'minimized' | 'filled' | 'fullscreen'): void
  setGrabHint(x: number, y: number, width: number, height: number, edges: number): void
  setBackdrop(x: number, y: number, width: number, height: number, radius: number, blur: number, saturate: number, brightness: number, k: number): void
  requestActivate(): void
  setBounds?(x: number, y: number, width: number, height: number): void
  setSizeLimits?(minWidth: number, minHeight: number, maxWidth: number, maxHeight: number): void
  center?(): void
  setVisible?(visible: boolean): void
  setFrame?(...args: import('./windowframe.ts').FrameArgs): readonly [number, number]
  requestGrab(kind: 'pointer' | 'keyboard'): void
  readonly pointerLock?: boolean
  lockPointer?(on: boolean): void
  releaseGrab(kind: 'pointer' | 'keyboard'): void
  openPanel(
    id: number, token: bigint | string, x: number, y: number, width: number, height: number,
    exclusive?: boolean, userOnly?: boolean, popup?: boolean, parent?: number, kind?: number,
  ): boolean | undefined
  placePanel(id: number, x: number, y: number, width: number, height: number, ix: number, iy: number, iw: number, ih: number): void
  closePanel(id: number): void
  reservePanel?(id: number, edge: number, thickness: number): void
  setDoubleClick?(action: 'fill' | 'minimize' | 'none'): void
  setFrameTheme?(...args: number[]): void
  setWindowLook?(...args: number[]): void
  setMaterial?(name: string, options: object): string
  motion?(preset?: string): MotionWire | null
  setPageDark?(dark: boolean): void
}

export type SurfaceShape = Pick<NativeSurface, 'window' | 'hosted' | 'hostControls' | 'minimizable' | 'pointerLock' | 'textInput' | 'contentOffset'>

export type SurfaceNatives = Required<Omit<NativeSurface, keyof SurfaceShape>> & {
  claim(token: string, options: SurfaceFrame): SurfaceShape
}

export interface SurfaceFrame {
  readonly frame: number
  readonly overlay?: boolean
}

export interface SurfaceClock {
  now(): number
  clock(): number
}

export function claimSurface(n: SurfaceNatives, token: bigint | string, frame: SurfaceFrame, clock: SurfaceClock, beforeWait?: () => void): NativeSurface {
  const { claim, pump, wait, ...methods } = n
  const shape = claim(String(token), frame)
  return {
    ...methods,
    ...shape,
    pump: () => {
      const shift = clock.now() - clock.clock()
      return pump().map((event) => (event.stamp === undefined ? event : { ...event, stamp: event.stamp + shift }))
    },
    wait: () => {
      beforeWait?.()
      return wait()
    },
  }
}

export interface MotionWire {
  readonly preset: string
  readonly wire: number
  readonly duration: number
  readonly easing: string
}

export interface ClipboardBytes {
  readonly type: string
  readonly data: Uint8Array
}

export type Shell = Pick<NativeSurface, 'setClipboard' | 'clipboardTypes' | 'readClipboard' | 'setImeArea' | 'textInput' | 'setTextInput'>

export interface NativeDevToolsTarget {
  readonly id: string
  readonly kind: 'page' | 'service'
  readonly title: string
  readonly url: string
}

export interface NativeDevTools {
  open(): { readonly port: number } | null
  targets(targets: NativeDevToolsTarget[]): void
  reloading?(web: string): void
}

export interface Native {
  Shell: { broker(options?: { title?: string; icon?: string }): unknown; readonly hosted?: boolean }
  DevTools?: NativeDevTools
  Finder?: new () => object
  Appearance?: { open(): Promise<NativeAppearance> }
  Greetd?: NativeGreetd
  Accessibility?: { open(): Promise<NativeAccessibility> }
  DesktopBus?: {
    open(handler: (request: BusRequest) => unknown): NativeDesktopBus
    send(uris: string[], app?: string | null): Promise<void>
  }
}

interface NativeAppearance {
  dark(): Promise<boolean>
  watch(callback: (dark: boolean) => void): void
}

export interface GreetUser {
  readonly name: string
  readonly fullName: string
  readonly uid: number
}

interface NativeGreetd {
  available(): boolean
  users(): GreetUser[]
  login(user: string, password: string, cmd: string[], env: string[]): Promise<void>
}

interface BusRequest {
  readonly kind: 'folders' | 'items' | 'properties' | 'open'
  readonly uris: string[]
  readonly app: string
}

export interface NativeDesktopBus {
  readonly names: string[]
  close(): void
}

