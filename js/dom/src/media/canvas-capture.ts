import { DOMException } from '../core/exception'
import { illegal, KEY, report, tag } from '../core/host'
import { canvasVersions } from '../dom/canvas/surface'
import { VideoFrame, videoFrames } from '../dom/videoframe'
import type { AudioNative } from '../native'
import { MediaStream, MediaStreamTrack, sourceTracks, syntheticSource, trackFeeds, type TrackSource } from './stream'

interface CanvasLike {
  readonly width: number
  readonly height: number
}

type FrameSink = (frame: VideoFrame) => void

const FRAME_INTERVAL_SLACK = 0.8

interface Capture {
  readonly canvas: CanvasLike
  readonly frameRate: number | null
  readonly source: TrackSource
  version: number
  last: number
  requested: boolean
}

const captures = new Set<Capture>()
let native: AudioNative | null = null

export function useCanvasCaptureNative(audio: AudioNative | undefined): void {
  native = audio ?? null
  trackFeeds.element = feedElement
}

function feedElement(track: MediaStreamTrack): (() => void) | null {
  const capture = captureOf.get(track)
  const id = capture?.source.id
  if (!capture || !id || !native) return null
  const audio = native
  capture.requested = true
  return onVideoFrame(track, (frame) => {
    const pixels = videoFrames.rgba(frame)
    if (pixels) audio.pushFrame(id, new Uint8Array(pixels.data.buffer, pixels.data.byteOffset, pixels.data.byteLength), pixels.width, pixels.height)
  })
}
const sinks = new WeakMap<MediaStreamTrack, Set<FrameSink>>()
const captureOf = new WeakMap<MediaStreamTrack, Capture>()

export function onVideoFrame(track: MediaStreamTrack, sink: FrameSink): () => void {
  let set = sinks.get(track)
  if (!set) sinks.set(track, (set = new Set()))
  set.add(sink)
  return () => set.delete(sink)
}

export function canCapture(track: MediaStreamTrack): boolean {
  return captureOf.has(track) || track instanceof CanvasCaptureMediaStreamTrack
}

export class CanvasCaptureMediaStreamTrack extends MediaStreamTrack {
  readonly #capture: Capture

  constructor(token: unknown, capture: Capture) {
    illegal(token)
    super(KEY, capture.source, {})
    this.#capture = capture
    captureOf.set(this, capture)
  }

  get canvas(): CanvasLike {
    return this.#capture.canvas
  }

  requestFrame(): void {
    this.#capture.requested = true
  }

  override clone(): MediaStreamTrack {
    const twin = super.clone()
    captureOf.set(twin, this.#capture)
    return twin
  }
}
tag(CanvasCaptureMediaStreamTrack)

export function captureCanvas(canvas: CanvasLike, frameRate?: number): MediaStream {
  let rate: number | null = null
  if (frameRate !== undefined) {
    rate = Number(frameRate)
    if (!Number.isFinite(rate) || rate < 0) throw new DOMException("Failed to execute 'captureStream' on 'HTMLCanvasElement': Given frame rate is not supported.", 'NotSupportedError')
  }
  const settings: Record<string, number> = rate !== null ? { frameRate: rate } : {}
  Object.defineProperties(settings, {
    width: { get: () => canvas.width, enumerable: true },
    height: { get: () => canvas.height, enumerable: true },
  })
  const id = native?.videoSource() ?? 0
  const capture: Capture = {
    canvas,
    frameRate: rate,
    source: syntheticSource('video', id, settings, () => {
      captures.delete(capture)
      if (id) native?.releaseSource(id)
    }),
    version: -1,
    last: -Infinity,
    requested: false,
  }
  captures.add(capture)
  return new MediaStream([new CanvasCaptureMediaStreamTrack(KEY, capture)])
}

export function collectCanvasFrames(now: number): void {
  for (const capture of captures) {
    const version = canvasVersions.of(capture.canvas)
    const changed = version !== capture.version
    const due = capture.frameRate === null || (capture.frameRate > 0 && now - capture.last >= (1000 / capture.frameRate) * FRAME_INTERVAL_SLACK)
    if (!capture.requested && !(changed && due)) continue
    capture.requested = false
    capture.version = version
    capture.last = now
    const listening = sourceTracks(capture.source).filter((track) => track.enabled && sinks.get(track)?.size)
    if (listening.length === 0 || !capture.canvas.width || !capture.canvas.height) continue
    let frame: VideoFrame | null = null
    try {
      frame = new VideoFrame(capture.canvas, { timestamp: Math.round(now * 1000) })
      for (const track of listening) for (const sink of [...sinks.get(track)!]) sink(frame)
    } catch (error) {
      report(error)
    } finally {
      frame?.close()
    }
  }
}
