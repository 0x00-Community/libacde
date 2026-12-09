import { installCore, type CoreOptions } from './core/index'
import { describe, inspectHooks } from './core/console'
import { CustomEvent, ErrorEvent, Event, fire, PromiseRejectionEvent, type EventTarget, uncaughtError } from './core/event'
import { globals, host, KEY, report, setReport } from './core/host'
import { observer, type PageErrorKind } from './core/observe'
import { EventSource } from './core/net/eventsource'
import { Headers } from './core/net/headers'
import { fetch, moduleBytes, moduleSource, net, Request, Response } from './core/net'
import { installWorkers, Worker, workerFrames, type WorkersNative } from './core/worker'
import { installIframes, type IframesNative } from './dom/iframe/element'
import { WebSocket } from './core/net/websocket'
import { XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload } from './core/net/xhr'
import { loadResource, reportServed } from './core/resources'
import {
  CompressionStream,
  DecompressionStream,
  ReadableStream,
  ReadableStreamDefaultController,
  ReadableStreamDefaultReader,
  TextDecoderStream,
  TextEncoderStream,
  TransformStream,
  TransformStreamDefaultController,
  WritableStream,
  WritableStreamDefaultController,
  WritableStreamDefaultWriter,
} from './core/streams'
import { objectUrlOrigin, URL } from './core/url'
import { useCookieJar } from './core/backend'
import type { AudioNative, CaptureNative, CodecsNative, CookieNative, DomNative, ErrorPlace, GpuNative, HostNative, StorageNative } from './native'
import { installDevice, type DeviceNative } from './device'
import { installStorage, Storage } from './storage/webstorage'
import { idbTaskEnded, installIndexedDB } from './storage/idb/idb'
import { StorageManager } from './storage/manager'
import { installCaches } from './storage/cache'
import { contexts as gpuContexts, installGpu } from './gpu/index'
import { gpuFrames } from './gpu/frames'
import { installWebgl, webglContexts, type WebglNative } from './webgl/index'
import { installAudio } from './audio/index'
import { BlobEvent, MediaRecorder, useRecorderAudio } from './media/recorder/recorder'
import { installWebCodecs } from './media/webcodecs/index'
import { NodeType } from './native'
import { Animation, AnimationEffect, AnimationPlaybackEvent, AnimationTimeline, animate, animationsOf, DocumentTimeline, KeyframeEffect } from './dom/animation'
import { CanvasContext2d, CanvasGradient, CanvasPattern, canvases, OffscreenContext2d, Path2D, TextMetrics, type CanvasElement } from './dom/canvas'
import { ImageData } from './core/imagedata'
import { bitmaps, ImageBitmap, OffscreenCanvas } from './dom/bitmap'
import { canvasCapture, useElementSurfaces } from './dom/canvas/element'
import { CanvasCaptureMediaStreamTrack, captureCanvas, collectCanvasFrames, useCanvasCaptureNative } from './media/canvas-capture'
import { VideoColorSpace, VideoFrame, videoFrames } from './dom/videoframe'
import { CustomElementRegistry } from './dom/custom'
import * as editing from './dom/editing'
import { Document, DOMImplementation, DOMParser, documentState, FontFace, FontFaceSet, HTMLDocument, XMLDocument, XMLSerializer } from './dom/document'
import { Attr, DOMStringMap, DOMTokenList, Element, flags, LOCAL, NamedNodeMap } from './dom/element'
import { documentUrlWatch, env, frames, loads } from './dom/env'
import * as events from './dom/events'
import { activeHooks, focus } from './dom/focus'
import * as forms from './dom/forms'
import { DOMMatrix, DOMMatrixReadOnly, DOMPoint, DOMPointReadOnly, DOMQuad, DOMRect, DOMRectList, DOMRectReadOnly } from './dom/geometry'
import * as html from './dom/html'
import { createHtml, HTMLElement } from './dom/html'
import { Input } from './dom/input'
import { pointerLockLost, pointerLockSettled } from './dom/pointerlock'
import { UserActivation } from './dom/activation'
import * as media from './dom/media'
import { deliverLoads, presentVideos } from './dom/media'
import { cssEventsWanted, deliverCssEvents, onCssEventsWanted } from './dom/cssevents'
import { escape, lightDismiss } from './dom/popover'
import {
  InputDeviceInfo,
  installCapture,
  MediaDeviceInfo,
  MediaDevices,
  MediaStream,
  MediaStreamTrack,
  OverconstrainedError,
  Permissions,
  PermissionStatus,
} from './media/stream'
import { MutationObserver, MutationRecord } from './dom/mutation'
import { CDATASection, CharacterData, Comment, DocumentFragment, DocumentType, HTMLCollection, Node, NodeList, ProcessingInstruction, Text } from './dom/node'
import {
  deliverObservations, deliverResizes, IntersectionObserver, IntersectionObserverEntry, ResizeObserver, ResizeObserverEntry, watching,
} from './dom/observers'
import { loadedHooks, loadPage } from './dom/page'
import { appSchemes } from './core/schemes'
import {
  Navigation,
  NavigateEvent,
  NavigationActivation,
  NavigationCurrentEntryChangeEvent,
  NavigationDestination,
  NavigationHistoryEntry,
  NavigationPrecommitController,
  NavigationTransition,
  reloadDocument,
  beginNavigation,
  documentResource,
  dropDocumentResource,
  startSession,
  type SessionHandoff,
} from './dom/navigation'
import type { PostResource } from './dom/submission'
import { handedOver, outgoingOf, pickedOf, type Mode, type OutgoingFile } from './dom/picker'
import { AbstractRange, CaretPosition, getSelection, Range, Selection, StaticRange } from './dom/range'
import { bindDom, changed, documentId, dom, existing, idOf, moved, rootElementId, version, wrap, wrapperGroup, wrapperStats, inner } from './dom/realm'
import { attachShadow, shadowRootOf, ShadowRoot } from './dom/shadow'
import { CSS, CSSConditionRule, CSSCounterStyleRule, CSSGroupingRule, CSSMediaRule, CSSRule, CSSRuleList, CSSStyleDeclaration, CSSStyleRule, CSSStyleSheet, CSSSupportsRule, StyleSheetList } from './dom/style'
import * as svg from './dom/svg'
import { NodeFilter, NodeIterator, TreeWalker } from './dom/traversal'
import {
  Clipboard,
  ClipboardItem,
  framesPending,
  History,
  installWindow,
  Location,
  mediaChanged,
  MediaQueryList,
  Navigator,
  readViewport,
  runAnimationFrames,
  Screen,
  screenSize,
  ScreenOrientation,
  setNavigatorLanguages,
  setNavigatorStorage,
  VisualViewport,
  Window,
  WindowControlsOverlay,
  WindowControlsOverlayGeometryChangeEvent,
  type NavigatorOptions,
  type TitlebarArea,
} from './dom/window'
import { clockHandle, now as clockNow, type ClockRequest, type ClockState } from './core/clock'
import { markPaints } from './dom/paint'
import { adoptTimers, setPace, type Pace } from './core/timers'

export { hostTime, type ClockRequest, type ClockState } from './core/clock'
export type { Pace } from './core/timers'
export type { DeviceNative } from './device'
export type {
  AudioNative, CaptureNative, CodecsNative, CompressionNative, CookieNative, CryptoNative, DomNative, ErrorPlace, GpuNative, HostNative, Reporter, StorageAreaNative, StorageNative,
} from './native'
export type { WebglNative } from './webgl/index'
export type { WorkersNative } from './core/worker'
export type { OutgoingFile } from './dom/picker'
export type { PostResource } from './dom/submission'
export { allows, frameOf, type FrameDocument, type FrameSource, type IframesNative } from './dom/iframe/element'
export { installBackendTransport, type BackendTransport, type Header as BackendHeader, type HttpEvent, type WsEvent } from './core/backend'
export { NO_NETWORK } from './core/net'
export type { SessionHandoff } from './dom/navigation'
export { SEVERED, type OpenedPeer } from './dom/opened'
export { appSchemes, HOME_ORIGIN } from './core/schemes'
export { linePort, PORT_LIMIT, type LinePort, type PortLine } from './core/message'
export {
  observe,
  type ConsoleLevel,
  type DialogAnswer,
  type DialogEvent,
  type DialogType,
  type MockReply,
  type NetworkHeaders,
  type NetworkObserver,
  type Observer,
  type PageErrorKind,
  type RequestEvent,
  type RequestKind,
} from './core/observe'

export interface InstallOptions extends CoreOptions, NavigatorOptions {
  readonly url: string
  readonly storage?: StorageNative
  readonly cookies?: CookieNative
  readonly logNetwork?: boolean
  readonly gpu?: GpuNative
  readonly webgl?: WebglNative
  readonly audio?: AudioNative
  readonly codecs?: CodecsNative
  readonly capture?: CaptureNative
  readonly device?: DeviceNative
  readonly screen?: { width: number; height: number }
  readonly workers?: WorkersNative
  readonly iframes?: IframesNative
  readonly parentOrigin?: string
  readonly scripting?: boolean
  readonly opaqueOrigin?: boolean
  readonly sandbox?: readonly string[] | null
  readonly parentIsFrame?: boolean
  readonly session?: SessionHandoff | null
  /** the schemes the app's backend serves ([name, standard]): registered before the document's URL is parsed */
  readonly schemes?: readonly (readonly [string, boolean])[]
}

export interface WebInternals {
  readonly window: typeof globalThis
  readonly document: Document
  readonly input: Input
  readonly env: typeof env
  readonly editing: typeof editing
  readonly handles: Handles
  idOf(node: unknown): number
  nodeOf(id: number): unknown
  loadPage(source: string, contentType?: string): Promise<void>
  userAgentNavigate(url: string | null, history: 'push' | 'replace'): void
  documentResource(): PostResource | null
  dropDocumentResource(): void
  navigateFromOpener(url: string, history: 'auto' | 'replace'): void
  frame(time: number): void
  endTask(): void
  resize(): void
  mediaChanged(): void
  setLanguages(languages: { language?: string; languages?: readonly string[] }): void
  setScreen(size: { width: number; height: number }): void
  setVisible(visible: boolean): void
  setLifecycle(pace: Pace): void
  setActive(active: boolean): void
  setTitlebarArea(area: TitlebarArea | null): void
  onDragRegions(handler: (rects: Float64Array) => void): void
  clock(request: ClockRequest): Promise<ClockState> | ClockState
  reportError(error: unknown, at?: ErrorPlace): void
  unhandledRejection(promise: Promise<unknown>, reason: unknown): boolean
  pointerLock(change: 'granted' | 'denied' | 'lost'): void
  stats(): { strong: number; weak: number; orphans: number }
  wrapperGroup(id: number): { readonly root: number } | null
}

export interface Handles {
  of(entry: { readonly name: string; readonly path: string }, kind: 'file' | 'directory', mode: Mode): object
  picked(handle: unknown): { readonly name: string; readonly path: string; readonly kind: 'file' | 'directory'; readonly mode: Mode } | null
  transfer(transfer: object, file: object | null, handle: object): void
  outgoing(transfer: object): readonly OutgoingFile[]
}

let installed: WebInternals | null = null

function errorText(error: unknown): string {
  const e = error as { stack?: unknown; name?: unknown; message?: unknown } | null
  if (typeof e === 'object' && e !== null) {
    if (typeof e.stack === 'string' && e.stack) return e.stack
    if (typeof e.message === 'string') return `${typeof e.name === 'string' ? e.name : 'Error'}: ${e.message}`
  }
  return describe(error)
}

export function install(global: typeof globalThis, domNative: DomNative, hostNative: HostNative, options: InstallOptions): WebInternals {
  if (installed) throw new Error('acde-dom is installed in this context already')
  installCore(global, hostNative, { ...options, window: true })
  bindDom(domNative)
  useElementSurfaces()
  canvasCapture.stream = (canvas, frameRate) => captureCanvas(canvas, frameRate)
  useCanvasCaptureNative(options.audio)
  domNative.setLoader((id, url, destination, cors, served, cached, preload) => {
    if (served) return reportServed(url, destination, cached === true)
    loadResource(url, destination, cors, (body, opaque) => {
      domNative.loaded(id, body, opaque)
      if (destination === 'style' || preload) loads.expect()
    }, undefined, preload === true)
  })
  appSchemes.load(options.schemes ?? [])
  documentUrlWatch.changed = (href) => domNative.setBaseUrl(href)
  domNative.setBaseUrl(env.url)
  env.url = hostNative.parseUrl(options.url, null)?.href ?? options.url
  env.scripting = options.scripting ?? true
  env.opaqueOrigin = options.opaqueOrigin ?? false
  env.sandbox = options.sandbox ?? null
  env.parent = (options.parentOrigin ?? null) === null ? null : options.parentIsFrame ? 'frame' : 'top'
  objectUrlOrigin.value = new URL(env.url).origin
  net.base = () => env.url
  net.opaque = () => env.opaqueOrigin
  net.log = options.logNetwork ?? true
  readViewport()
  if (options.screen) Object.assign(screenSize, options.screen)

  const unhandled = (kind: PageErrorKind, error: unknown) => {
    host.reportError(error)
    observer?.error?.(kind, errorText(error))
  }
  let reporting = false
  const reportError = (error: unknown, at?: ErrorPlace) => {
    if (reporting) return unhandled('error', error)
    reporting = true
    try {
      if (fire(global as unknown as EventTarget, uncaughtError(error, at, env.url))) unhandled('error', error)
    } finally {
      reporting = false
    }
  }
  setReport(reportError)

  const document = wrap<Document>(documentId)!
  const input = new Input()
  useCookieJar(options.cookies)
  const { local, session } = installStorage(global as unknown as EventTarget, options.storage)
  const registry = new CustomElementRegistry()

  extendElements(input)
  const navigator = new Navigator(options)
  setNavigatorStorage(navigator, new StorageManager(KEY, options.storage))
  installWindow(global, {
    document,
    location: new Location(),
    history: new History(),
    navigator,
    screen: new Screen(),
    visualViewport: new VisualViewport(),
    localStorage: local,
    sessionStorage: session,
    customElements: registry,
    getSelection,
    parent: installIframes(global as unknown as EventTarget, options.iframes, options.parentOrigin ?? null),
  })
  startSession(options.session)
  globals(global, interfaces())
  globals(global, legacyFactories())
  globals(global, { fetch })
  globals(global, installIndexedDB(options.storage?.idb))
  globals(global, { StorageManager })
  globals(global, installCaches(options.storage?.caches))
  if (options.gpu) globals(global, installGpu(global, options.gpu, externalPixels))
  if (options.webgl) globals(global, installWebgl(options.webgl, () => frames.request()))
  if (options.audio) globals(global, installAudio(options.audio))
  useRecorderAudio(options.audio)
  globals(global, { MediaRecorder, BlobEvent })
  if (options.codecs) globals(global, installWebCodecs(options.codecs))
  installCapture(options.capture)
  installWorkers(options.workers)
  workerFrames.request = () => frames.request()
  globals(global, { Worker })
  installDevice(global, options.device)
  globals(global, { MediaStream, MediaStreamTrack, MediaDeviceInfo, InputDeviceInfo, OverconstrainedError, Permissions, PermissionStatus })
  inspectHooks.node = (value) => {
    if (!(value instanceof Node)) return null
    if (value instanceof Element) {
      const id = inner(value, 'id'), cls = inner(value, 'getAttribute').call(value, 'class')
      return `<${value[LOCAL]}${id ? `#${id}` : ''}${cls ? `.${cls.trim().split(/\s+/).join('.')}` : ''}>`
    }
    return inner(value, 'nodeType') === NodeType.Text ? `#text ${JSON.stringify((value as Text).data.slice(0, 40))}` : inner(value, 'nodeName')
  }

  let frameVersion = -1
  let resizedVersion = -1
  let dragRegions = (_rects: Float64Array): void => {}
  onCssEventsWanted(() => frames.request())
  loadedHooks.push(() => frames.request())
  host.setModuleSource?.(moduleSource)
  host.setModuleBytes?.(moduleBytes)
  inner(document, 'addEventListener').call(document, 'pointerdown', (event: Event) => lightDismiss(event.target as never), true)
  inner(document, 'addEventListener').call(document, 'keydown', (event: Event & { readonly key?: string }) => {
    if (event.key === 'Escape' && !event.defaultPrevented) escape()
  })

  const deliverScrolls = (scrolled: Uint32Array) => {
    if (scrolled.length === 0) return
    moved()
    const root = rootElementId()
    for (const id of scrolled) {
      if (id === root || id === documentId) fire(document, new Event('scroll', { bubbles: true }))
      else {
        let target = existing(id) as Element | undefined
        if (!target && flags.inlineHandlers && dom.hasAttribute(id, 'onscroll')) target = wrap<Element>(id)!
        if (target) fire(target, new Event('scroll'))
      }
    }
  }

  installed = {
    window: global,
    document,
    input,
    env,
    editing,
    handles: {
      of: handedOver,
      picked: pickedOf,
      transfer: (transfer, file, handle) => events.transferEntry(transfer as never, file as never, handle as never),
      outgoing: (transfer) => events.transferFiles(transfer as never).flatMap(({ file, handle }) => outgoingOf(file, handle) ?? []),
    },
    idOf,
    nodeOf: (id: number) => wrap(id),
    loadPage,
    userAgentNavigate(url, history) {
      if (url === null) reloadDocument({ user: 'browser UI' })
      else beginNavigation({ url, history, user: 'browser UI' })
    },
    documentResource,
    dropDocumentResource,
    navigateFromOpener(url, history) {
      beginNavigation({ url, history, user: 'none' })
    },
    frame() {
      frames.wanted = false
      let animating = false
      moved()
      const taken = dom.takeFrame(cssEventsWanted())
      try {
        deliverScrolls(taken.scrolled)
        if (taken.regions) dragRegions(taken.regions)
        animating = deliverCssEvents(taken.animation)
        if (framesPending() && !documentState.hidden && !documentState.suspended && !gpuFrames.behind()) runAnimationFrames(clockNow(), report)
        if (!documentState.hidden && !documentState.suspended) workerFrames.run(clockNow())
        deliverObservations()
      } catch (error) {
        report(error)
      }
      const loading = deliverLoads(taken.loaded)
      const playing = presentVideos()
      webglContexts.present()
      webglContexts.endTask()
      canvases.flush()
      gpuContexts.present()
      collectCanvasFrames(clockNow())
      frameVersion = version
      dom.commit()
      markPaints(clockNow())
      if ((framesWanted() && !documentState.hidden && !documentState.suspended) || loading || playing || animating) frames.request()
    },
    endTask() {
      idbTaskEnded()
      webglContexts.endTask()
      moved()
      if (version !== frameVersion && version !== resizedVersion) {
        resizedVersion = version
        deliverResizes()
      }
      canvases.flush()
      gpuContexts.present()
      collectCanvasFrames(clockNow())
      if (version !== frameVersion && (watching() || cssEventsWanted())) frames.request()
      dom.commit()
    },
    resize() {
      input.selects.close()
      readViewport()
      moved()
      changed()
      fire(global as unknown as EventTarget, new Event('resize'))
      fire((global as unknown as { visualViewport: EventTarget }).visualViewport, new Event('resize'))
      mediaChanged()
      if (watching()) frames.request()
    },
    mediaChanged,
    setLanguages(languages) {
      if (setNavigatorLanguages(navigator, languages)) fire(global as unknown as EventTarget, new Event('languagechange'))
    },
    setScreen(size) {
      Object.assign(screenSize, size)
    },
    setVisible(visible) {
      if (documentState.hidden === !visible) return
      if (!visible) input.selects.close()
      documentState.hidden = !visible
      fire(document, new Event('visibilitychange', { bubbles: true }))
      if (visible && framesWanted()) frames.request()
    },
    setLifecycle(next) {
      setPace(next)
      documentState.suspended = next !== 'running'
      if (!documentState.suspended && framesWanted()) frames.request()
    },
    setActive(active) {
      if (focus.windowActive === active) return
      if (!active) input.selects.close()
      focus.windowActive = active
      for (const hook of activeHooks) hook(focus.id, active)
      focus.revision++
      fire(global as unknown as EventTarget, new events.FocusEvent(active ? 'focus' : 'blur'))
    },
    setTitlebarArea(area) {
      WindowControlsOverlay.set(navigator.windowControlsOverlay, area)
    },
    onDragRegions(handler) {
      dragRegions = handler
    },
    clock: (request) => clockHandle(request, adoptTimers),
    reportError,
    unhandledRejection(promise, reason) {
      const event = new PromiseRejectionEvent('unhandledrejection', { promise, reason, cancelable: true })
      const missed = fire(global as unknown as EventTarget, event)
      if (missed) unhandled('rejection', reason)
      return missed
    },
    pointerLock(change) {
      if (change === 'lost') pointerLockLost()
      else pointerLockSettled(change === 'granted')
    },
    stats: wrapperStats,
    wrapperGroup,
  }
  return installed
}

function framesWanted(): boolean {
  return framesPending() || workerFrames.pending()
}

type Pixels = { width: number; height: number; rgba: Uint8Array }

function contextPixels(canvas: CanvasElement): Pixels | null {
  const { width, height } = canvas
  if (!width || !height || !canvases.has(canvas)) return null
  const rgba = canvases.pixels(canvas, 0, 0, width, height)
  return rgba && { width, height, rgba }
}

function externalPixels(source: unknown): Pixels | null {
  if (source instanceof ImageBitmap) return externalPixels(bitmaps.canvas(source))
  if (source instanceof OffscreenCanvas) return contextPixels(source)
  if (source instanceof VideoFrame) return externalPixels(videoFrames.canvas(source))
  if (source instanceof ImageData) {
    return { width: source.width, height: source.height, rgba: new Uint8Array(source.data.buffer, source.data.byteOffset, source.data.byteLength) }
  }
  if (source instanceof media.HTMLCanvasElement) {
    const webgl = webglContexts.pixels(source)
    if (webgl !== undefined) return webgl
    const gpu = gpuContexts.pixels(source)
    if (gpu !== undefined) return gpu
    return contextPixels(source as never)
  }
  const video = source instanceof media.HTMLVideoElement
  if (source instanceof media.HTMLImageElement || video) {
    const sized = source as unknown as { naturalWidth: number; naturalHeight: number; videoWidth: number; videoHeight: number }
    const [width, height] = video ? [sized.videoWidth, sized.videoHeight] : [sized.naturalWidth, sized.naturalHeight]
    if (!width || !height) return null
    const canvas = createHtml('canvas') as unknown as media.HTMLCanvasElement
    canvas.width = width
    canvas.height = height
    const context = canvas.getContext('2d') as CanvasContext2d | null
    if (!context) return null
    context.drawImage(source as never, 0, 0)
    return contextPixels(canvas as never)
  }
  return null
}

function extendElements(input: Input): void {
  const proto = Element.prototype as unknown as Record<string, unknown>
  Object.defineProperties(proto, {
    animate: {
      value(this: Element, keyframes: unknown, options?: number | Record<string, unknown>) {
        return animate(this, keyframes, options)
      },
      writable: true,
      configurable: true,
    },
    getAnimations: {
      value(this: Element, options?: { subtree?: boolean }) {
        return animationsOf(this, !!options?.subtree)
      },
      writable: true,
      configurable: true,
    },
    attachShadow: {
      value(this: Element, init: { mode?: string; delegatesFocus?: boolean }) {
        return attachShadow(this, init)
      },
      writable: true,
      configurable: true,
    },
    shadowRoot: { get(this: Element) { return shadowRootOf(this) }, enumerable: true, configurable: true },
    setPointerCapture: { value(this: Element, pointerId: number) { input.setPointerCapture(this, pointerId) }, writable: true, configurable: true },
    releasePointerCapture: { value(this: Element, pointerId: number) { input.releasePointerCapture(this, pointerId) }, writable: true, configurable: true },
    hasPointerCapture: { value(this: Element) { return input.capture === this }, writable: true, configurable: true },
  })
}

function legacyFactories(): Record<string, unknown> {
  const factory = (name: string, proto: object, make: (...args: any[]) => Element) => {
    const F = function (...args: unknown[]) {
      if (!new.target) throw new TypeError(`Failed to construct '${name}': Please use the 'new' operator.`)
      return make(...args)
    }
    Object.defineProperty(F, 'name', { value: name })
    F.prototype = proto
    return F
  }
  return {
    Image: factory('Image', media.HTMLImageElement.prototype, (width?: number, height?: number) => {
      const img = createHtml('img')
      if (width !== undefined) img.setAttribute('width', String(width))
      if (height !== undefined) img.setAttribute('height', String(height))
      return img
    }),
    Option: factory('Option', forms.HTMLOptionElement.prototype, (text?: string, value?: string, defaultSelected?: boolean, selected?: boolean) => {
      const option = createHtml('option') as unknown as forms.HTMLOptionElement
      if (text !== undefined) option.textContent = String(text)
      if (value !== undefined) option.setAttribute('value', String(value))
      if (defaultSelected) option.setAttribute('selected', '')
      if (selected) option.selected = true
      return option
    }),
    Audio: factory('Audio', media.HTMLAudioElement.prototype, (src?: string) => {
      const audio = createHtml('audio')
      audio.setAttribute('preload', 'auto')
      if (src !== undefined) audio.setAttribute('src', String(src))
      return audio
    }),
  }
}

function interfaces(): Record<string, unknown> {
  const out: Record<string, unknown> = {
    Window, Node, CharacterData, Text, CDATASection, Comment, ProcessingInstruction, DocumentType, DocumentFragment, ShadowRoot,
    Document, HTMLDocument, XMLDocument, Element, HTMLElement, Attr, NamedNodeMap, NodeList, HTMLCollection, DOMTokenList, DOMStringMap,
    CSSStyleDeclaration, CSSStyleSheet, CSSRule, CSSRuleList, CSSStyleRule, CSSGroupingRule, CSSConditionRule, CSSMediaRule, CSSSupportsRule, CSSCounterStyleRule, StyleSheetList, CSS,
    MutationObserver, MutationRecord, ResizeObserver, ResizeObserverEntry, IntersectionObserver, IntersectionObserverEntry,
    AbstractRange, Range, StaticRange, Selection, CaretPosition, TreeWalker, NodeIterator, NodeFilter,
    DOMParser, XMLSerializer, DOMImplementation, FontFace, FontFaceSet,
    DOMRect, DOMRectReadOnly, DOMRectList, DOMPoint, DOMPointReadOnly, DOMMatrix, DOMMatrixReadOnly, DOMQuad,
    SVGMatrix: DOMMatrix, SVGPoint: DOMPoint, SVGRect: DOMRect,
    CanvasRenderingContext2D: CanvasContext2d, CanvasGradient, CanvasPattern, Path2D, ImageData, TextMetrics, ImageBitmap, VideoFrame, VideoColorSpace,
    CanvasCaptureMediaStreamTrack,
    OffscreenCanvas, OffscreenCanvasRenderingContext2D: OffscreenContext2d,
    Animation, AnimationEffect, KeyframeEffect, AnimationTimeline, DocumentTimeline, AnimationPlaybackEvent,
    CustomElementRegistry, Location, History, Navigation, NavigationHistoryEntry, NavigationDestination, NavigationTransition, NavigationActivation,
    NavigateEvent, NavigationCurrentEntryChangeEvent, NavigationPrecommitController, Navigator, UserActivation, Screen, ScreenOrientation, VisualViewport, Storage, MediaQueryList, Clipboard,
    ClipboardItem, MediaDevices, WindowControlsOverlay, WindowControlsOverlayGeometryChangeEvent,
    Headers, Request, Response, XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload, WebSocket, EventSource,
    ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter,
    WritableStreamDefaultController, TransformStream, TransformStreamDefaultController, TextDecoderStream, TextEncoderStream,
    CompressionStream, DecompressionStream,
    CustomEvent, ErrorEvent,
  }
  for (const module of [events, forms, html, media, svg] as Record<string, unknown>[]) {
    for (const [name, value] of Object.entries(module)) {
      if (typeof value === 'function' && /^[A-Z]/.test(name) && value.prototype) out[name] = value
    }
  }
  delete out['HTMLOrSVGElementMixin']
  return out
}
