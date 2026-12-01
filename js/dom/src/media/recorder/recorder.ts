import { Blob } from '../../core/blob'
import { defineHandlers, ErrorEvent, Event, EventTarget, fire } from '../../core/event'
import { DOMException } from '../../core/exception'
import { now } from '../../core/clock'
import { host, queueTask, report, tag } from '../../core/host'
import type { AudioNative } from '../../native'
import { playableType } from '../../dom/media'
import { VideoFrame } from '../../dom/videoframe'
import { AudioData } from '../webcodecs/audio-data'
import { AudioEncoder, encoderPriming } from '../webcodecs/audio-encoder'
import { EncodedAudioChunk, EncodedVideoChunk } from '../webcodecs/chunks'
import { codecsNative } from '../webcodecs/codec'
import { VideoEncoder } from '../webcodecs/video-encoder'
import { canCapture, onVideoFrame } from '../canvas-capture'
import { cameraReadable, MediaStream, MediaStreamTrack, readCaptureFrame, trackSource, watchStream, watchTrack } from '../stream'
import { Mp4Muxer } from './mp4'
import type { ColorSpace, Muxer, Sample, TrackInfo } from './track'
import { WebmMuxer } from './webm'

type RecordingState = 'inactive' | 'recording' | 'paused'

const AUDIO_RATE = 48000
const AUDIO_CHANNELS = 2
const AUDIO_POLL_MS = 20
const DEFAULT_VIDEO_BITRATE = 2_500_000
const DEFAULT_AUDIO_BITRATE = 128_000
const KEY_FRAME_SECONDS = 1
const MAX_QUEUED_FRAMES = 2
const AUDIO_FRAGMENT_SECONDS = 1
const DEFAULT_FRAME_MICROS = 33_333
const AUDIO_GAP_SECONDS = 0.05
const MIN_TIMESLICE_MS = 10
const H264_LEVELS: readonly [number, number][] = [
  [0x0a, 99], [0x0b, 396], [0x0c, 396], [0x0d, 396], [0x14, 396], [0x15, 792], [0x16, 1620], [0x1e, 1620], [0x1f, 3600], [0x20, 5120],
  [0x28, 8192], [0x29, 8192], [0x2a, 8704], [0x32, 22080], [0x33, 36864], [0x34, 36864],
]
const VP9_LEVELS: readonly [number, number][] = [
  [10, 36_864], [11, 73_728], [20, 122_880], [21, 245_760], [30, 552_960], [31, 983_040], [40, 2_228_224], [50, 8_912_896], [60, 35_651_584],
]

let audioNative: AudioNative | null = null

export function useRecorderAudio(native: AudioNative | undefined): void {
  audioNative = native ?? null
}

type Container = 'video/mp4' | 'audio/mp4' | 'video/webm' | 'audio/webm'
type VideoCodec = 'avc1' | 'vp8' | 'vp9'
type AudioCodec = 'mp4a.40.2' | 'opus'

interface Parsed {
  container: Container
  codecs: string[]
}

const CONTAINERS: readonly Container[] = ['video/mp4', 'audio/mp4', 'video/webm', 'audio/webm']

function isWebm(container: Container): boolean {
  return container === 'video/webm' || container === 'audio/webm'
}

function isAudioOnly(container: Container): boolean {
  return container === 'audio/mp4' || container === 'audio/webm'
}

function videoCodecOf(codec: string): VideoCodec | null {
  if (/^avc1(\.[0-9a-fA-F]{6})?$/.test(codec)) return 'avc1'
  if (codec === 'vp8') return 'vp8'
  if (codec === 'vp9' || /^vp09(\.\d{2}){3}$/.test(codec)) return 'vp9'
  return null
}

function audioCodecOf(codec: string): AudioCodec | null {
  if (codec === 'mp4a.40.2' || codec === 'mp4a') return 'mp4a.40.2'
  if (codec === 'opus') return 'opus'
  return null
}

function parse(type: string): Parsed | null {
  const [essence = '', ...params] = type.split(';').map((s) => s.trim())
  const container = CONTAINERS.find((c) => c === essence.toLowerCase())
  if (!container) return null
  let codecs: string[] = []
  for (const param of params) {
    const [key, value = ''] = param.split('=').map((s) => s.trim())
    if (key?.toLowerCase() !== 'codecs') return null
    codecs = value.replace(/^"|"$/g, '').split(',').map((c) => c.trim()).filter(Boolean)
  }
  for (const codec of codecs) {
    const video = videoCodecOf(codec)
    const audio = audioCodecOf(codec)
    if (!(video || audio) || (isAudioOnly(container) && video)) return null
    if (isWebm(container) ? video === 'avc1' || audio === 'mp4a.40.2' : video === 'vp8' || video === 'vp9') return null
  }
  return { container, codecs }
}

function encodable(config: object): boolean {
  try {
    return codecsNative().supported(config)
  } catch {
    return false
  }
}

const PROBE_WIDTH = 640
const PROBE_HEIGHT = 480
const videoProbe = (codec: VideoCodec) => ({ kind: 'video-encoder', codec: encoderCodec(codec, PROBE_WIDTH, PROBE_HEIGHT), width: PROBE_WIDTH, height: PROBE_HEIGHT })
const audioProbe = (codec: AudioCodec) => ({ kind: 'audio-encoder', codec, sampleRate: AUDIO_RATE, numberOfChannels: AUDIO_CHANNELS })

function defaultVideo(container: Container): VideoCodec {
  return isWebm(container) ? 'vp8' : 'avc1'
}

function defaultAudio(container: Container): AudioCodec {
  return isWebm(container) ? 'opus' : 'mp4a.40.2'
}

function recordable(parsed: Parsed): boolean {
  const videos = parsed.codecs.map(videoCodecOf).filter((c): c is VideoCodec => c !== null)
  const audios = parsed.codecs.map(audioCodecOf).filter((c): c is AudioCodec => c !== null)
  if (parsed.codecs.length === 0) {
    return isAudioOnly(parsed.container) ? encodable(audioProbe(defaultAudio(parsed.container))) : encodable(videoProbe(defaultVideo(parsed.container)))
  }
  return videos.every((c) => encodable(videoProbe(c))) && audios.every((c) => encodable(audioProbe(c)))
}

function chooseContainer(video: boolean, audio: boolean): Container {
  const candidates: Container[] = video ? ['video/webm', 'video/mp4'] : ['audio/webm', 'audio/mp4']
  const codecsIn = (container: Container) => [...(video ? [defaultVideo(container)] : []), ...(audio ? [defaultAudio(container)] : [])]
  const recordableHere = candidates.filter((container) => recordable({ container, codecs: codecsIn(container) }))
  const playsBack = (container: Container) => playableType(`${container};codecs=${codecsIn(container).join(',')}`, video)
  return recordableHere.find(playsBack) ?? recordableHere[0] ?? candidates.at(-1)!
}

function levelFor(width: number, height: number): number {
  const macroblocks = Math.ceil(width / 16) * Math.ceil(height / 16)
  const side = Math.max(Math.ceil(width / 16), Math.ceil(height / 16))
  for (const [level, max] of H264_LEVELS) if (macroblocks <= max && side <= Math.sqrt(max * 8)) return level
  return 0x34
}

function vp9LevelFor(width: number, height: number): number {
  const area = width * height
  return VP9_LEVELS.find(([, max]) => area <= max)?.[0] ?? VP9_LEVELS.at(-1)![0]
}

function encoderCodec(codec: VideoCodec, width: number, height: number): string {
  if (codec === 'avc1') return `avc1.42E0${hex(levelFor(width, height))}`
  if (codec === 'vp9') return `vp09.00.${String(vp9LevelFor(width, height)).padStart(2, '0')}.08`
  return 'vp8'
}

function hex(n: number): string {
  return n.toString(16).padStart(2, '0').toUpperCase()
}

export class BlobEvent extends Event {
  readonly #data: Blob
  readonly #timecode: number

  constructor(type: string, init: { data: Blob; timecode?: number }) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'BlobEvent': 2 arguments required, but only ${arguments.length} present.`)
    if (!(init?.data instanceof Blob)) throw new TypeError("Failed to construct 'BlobEvent': Failed to read the 'data' property from 'BlobEventInit': Required member is undefined.")
    super(type, init as never)
    this.#data = init.data
    this.#timecode = init.timecode === undefined ? NaN : Number(init.timecode)
  }

  get data(): Blob {
    return this.#data
  }

  get timecode(): number {
    return this.#timecode
  }
}
tag(BlobEvent)

class TrackWriter {
  info: TrackInfo | null = null
  pending: Sample[] = []
  base = 0
  next = 0
}

export class MediaRecorder extends EventTarget {
  readonly #stream: MediaStream
  #mimeType: string
  #state: RecordingState = 'inactive'
  readonly #videoBitsPerSecond: number
  readonly #audioBitsPerSecond: number
  #timeslice = 0
  #sliceTimer = 0
  #audioTimer = 0
  #unsubscribe: (() => void)[] = []
  #videoEncoder: VideoEncoder | null = null
  #audioEncoder: AudioEncoder | null = null
  #video: TrackWriter | null = null
  #audio: TrackWriter | null = null
  #tap = 0
  #startTime = 0
  #pausedAt = 0
  #pausedTotal = 0
  #lastKey = -Infinity
  #audioFrames = 0
  #muxer: Muxer = new Mp4Muxer()
  #sliceStart = 0
  #session = 0
  #resolved = ''
  #keyEveryMs = KEY_FRAME_SECONDS * 1000
  #keyEveryFrames = 0
  #framesSinceKey = 0
  #watching: (() => void)[] = []
  #stoppedAt = 0

  constructor(
    stream: MediaStream,
    options: {
      mimeType?: string
      videoBitsPerSecond?: number
      audioBitsPerSecond?: number
      bitsPerSecond?: number
      videoKeyFrameIntervalDuration?: number
      videoKeyFrameIntervalCount?: number
    } = {},
  ) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'MediaRecorder': 1 argument required, but only 0 present.")
    if (!(stream instanceof MediaStream)) throw new TypeError("Failed to construct 'MediaRecorder': parameter 1 is not of type 'MediaStream'.")
    super()
    const mimeType = options?.mimeType === undefined ? '' : String(options.mimeType)
    const parsed = mimeType ? parse(mimeType) : null
    if (mimeType && !(parsed && recordable(parsed))) throw new DOMException(`Failed to construct 'MediaRecorder': Unsupported mimeType: ${mimeType}`, 'NotSupportedError')
    this.#stream = stream
    this.#mimeType = mimeType
    const total = options?.bitsPerSecond === undefined ? null : Number(options.bitsPerSecond)
    this.#videoBitsPerSecond = Math.trunc(Number(options?.videoBitsPerSecond ?? (total !== null ? Math.max(total - DEFAULT_AUDIO_BITRATE, 100_000) : DEFAULT_VIDEO_BITRATE)))
    this.#audioBitsPerSecond = Math.trunc(Number(options?.audioBitsPerSecond ?? DEFAULT_AUDIO_BITRATE))
    const duration = options?.videoKeyFrameIntervalDuration
    const count = options?.videoKeyFrameIntervalCount
    if (duration !== undefined && count !== undefined) {
      throw new DOMException("Failed to construct 'MediaRecorder': videoKeyFrameIntervalDuration and videoKeyFrameIntervalCount cannot both be given.", 'NotSupportedError')
    }
    if (duration !== undefined) this.#keyEveryMs = Math.max(0, Number(duration)) || KEY_FRAME_SECONDS * 1000
    if (count !== undefined) this.#keyEveryFrames = Math.max(1, Math.trunc(Number(count)) || 1)
  }

  get stream(): MediaStream {
    return this.#stream
  }
  get mimeType(): string {
    return this.#mimeType
  }
  get state(): RecordingState {
    return this.#state
  }
  get videoBitsPerSecond(): number {
    return this.#videoBitsPerSecond
  }
  get audioBitsPerSecond(): number {
    return this.#audioBitsPerSecond
  }
  get audioBitrateMode(): string {
    return 'variable'
  }

  static isTypeSupported(type: string): boolean {
    const value = String(type)
    if (value === '') return true
    const parsed = parse(value)
    return parsed !== null && recordable(parsed)
  }

  start(timeslice?: number): void {
    if (this.#state !== 'inactive') throw new DOMException("Failed to execute 'start' on 'MediaRecorder': The MediaRecorder's state is 'recording'.", 'InvalidStateError')
    const tracks = this.#stream.getTracks().filter((t) => t.readyState === 'live')
    if (tracks.length === 0) throw new DOMException("Failed to execute 'start' on 'MediaRecorder': The MediaRecorder cannot start because there are no audio or video tracks available.", 'NotSupportedError')
    const videos = this.#stream.getVideoTracks()
    const audios = this.#stream.getAudioTracks()
    if (videos.length > 1 || audios.length > 1) throw new DOMException("Failed to execute 'start' on 'MediaRecorder': more than one track of a kind is not supported.", 'NotSupportedError')
    const video = videos[0]
    const audio = audios[0]
    if (video && !canCapture(video) && !(trackSource(video) && cameraReadable())) {
      throw new DOMException("Failed to execute 'start' on 'MediaRecorder': this video track cannot be recorded.", 'NotSupportedError')
    }
    if (audio && (!audioNative || !trackSource(audio))) throw new DOMException("Failed to execute 'start' on 'MediaRecorder': this audio track cannot be recorded.", 'NotSupportedError')
    const parsed: Parsed = this.#mimeType ? parse(this.#mimeType)! : { container: chooseContainer(Boolean(video), Boolean(audio)), codecs: [] }
    const container = parsed.container
    if (isAudioOnly(container) && video) throw new DOMException(`Failed to execute 'start' on 'MediaRecorder': an ${container} recording cannot hold a video track.`, 'NotSupportedError')
    const videoCodec = parsed.codecs.map(videoCodecOf).find((c) => c !== null) ?? defaultVideo(container)
    const audioCodec = parsed.codecs.map(audioCodecOf).find((c) => c !== null) ?? defaultAudio(container)
    const codecs = [...(video ? [videoCodec] : []), ...(audio ? [audioCodec] : [])]
    if (!recordable({ container, codecs })) {
      throw new DOMException("Failed to execute 'start' on 'MediaRecorder': this system cannot encode these tracks.", 'NotSupportedError')
    }
    const resolved = `${container};codecs=${codecs.join(',')}`
    this.#timeslice = timeslice === undefined ? 0 : Math.max(MIN_TIMESLICE_MS, Math.trunc(Number(timeslice)) || 0)
    this.#state = 'recording'
    const session = ++this.#session
    this.#reset(isWebm(container) ? new WebmMuxer() : new Mp4Muxer())
    this.#startTime = now()
    this.#sliceStart = this.#startTime
    if (video) this.#startVideo(video, videoCodec, session)
    if (audio) this.#startAudio(audio, audioCodec, session)
    this.#resolved = resolved
    queueTask(() => {
      if (this.#session !== session) return
      this.#mimeType = resolved
      fire(this, new Event('start'))
    })
    if (this.#timeslice > 0) this.#armSlice(session)
    this.#watch(session, tracks)
  }

  #watch(session: number, tracks: MediaStreamTrack[]): void {
    const ended = (): void => {
      if (!tracks.every((t) => t.readyState === 'ended')) return
      queueTask(() => this.#session === session && this.#state !== 'inactive' && this.stop())
    }
    for (const track of tracks) this.#watching.push(watchTrack(track, ended))
    const changed = (): void => {
      queueTask(() => {
        if (this.#session === session && this.#state !== 'inactive') this.#fail(new DOMException('The set of tracks in the recorded MediaStream changed.', 'InvalidModificationError'))
      })
    }
    this.#watching.push(watchStream(this.#stream, changed))
  }

  stop(): void {
    if (this.#state === 'inactive') return
    const session = this.#session
    if (this.#state === 'paused') this.#pausedTotal += now() - this.#pausedAt
    this.#state = 'inactive'
    this.#stoppedAt = now()
    this.#teardownSources()
    void this.#finish(session)
  }

  pause(): void {
    if (this.#state === 'inactive') throw new DOMException("Failed to execute 'pause' on 'MediaRecorder': The MediaRecorder's state is 'inactive'.", 'InvalidStateError')
    if (this.#state === 'paused') return
    this.#state = 'paused'
    this.#pausedAt = now()
    queueTask(() => fire(this, new Event('pause')))
  }

  resume(): void {
    if (this.#state === 'inactive') throw new DOMException("Failed to execute 'resume' on 'MediaRecorder': The MediaRecorder's state is 'inactive'.", 'InvalidStateError')
    if (this.#state === 'recording') return
    this.#state = 'recording'
    this.#pausedTotal += now() - this.#pausedAt
    queueTask(() => fire(this, new Event('resume')))
  }

  requestData(): void {
    if (this.#state === 'inactive') throw new DOMException("Failed to execute 'requestData' on 'MediaRecorder': The MediaRecorder's state is 'inactive'.", 'InvalidStateError')
    this.#deliver(false)
  }

  #reset(muxer: Muxer): void {
    this.#video = null
    this.#audio = null
    this.#lastKey = -Infinity
    this.#framesSinceKey = 0
    this.#audioFrames = 0
    this.#muxer = muxer
    this.#pausedTotal = 0
  }

  #fail(error: unknown): void {
    if (this.#state === 'inactive') return
    this.#state = 'inactive'
    this.#stoppedAt = now()
    this.#teardownSources()
    const failure = error instanceof DOMException ? error : new DOMException(String((error as Error)?.message ?? error), 'UnknownError')
    fire(this, new ErrorEvent('error', { error: failure, message: failure.message }))
    void this.#finish(this.#session)
  }

  #elapsed(at: number): number {
    return at - this.#startTime - this.#pausedTotal
  }

  #startVideo(track: MediaStreamTrack, codec: VideoCodec, session: number): void {
    this.#video = new TrackWriter()
    const writer = this.#video
    const encoder = new VideoEncoder({
      output: (chunk, metadata) => {
        if (this.#session !== session) return
        const config = (metadata as { decoderConfig?: { description?: ArrayBuffer; codedWidth: number; codedHeight: number; colorSpace?: ColorSpace } }).decoderConfig
        if (config && (config.description || codec !== 'avc1') && !writer.info) {
          const description = config.description ? new Uint8Array(config.description) : null
          writer.info = { kind: 'video', codec, width: config.codedWidth, height: config.codedHeight, description, colorSpace: config.colorSpace ?? null }
        }
        if (!writer.info) return
        this.#add(writer, chunk, this.#muxer.timescale(writer.info))
      },
      error: (error) => this.#session === session && this.#fail(error),
    })
    this.#videoEncoder = encoder
    let configured = false
    const take = (frame: VideoFrame): void => {
      if (this.#state !== 'recording' || this.#session !== session) return
      const at = frame.timestamp / 1000
      if (!configured) {
        const width = frame.codedWidth + (frame.codedWidth % 2)
        const height = frame.codedHeight + (frame.codedHeight % 2)
        const bitrate = this.#videoBitsPerSecond
        encoder.configure({ codec: encoderCodec(codec, width, height), width, height, bitrate, framerate: 30, ...(codec === 'avc1' && { avc: { format: 'avc' } }) })
        configured = true
      }
      if (encoder.encodeQueueSize > MAX_QUEUED_FRAMES) return
      const time = Math.max(0, this.#elapsed(at))
      const key = this.#keyEveryFrames ? this.#framesSinceKey % this.#keyEveryFrames === 0 : time - this.#lastKey >= this.#keyEveryMs
      this.#framesSinceKey++
      if (key) this.#lastKey = time
      const timed = new VideoFrame(frame, { timestamp: Math.round(time * 1000) })
      try {
        encoder.encode(timed, { keyFrame: key })
      } finally {
        timed.close()
      }
    }
    if (canCapture(track)) {
      this.#unsubscribe.push(onVideoFrame(track, take))
      return
    }
    const source = trackSource(track)
    const rate = Number(track.getSettings()['frameRate']) || 30
    let seen = 0
    const poll = (): void => {
      if (this.#session !== session || this.#state === 'inactive') return
      const read = readCaptureFrame(source, seen)
      if (read) {
        seen = read.seq
        const frame = new VideoFrame(read.data, { format: 'RGBA', codedWidth: read.width, codedHeight: read.height, timestamp: Math.round(now() * 1000) })
        try {
          take(frame)
        } finally {
          frame.close()
        }
      }
      timer = host.setTimer(Math.max(5, 1000 / rate / 2), poll, true)
    }
    let timer = host.setTimer(0, poll, true)
    this.#unsubscribe.push(() => host.clearTimer(timer))
  }

  #startAudio(track: MediaStreamTrack, codec: AudioCodec, session: number): void {
    const native = audioNative!
    this.#audio = new TrackWriter()
    const writer = this.#audio
    const encoder = new AudioEncoder({
      output: (chunk, metadata) => {
        if (this.#session !== session) return
        const config = (metadata as { decoderConfig?: { description?: ArrayBuffer } }).decoderConfig
        if (config?.description && !writer.info) {
          writer.info = {
            kind: 'audio',
            codec: codec === 'opus' ? 'opus' : 'mp4a',
            sampleRate: AUDIO_RATE,
            channels: AUDIO_CHANNELS,
            description: new Uint8Array(config.description),
            priming: codec === 'opus' ? 0 : (encoderPriming(encoder) ?? 0),
          }
        }
        if (!writer.info) return
        this.#add(writer, chunk, this.#muxer.timescale(writer.info))
      },
      error: (error) => this.#session === session && this.#fail(error),
    })
    encoder.configure({ codec, sampleRate: AUDIO_RATE, numberOfChannels: AUDIO_CHANNELS, bitrate: this.#audioBitsPerSecond })
    this.#audioEncoder = encoder
    this.#tap = native.tapOpen(trackSource(track))
    const poll = (): void => {
      if (this.#session !== session || this.#state === 'inactive') return
      this.#pullAudio(encoder)
      this.#audioTimer = host.setTimer(AUDIO_POLL_MS, poll, true)
    }
    this.#audioTimer = host.setTimer(AUDIO_POLL_MS, poll, true)
  }

  #pullAudio(encoder: AudioEncoder, last = false): void {
    if (!this.#tap || !audioNative) return
    const samples = audioNative.tapRead(this.#tap)
    const frames = Math.floor(samples.length / AUDIO_CHANNELS)
    if (frames === 0 || (this.#state !== 'recording' && !last)) return
    const due = Math.round((this.#elapsed(now()) / 1000) * AUDIO_RATE) - frames
    const behind = due - this.#audioFrames
    if (behind > AUDIO_RATE * AUDIO_GAP_SECONDS) this.#encodeAudio(encoder, new Float32Array(behind * AUDIO_CHANNELS), behind)
    this.#encodeAudio(encoder, samples.subarray(0, frames * AUDIO_CHANNELS), frames)
  }

  #encodeAudio(encoder: AudioEncoder, samples: Float32Array, frames: number): void {
    const timestamp = Math.round((this.#audioFrames * 1_000_000) / AUDIO_RATE)
    this.#audioFrames += frames
    const data = new AudioData({ format: 'f32', sampleRate: AUDIO_RATE, numberOfFrames: frames, numberOfChannels: AUDIO_CHANNELS, timestamp, data: samples })
    try {
      encoder.encode(data)
    } finally {
      data.close()
    }
  }

  #add(writer: TrackWriter, chunk: EncodedVideoChunk | EncodedAudioChunk, timescale: number): void {
    const data = new Uint8Array(chunk.byteLength)
    chunk.copyTo(data)
    const time = Math.round((chunk.timestamp * timescale) / 1_000_000)
    const duration = Math.max(1, Math.round(((chunk.duration ?? DEFAULT_FRAME_MICROS) * timescale) / 1_000_000))
    const key = chunk.type === 'key'
    const last = writer.pending.at(-1)
    if (last) last.duration = Math.max(1, time - last.time)
    if (writer === this.#video && key && writer.pending.length > 0) this.#cut()
    if (writer.pending.length === 0) writer.base = time
    writer.pending.push({ data, time, duration, key })
    if (!this.#video && writer === this.#audio && (time - writer.base) / timescale >= AUDIO_FRAGMENT_SECONDS) this.#cut()
  }

  #closeLastVideoSample(): void {
    const last = this.#video?.pending.at(-1)
    if (!last || !this.#video?.info) return
    const end = Math.round(this.#elapsed(this.#stoppedAt) * (this.#muxer.timescale(this.#video.info) / 1000))
    last.duration = Math.max(1, end - last.time)
  }

  #ready(): boolean {
    return (!this.#video || this.#video.info !== null) && (!this.#audio || this.#audio.info !== null)
  }

  #cut(): void {
    if (!this.#ready()) return
    const tracks = [this.#video, this.#audio].filter((t): t is TrackWriter => t !== null)
    const runs = tracks.map((t, i) => ({ track: i + 1, base: t.base, samples: t.pending }))
    for (const t of tracks) {
      const last = t.pending.at(-1)
      if (last) t.base = last.time + last.duration
    }
    this.#muxer.fragment(tracks.map((t) => t.info!), runs)
    for (const t of tracks) t.pending = []
  }

  #deliver(final: boolean): void {
    if (final) this.#closeLastVideoSample()
    this.#cut()
    const parts = this.#muxer.take(final)
    const blob = new Blob(parts, { type: this.#resolved })
    const timecode = this.#sliceStart - this.#startTime
    this.#sliceStart = now()
    fire(this, new BlobEvent('dataavailable', { data: blob, timecode }))
  }

  #armSlice(session: number): void {
    this.#sliceTimer = host.setTimer(this.#timeslice, () => {
      if (this.#session !== session || this.#state === 'inactive') return
      try {
        this.#deliver(false)
      } catch (error) {
        report(error)
      }
      this.#armSlice(session)
    }, true)
  }

  #teardownSources(): void {
    for (const unsubscribe of this.#unsubscribe.splice(0)) unsubscribe()
    for (const unwatch of this.#watching.splice(0)) unwatch()
    if (this.#sliceTimer) host.clearTimer(this.#sliceTimer)
    if (this.#audioTimer) host.clearTimer(this.#audioTimer)
    this.#sliceTimer = 0
    this.#audioTimer = 0
  }

  async #finish(session: number): Promise<void> {
    const video = this.#videoEncoder
    const audio = this.#audioEncoder
    this.#videoEncoder = null
    this.#audioEncoder = null
    if (audio?.state === 'configured' && this.#tap) this.#pullAudio(audio, true)
    if (this.#tap) audioNative?.tapClose(this.#tap)
    this.#tap = 0
    await Promise.all([video, audio].map((e) => (e && e.state === 'configured' ? e.flush().catch(() => undefined) : undefined)))
    video?.state !== 'closed' && video?.close()
    audio?.state !== 'closed' && audio?.close()
    if (this.#session !== session) return
    this.#deliver(true)
    fire(this, new Event('stop'))
  }
}
defineHandlers(MediaRecorder.prototype, ['start', 'stop', 'dataavailable', 'pause', 'resume', 'error'])
tag(MediaRecorder)
