import { DOMException } from '../core/exception'
import { Event, fire } from '../core/event'
import { constants, getters, host, tag } from '../core/host'
import { fetch, net } from '../core/net'
import { URL } from '../core/url'
import { mocked } from '../core/observe'
import { audioNative, mediaEvents } from '../audio/index'
import { NodeType, type AudioNative, type MediaStatus } from '../native'
import { RemoteLoad, remoteTarget } from '../media/remote'
import { origins } from './canvas/origin'
import { MediaStream, trackFeeds, trackSource, watchTrack, type MediaStreamTrack } from '../media/stream'
import { ATTRIBUTE_CHANGED, parsedHooks, setAttribute, type Element } from './element'
import { clonedHooks, type Node } from './node'
import { frames, loads, resolveUrl } from './env'
import { deliverSheet, HTMLElement, register } from './html'
import { metricGetters, metricsOf } from './layout'
import { bool, long, nullable, string, url } from './reflect'
import { dom, existing, ID, lifecycle, wrap, inner } from './realm'

const loading = new Map<number, Element | undefined>()

const enum ImageState {
  Loading = 0,
  Loaded = 1,
  Failed = 2,
  NoSource = 3,
}

export class HTMLImageElement extends HTMLElement {
  #state(): Float64Array {
    return dom.imageState(this[ID])
  }

  get naturalWidth(): number {
    return Math.round(this.#state()[0] ?? 0)
  }

  get naturalHeight(): number {
    return Math.round(this.#state()[1] ?? 0)
  }

  get complete(): boolean {
    if (!dom.getAttribute(this[ID], 'src') && !dom.getAttribute(this[ID], 'srcset')) return true
    return this.#state()[2] !== ImageState.Loading
  }

  get currentSrc(): string {
    const src = dom.getAttribute(this[ID], 'src')
    return src ? resolveUrl(src) : ''
  }

  get width(): number {
    const m = metricsOf(this[ID])
    if (m) return m.offsetWidth
    const attr = parseInt(dom.getAttribute(this[ID], 'width') ?? '', 10)
    return Number.isNaN(attr) ? this.naturalWidth : attr
  }
  set width(value: number) {
    setAttribute(this, 'width', String(Math.trunc(Number(value)) || 0))
  }

  get height(): number {
    const m = metricsOf(this[ID])
    if (m) return m.offsetHeight
    const attr = parseInt(dom.getAttribute(this[ID], 'height') ?? '', 10)
    return Number.isNaN(attr) ? this.naturalHeight : attr
  }
  set height(value: number) {
    setAttribute(this, 'height', String(Math.trunc(Number(value)) || 0))
  }

  decode(): Promise<void> {
    return new Promise((resolve, reject) => {
      const settle = () => {
        const state = this.#state()[2]
        if (state === ImageState.Loaded) resolve()
        else reject(new DOMException('The source image cannot be decoded.', 'EncodingError'))
      }
      if (this.complete && dom.getAttribute(this[ID], 'src')) return settle()
      if (!dom.getAttribute(this[ID], 'src')) return reject(new DOMException('The source image cannot be decoded.', 'EncodingError'))
      const done = () => {
        this.removeEventListener('load', done)
        this.removeEventListener('error', done)
        settle()
      }
      this.addEventListener('load', done)
      this.addEventListener('error', done)
    })
  }

  override [ATTRIBUTE_CHANGED](name: string, value: string | null, changed = true): void {
    super[ATTRIBUTE_CHANGED](name, value, changed)
    // setting src fetches the image again (even to the value it has), and so does changing crossorigin (set to another
    // value, or removed) while there is a src: the native side does exactly the same (blitz `set_attribute_inner`)
    // an empty src ends at once in an error (it waits for that report too); removing src drops the attempt in flight
    // with no event, so nothing is waited for any more
    if (name === 'src' && value === null) loading.delete(this[ID])
    const fetches = name === 'crossorigin' ? changed && !!dom.getAttribute(this[ID], 'src') : name === 'src' ? value !== null : name === 'srcset' && !!value
    if (fetches) {
      loading.set(this[ID], this)
      frames.request()
    }
  }
}
url(HTMLImageElement.prototype, 'src')
for (const name of ['alt', 'srcset', 'sizes', 'useMap', 'decoding', 'loading', 'fetchPriority', 'name', 'align', 'border', 'longDesc', 'lowsrc']) string(HTMLImageElement.prototype, name, name.toLowerCase())
nullable(HTMLImageElement.prototype, 'crossOrigin', 'crossorigin')
string(HTMLImageElement.prototype, 'referrerPolicy', 'referrerpolicy')
bool(HTMLImageElement.prototype, 'isMap', 'ismap')
long(HTMLImageElement.prototype, 'hspace', 0)
long(HTMLImageElement.prototype, 'vspace', 0)
metricGetters(HTMLImageElement.prototype, { x: 'offsetLeft', y: 'offsetTop' })
register(HTMLImageElement, 'img')

export function deliverLoads(done: Uint32Array = dom.takeLoaded()): boolean {
  for (let i = 0; i < done.length; i++) {
    const id = done[i]!
    if (!loading.has(id) && dom.localName(id) === 'link') {
      deliverSheet(id)
      continue
    }
    const held = loading.get(id) ?? (existing(id) as Element | undefined)
    const state = dom.imageState(id)[2]
    if (state === ImageState.Loading) {
      loading.set(id, held)
      continue
    }
    loading.delete(id)
    if (state === ImageState.NoSource) continue
    const target = held ?? wrap<Element>(id)
    if (!target) continue
    fire(target, new Event(state === ImageState.Loaded ? 'load' : 'error'))
  }
  return loading.size > 0
}
loads.deliver = () => {
  if (deliverLoads()) frames.request()
}

export { HTMLCanvasElement } from './canvas/element'
export { HTMLIFrameElement } from './iframe/element'

export class MediaError {
  constructor(readonly code: number, readonly message: string) {}
}
constants(MediaError, { MEDIA_ERR_ABORTED: 1, MEDIA_ERR_NETWORK: 2, MEDIA_ERR_DECODE: 3, MEDIA_ERR_SRC_NOT_SUPPORTED: 4 })
tag(MediaError)

const playingMedia = new Map<number, HTMLMediaElement>()
const closedMedia = new FinalizationRegistry<number>((id) => audioNative()?.closeMedia(id))
const PLAYABLE = /^audio\/(wav|wave|x-wav|vnd\.wave|mpeg|mp3|x-mp3|mpeg3|ogg|vorbis|x-vorbis|flac|x-flac|aac|aacp|x-aac|mp4|m4a|x-m4a)$/i
let nextMedia = 1 << 24

export function playableType(type: string, video: boolean): boolean {
  const [mime = '', ...params] = String(type).split(';').map((s) => s.trim())
  if (video && audioNative()?.videoTypes.includes(mime.toLowerCase())) return true
  if (!PLAYABLE.test(mime)) return false
  const codecs = params.find((p) => /^codecs\s*=/i.test(p))
  return !(codecs && /opus|webm|alac|ac-?3|ec-?3/i.test(codecs))
}
const PLAYS = Symbol('plays')
const ENDED = Symbol('ended')
const OPEN = Symbol('open')
const OPEN_FILE = Symbol('open file')
const RUNNING = Symbol('running')
const SEEKED = Symbol('seeked')
const RESET = Symbol('reset')
const CREATED = Symbol('created')
const OPENED = Symbol('opened')
const SHOWS = Symbol('shows')
const STREAMS = Symbol('streams')
const PROGRESS_MS = 350
const STALLED_MS = 3000
const WATCH_MS = 250
const SEEK_POLL_MS = 16

type Opened = { duration: number; width?: number; height?: number }

function rangesOf(list: readonly (readonly [number, number])[]): { length: number; start(index: number): number; end(index: number): number } {
  const at = (index: number, side: 0 | 1): number => {
    const range = list[Number(index) >>> 0]
    if (!range) throw new DOMException(`The index provided (${index}) is greater than or equal to the maximum bound (${list.length}).`, 'IndexSizeError')
    return range[side]
  }
  return { length: list.length, start: (index) => at(index, 0), end: (index) => at(index, 1) }
}

const timeRanges = (end: number) => rangesOf(end > 0 ? [[0, end]] : [])

function ownOrigin(url: string): boolean {
  try {
    return new URL(url).origin === new URL(net.base()).origin
  } catch {
    return false
  }
}

function bufferedTimes(status: MediaStatus, duration: number): [number, number][] {
  const out: [number, number][] = []
  for (let i = 0; i + 1 < status.spans.length; i += 2) {
    const start = (status.spans[i]! / status.length) * duration
    const end = Math.min(duration, (status.spans[i + 1]! / status.length) * duration)
    const last = out[out.length - 1]
    if (last && start <= last[1]) last[1] = Math.max(last[1], end)
    else if (end > start) out.push([start, end])
  }
  return out
}

export class HTMLMediaElement extends HTMLElement {
  declare loop: boolean
  declare autoplay: boolean
  defaultPlaybackRate = 1
  preservesPitch = true
  #media = 0
  #opening = 0
  #suspended = false
  #object: MediaStream | null = null
  #streamSources: [number, number] = [0, 0]
  #unwatch: (() => void)[] = []
  #audioEnabled = true
  #generation = 0
  #loading = false
  #ready = 0
  #network = 0
  #error: MediaError | null = null
  #paused = true
  #ended = false
  #duration = NaN
  #position = 0
  #volume = 1
  #muted: boolean | null = null
  #rate = 1
  #pending: { resolve: () => void; reject: (e: unknown) => void }[] = []
  #timer = 0
  #remote: RemoteLoad | null = null
  #watch = 0
  #seeking = false
  #seeks = 0

  #emit(type: string): void {
    host.setTimer(0, () => fire(this, new Event(type)))
  }

  [PLAYS](): boolean {
    return true
  }

  [OPEN](native: AudioNative, media: number, bytes: Uint8Array): Promise<Opened> {
    return native.openMedia(media, bytes)
  }

  [OPEN_FILE](native: AudioNative, media: number, url: string): Promise<Opened> | null {
    return native.openMedia(media, url)
  }

  [OPENED](_media: number, _info: Opened, _fresh: boolean): void {}

  [SHOWS](): boolean {
    return false
  }

  [STREAMS](native: AudioNative): boolean {
    return typeof native.openRemote === 'function'
  }

  get srcObject(): MediaStream | null {
    return this.#object
  }
  set srcObject(value: MediaStream | null) {
    if (value !== null && !(value instanceof MediaStream)) throw new TypeError("Failed to set the 'srcObject' property on 'HTMLMediaElement': The provided value is not of type 'MediaStream'.")
    this.#object = value
    this.#load()
  }

  [RUNNING](_media: number, _running: boolean): void {}

  [SEEKED](_media: number): void {}

  [RESET](): void {}

  [CREATED](): void {
    if (this.#network === 0 && !this.#loading && !this.#media && this.#source()) this.#load()
  }

  #source(): string {
    const src = dom.getAttribute(this[ID], 'src')
    if (src) return resolveUrl(src)
    const url = this.querySelector('source[src]')?.getAttribute('src')
    return url ? resolveUrl(url) : ''
  }

  #settle(error: unknown | null): void {
    const pending = this.#pending
    this.#pending = []
    for (const p of pending) error ? p.reject(error) : p.resolve()
  }

  #gain(): number {
    return this.muted || !this.#audioEnabled ? 0 : this.#volume
  }

  #load(wanted = false): void {
    const native = audioNative()
    const generation = ++this.#generation
    this.#suspended = false
    if (this.#media) {
      native?.closeMedia(this.#media)
      closedMedia.unregister(this)
      playingMedia.delete(this.#media)
      this[RUNNING](this.#media, false)
      this.#media = 0
    }
    if (this.#opening) native?.closeMedia(this.#opening)
    this.#opening = 0
    this.#stopRemote()
    origins.mediaOpened(this, false)
    this[RESET]()
    if (this.#network !== 0) this.#emit('emptied')
    this.#ready = 0
    this.#ended = false
    this.#duration = NaN
    this.#position = 0
    this.#seeking = false
    this.#seeks++
    this.#error = null
    this.#stopTimer()
    for (const stop of this.#unwatch.splice(0)) stop()
    this.#audioEnabled = true
    const stream = this.#object
    const url = stream ? '' : this.#source()
    if (!stream && (!url || !this[PLAYS]())) {
      this.#network = url ? 3 : 0
      this.#loading = false
      return
    }
    this.#emit('loadstart')
    if (!stream && !wanted && !this.autoplay && dom.getAttribute(this[ID], 'preload')?.trim().toLowerCase() === 'none') {
      this.#network = 1
      this.#loading = false
      this.#suspended = true
      this.#emit('suspend')
      return
    }
    this.#fetch(generation, url)
  }

  #fetch(generation: number, url: string): void {
    const native = audioNative()
    this.#suspended = false
    this.#network = 2
    this.#loading = true
    const fail = (code: number, message: string) => {
      if (generation !== this.#generation) return
      if (this.#remote) native?.closeMedia(media)
      this.#stopRemote()
      this.#opening = 0
      this.#loading = false
      this.#network = 3
      this.#error = new MediaError(code, message)
      this.#emit('error')
      this.#settle(new DOMException(`The element has no supported sources: ${message}`, 'NotSupportedError'))
    }
    if (!native) return fail(4, 'Media playback is not supported')
    const media = nextMedia++
    this.#opening = media
    const opened = (info: Opened) => {
      if (generation !== this.#generation) return native.closeMedia(media)
      this.#opening = 0
      this.#media = media
      origins.mediaOpened(this, true)
      closedMedia.register(this, media, this)
      this.#loading = false
      this.#network = this.#remote ? 2 : 1
      this.#ready = 4
      this.#duration = info.duration
      this[OPENED](media, info, true)
      native.media(media, 3, this.#gain())
      if (this.loop) native.media(media, 4, 1)
      if (this.#rate !== 1) native.media(media, 5, this.#rate)
      if (this.#position > 0 && !this.#object) {
        native.media(media, 2, this.#position)
        this[SEEKED](media)
      }
      for (const type of ['durationchange', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough']) this.#emit(type)
      if (!this.#paused) this.#start()
      else if (this.autoplay) void this.play().catch(() => {})
    }
    const stream = this.#object
    if (stream) {
      let info: Opened
      try {
        info = this.#openStream(native, media, stream)
      } catch (error) {
        return fail(4, String((error as Error)?.message ?? error))
      }
      host.setTimer(0, () => opened(info))
      return
    }
    const mock = mocked('fetch', 'GET', url)
    const file = mock || !ownOrigin(url) ? null : this[OPEN_FILE](native, media, url)
    if (file) {
      file.then(opened, (error: unknown) => fail(4, String((error as Error)?.message ?? error)))
      return
    }
    // Media is always fetched in CORS mode, so every frame is CORS-approved and the canvas may read it; the
    // attribute only picks the credentials (`use-credentials` sends them, absent / "" / anything else does not).
    const credentials = dom.getAttribute(this[ID], 'crossorigin')?.trim().toLowerCase() === 'use-credentials' ? 'include' : 'same-origin'
    const target = !mock && this[STREAMS](native) ? remoteTarget(url) : null
    if (target && native.openRemote) {
      const load = new RemoteLoad(native, media, url, target, credentials)
      this.#remote = load
      let started: Promise<Opened>
      try {
        started = native.openRemote(media, this[ID], load.onRequest, !this[SHOWS]())
      } catch (error) {
        return fail(4, String((error as Error)?.message ?? error))
      }
      this.#watchNetwork(generation, media)
      started.then(opened, (error: unknown) => {
        const network = native.mediaStatus?.(media)?.error
        fail(network ? 2 : 4, network ?? String((error as Error)?.message ?? error))
      })
      return
    }
    fetch(url, { credentials })
      .then((response) => (response.ok ? response.arrayBuffer() : Promise.reject(new Error(`HTTP ${response.status}`))))
      .then(
        (bytes) => {
          if (generation !== this.#generation) return
          return this[OPEN](native, media, new Uint8Array(bytes)).then(opened, (error: unknown) => fail(4, String((error as Error)?.message ?? error)))
        },
        (error: unknown) => fail(2, String((error as Error)?.message ?? error)),
      )
  }

  #stopRemote(): void {
    this.#remote?.close()
    this.#remote = null
    if (this.#watch) host.clearTimer(this.#watch)
    this.#watch = 0
  }

  #watchNetwork(generation: number, media: number): void {
    const native = audioNative()
    let reported = 0
    let progressAt = -Infinity
    let changedAt = host.now()
    let seen = 0
    let stalled = false
    const tick = (): void => {
      this.#watch = 0
      if (generation !== this.#generation || !this.#remote || !native?.mediaStatus) return
      const status = native.mediaStatus(media)
      if (!status) return
      const now = host.now()
      if (status.received > seen) {
        seen = status.received
        changedAt = now
        stalled = false
      }
      const progress = (): void => {
        if (seen <= reported) return
        reported = seen
        progressAt = now
        this.#emit('progress')
      }
      if (status.error && this.#media) return this.#networkError(status.error)
      if (now - progressAt >= PROGRESS_MS) progress()
      if (this.#network === 2 && !status.fetching && this.#media) {
        progress()
        this.#network = 1
        this.#emit('suspend')
      } else if (this.#network === 1 && status.fetching) {
        this.#network = 2
      }
      if (this.#network === 2 && !stalled && now - changedAt >= STALLED_MS) {
        stalled = true
        this.#emit('stalled')
      }
      if (this.#media && status.waiting && this.#ready > 2) {
        this.#ready = 2
        this.#emit('waiting')
      } else if (this.#media && !status.waiting && this.#ready === 2) {
        this.#ready = 4
        for (const type of ['canplay', 'canplaythrough']) this.#emit(type)
        if (!this.#paused) this.#emit('playing')
      }
      const idle = this.#media && this.#paused && this.#network === 1 && this.#ready === 4
      if (!idle) this.#watch = host.setTimer(WATCH_MS, tick)
    }
    this.#watch = host.setTimer(WATCH_MS, tick)
  }

  #rewatch(): void {
    if (this.#remote && this.#media && !this.#watch) this.#watchNetwork(this.#generation, this.#media)
  }

  #networkError(message: string): void {
    this.#stopRemote()
    this.#network = 1
    this.#error = new MediaError(2, message)
    this.#emit('error')
  }

  #openStream(native: AudioNative, media: number, stream: MediaStream): Opened {
    const video = this[SHOWS]() ? stream.getVideoTracks().find((t) => t.readyState === 'live') : undefined
    const audio = stream.getAudioTracks().find((t) => t.readyState === 'live')
    if (!video && !audio) throw new Error('the MediaStream has no live track')
    this.#streamSources = [video ? trackSource(video) : 0, audio ? trackSource(audio) : 0]
    const info = native.openStream(media, video ? this[ID] : 0, this.#streamSources[0], this.#streamSources[1])
    this.#audioEnabled = audio?.enabled ?? true
    if (video && !video.enabled) native.streamEnabled(media, false)
    for (const track of [video, audio]) if (track) this.#unwatch.push(watchTrack(track, (t) => this.#trackChanged(t)))
    const feeding = video && trackFeeds.element(video)
    if (feeding) this.#unwatch.push(feeding)
    return info
  }

  #trackChanged(track: MediaStreamTrack): void {
    const native = audioNative()
    const stream = this.#object
    if (!native || !stream || !this.#media) return
    if (track.readyState === 'ended') {
      if (stream.active) this.#restream()
      else this[ENDED]()
      return
    }
    const video = track.kind === 'video'
    if (trackSource(track) !== this.#streamSources[video ? 0 : 1]) return this.#restream()
    if (video) native.streamEnabled(this.#media, track.enabled)
    else {
      this.#audioEnabled = track.enabled
      native.media(this.#media, 3, this.#gain())
    }
  }

  #restream(): void {
    const native = audioNative()
    const stream = this.#object
    if (!native || !stream || !this.#media) return
    const old = this.#media
    native.closeMedia(old)
    closedMedia.unregister(this)
    playingMedia.delete(old)
    this[RUNNING](old, false)
    for (const stop of this.#unwatch.splice(0)) stop()
    const media = nextMedia++
    let info: Opened
    try {
      info = this.#openStream(native, media, stream)
    } catch {
      this.#media = 0
      this[ENDED]()
      return
    }
    this.#media = media
    closedMedia.register(this, media, this)
    this[OPENED](media, info, false)
    native.media(media, 3, this.#gain())
    if (!this.#paused) this.#start(false)
  }

  #start(announce = true): void {
    const native = audioNative()
    if (!native || !this.#media) return
    native.media(this.#media, 0, 0)
    playingMedia.set(this.#media, this)
    this[RUNNING](this.#media, true)
    if (announce) this.#emit('playing')
    this.#settle(null)
    this.#stopTimer()
    const tick = () => {
      this.#timer = host.setTimer(250, tick)
      this.#emit('timeupdate')
    }
    this.#timer = host.setTimer(250, tick)
  }

  #stopTimer(): void {
    if (this.#timer) host.clearTimer(this.#timer)
    this.#timer = 0
  }

  [ENDED](): void {
    playingMedia.delete(this.#media)
    this[RUNNING](this.#media, false)
    this.#stopTimer()
    this.#ended = true
    this.#emit('timeupdate')
    if (!this.#paused) {
      this.#paused = true
      this.#emit('pause')
    }
    this.#emit('ended')
  }

  get paused(): boolean {
    return this.#paused
  }
  get ended(): boolean {
    return this.#ended && !this.loop
  }
  get duration(): number {
    return this.#duration
  }
  get readyState(): number {
    return this.#ready
  }
  get networkState(): number {
    return this.#network
  }
  get error(): MediaError | null {
    return this.#error
  }
  get currentSrc(): string {
    if (this.#object) return ''
    return this.#ready > 0 || this.#loading ? this.#source() : ''
  }

  get currentTime(): number {
    const native = audioNative()
    return native && this.#media ? native.mediaTime(this.#media) : this.#position
  }
  set currentTime(value: number) {
    const t = Number(value)
    if (!Number.isFinite(t)) throw new TypeError("Failed to set the 'currentTime' property on 'HTMLMediaElement': The provided double value is non-finite.")
    if (this.#object) return
    this.#position = Math.max(0, t)
    this.#ended = false
    if (this.#media) {
      audioNative()?.media(this.#media, 2, this.#position)
      this.#rewatch()
      this[SEEKED](this.#media)
      this.#seek(this.#media)
    }
  }
  #seek(media: number): void {
    const native = audioNative()
    const seek = ++this.#seeks
    this.#seeking = true
    this.#emit('seeking')
    const settle = (): void => {
      if (seek !== this.#seeks || media !== this.#media) return
      if (native?.mediaSeeked && !native.mediaSeeked(media)) {
        host.setTimer(SEEK_POLL_MS, settle)
        return
      }
      this.#seeking = false
      this.#emit('timeupdate')
      this.#emit('seeked')
    }
    host.setTimer(0, settle)
  }

  get seeking(): boolean {
    return this.#seeking
  }

  fastSeek(time: number): void {
    this.currentTime = time
  }

  get volume(): number {
    return this.#volume
  }
  set volume(value: number) {
    const v = Number(value)
    if (!Number.isFinite(v)) throw new TypeError("Failed to set the 'volume' property on 'HTMLMediaElement': The provided double value is non-finite.")
    if (v < 0 || v > 1) throw new DOMException(`Failed to set the 'volume' property on 'HTMLMediaElement': The volume provided (${v}) is outside the range [0, 1].`, 'IndexSizeError')
    if (v === this.#volume) return
    this.#volume = v
    if (this.#media) audioNative()?.media(this.#media, 3, this.#gain())
    this.#emit('volumechange')
  }

  get muted(): boolean {
    return this.#muted ?? dom.hasAttribute(this[ID], 'muted')
  }
  set muted(value: boolean) {
    const muted = !!value
    if (muted === this.muted) {
      this.#muted = muted
      return
    }
    this.#muted = muted
    if (this.#media) audioNative()?.media(this.#media, 3, this.#gain())
    this.#emit('volumechange')
  }

  get playbackRate(): number {
    return this.#rate
  }
  set playbackRate(value: number) {
    const rate = Number(value)
    if (!Number.isFinite(rate)) throw new TypeError("Failed to set the 'playbackRate' property on 'HTMLMediaElement': The provided double value is non-finite.")
    this.#rate = rate
    if (this.#media) audioNative()?.media(this.#media, 5, rate)
    this.#emit('ratechange')
  }

  get buffered(): ReturnType<typeof rangesOf> {
    const known = this.#media && Number.isFinite(this.#duration) ? this.#duration : 0
    const status = this.#remote && known > 0 ? audioNative()?.mediaStatus?.(this.#media) : null
    if (!status || !(status.length > 0)) return timeRanges(known)
    return rangesOf(bufferedTimes(status, known))
  }
  get seekable(): ReturnType<typeof rangesOf> {
    return timeRanges(this.#media && Number.isFinite(this.#duration) ? this.#duration : 0)
  }
  get played(): ReturnType<typeof rangesOf> {
    return timeRanges(0)
  }

  play(): Promise<void> {
    if (!this[PLAYS]()) return Promise.reject(new DOMException('Video playback is not supported', 'NotSupportedError'))
    if (!audioNative()) return Promise.reject(new DOMException('Media playback is not supported', 'NotSupportedError'))
    if (this.#error?.code === 4 || this.#error?.code === 2) return Promise.reject(new DOMException(`The element has no supported sources: ${this.#error.message}`, 'NotSupportedError'))
    if (!this.#media && !this.#loading) {
      const url = this.#object ? '' : this.#source()
      if (!url && !this.#object) return Promise.reject(new DOMException('The element has no supported sources.', 'NotSupportedError'))
      if (this.#suspended) this.#fetch(this.#generation, url)
      else this.#load(true)
    }
    if (this.ended) this.currentTime = 0
    const promise = new Promise<void>((resolve, reject) => this.#pending.push({ resolve, reject }))
    if (this.#paused) {
      this.#paused = false
      this.#emit('play')
      this.#rewatch()
      if (this.#media) this.#start()
    } else if (this.#media) {
      this.#settle(null)
    }
    return promise
  }

  pause(): void {
    if (this.#paused) return
    this.#paused = true
    if (this.#media) {
      audioNative()?.media(this.#media, 1, 0)
      playingMedia.delete(this.#media)
      this[RUNNING](this.#media, false)
    }
    this.#stopTimer()
    this.#emit('timeupdate')
    this.#emit('pause')
    this.#settle(new DOMException('The play() request was interrupted by a call to pause().', 'AbortError'))
  }

  load(): void {
    if (!this.#paused) {
      this.#paused = true
      this.#emit('pause')
    }
    this.#settle(new DOMException('The play() request was interrupted by a new load request.', 'AbortError'))
    this.#load()
  }

  canPlayType(type: string): string {
    return this[PLAYS]() && playableType(type, false) ? 'maybe' : ''
  }

  addTextTrack(): never {
    throw new DOMException('Text tracks are not supported', 'NotSupportedError')
  }

  override [ATTRIBUTE_CHANGED](name: string, value: string | null): void {
    super[ATTRIBUTE_CHANGED](name, value)
    if (name === 'src') this.load()
    else if (name === 'loop' && this.#media) audioNative()?.media(this.#media, 4, value === null ? 0 : 1)
  }
}
getters(HTMLMediaElement.prototype, { textTracks: () => [] })
url(HTMLMediaElement.prototype, 'src')
string(HTMLMediaElement.prototype, 'preload')
nullable(HTMLMediaElement.prototype, 'crossOrigin', 'crossorigin')
for (const name of ['autoplay', 'loop', 'controls']) bool(HTMLMediaElement.prototype, name)
bool(HTMLMediaElement.prototype, 'defaultMuted', 'muted')
constants(HTMLMediaElement, { NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3, HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4 })
tag(HTMLMediaElement)

mediaEvents.ended = (media) => playingMedia.get(media)?.[ENDED]()

function created(root: Node, withRoot: boolean): void {
  const type = inner(root, 'nodeType')
  if (type !== NodeType.Element && type !== NodeType.Document && type !== NodeType.DocumentFragment) return
  const id = root[ID]
  const ids = [...dom.querySelectorAll(id, 'video, audio')]
  if (withRoot && root instanceof HTMLMediaElement) ids.unshift(id)
  for (const media of ids) {
    const element = wrap<HTMLMediaElement>(media)
    if (element instanceof HTMLMediaElement) element[CREATED]()
  }
}
parsedHooks.push((container) => created(container, false))
clonedHooks.push((clone) => created(clone, true))
lifecycle.disconnected.push((node) => {
  if (!(node instanceof HTMLMediaElement)) return
  void Promise.resolve().then(() => {
    if (!node.isConnected) node.pause()
  })
})

const videos = new Map<number, HTMLVideoElement>()
const PRESENT = Symbol('present')

export function presentVideos(): boolean {
  if (videos.size === 0) return false
  let more = false
  for (const [media, video] of videos) more = video[PRESENT](media) || more
  return more
}

export class HTMLVideoElement extends HTMLMediaElement {
  #width = 0
  #height = 0
  #running = false
  #seeking = false
  #frames = 0

  get videoWidth(): number {
    return this.#width
  }

  get videoHeight(): number {
    return this.#height
  }

  getVideoPlaybackQuality(): object {
    return { totalVideoFrames: this.#frames, droppedVideoFrames: 0, corruptedVideoFrames: 0, creationTime: host.now() }
  }

  override [PLAYS](): boolean {
    return typeof audioNative()?.openVideo === 'function'
  }

  override [OPEN](native: AudioNative, media: number, bytes: Uint8Array): Promise<Opened> {
    return native.openVideo(media, this[ID], bytes)
  }

  override [OPEN_FILE](native: AudioNative, media: number, url: string): Promise<Opened> | null {
    return native.openVideo(media, this[ID], url)
  }

  override [OPENED](media: number, info: Opened, fresh: boolean): void {
    for (const [old, video] of videos) if (video === this) videos.delete(old)
    videos.set(media, this)
    if (fresh) {
      this.#frames = info.width ? 1 : 0
      this.#width = info.width ?? 0
      this.#height = info.height ?? 0
    } else {
      this.#resize(info.width ?? 0, info.height ?? 0)
    }
  }

  override [SHOWS](): boolean {
    return true
  }

  override [RUNNING](media: number, running: boolean): void {
    this.#running = running
    this.#want(media)
  }

  override [SEEKED](media: number): void {
    this.#seeking = true
    this.#want(media)
  }

  override [RESET](): void {
    for (const [media, video] of videos) if (video === this) videos.delete(media)
    this.#running = this.#seeking = false
    this.#frames = 0
    audioNative()?.clearVideo(this[ID])
    this.#width = this.#height = 0
  }

  [PRESENT](media: number): boolean {
    const native = audioNative()
    if (!native) return false
    const shown = native.present(media)
    if (shown > 0) {
      this.#frames++
      this.#seeking = false
    }
    if (shown === 2) {
      const [width, height] = native.videoSize(media)
      this.#resize(width, height)
    }
    return this.#running || this.#seeking
  }

  #want(media: number): void {
    if (videos.get(media) !== this) return
    if (this.#running || this.#seeking) frames.request()
  }

  #resize(width: number, height: number): void {
    if (width === this.#width && height === this.#height) return
    this.#width = width
    this.#height = height
    if (this.readyState > 0) host.setTimer(0, () => fire(this, new Event('resize')))
  }

  override canPlayType(type: string): string {
    return this[PLAYS]() && playableType(type, true) ? 'maybe' : ''
  }
}
for (const name of ['width', 'height']) long(HTMLVideoElement.prototype, name, 0)
url(HTMLVideoElement.prototype, 'poster')
bool(HTMLVideoElement.prototype, 'playsInline', 'playsinline')
register(HTMLVideoElement, 'video')

export class HTMLAudioElement extends HTMLMediaElement {}
register(HTMLAudioElement, 'audio')

