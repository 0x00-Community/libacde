import { type ColorSpace, concat, type Muxer, type Part, type Run, text, type TrackInfo } from './track'

const EBML = 0x1a45dfa3
const EBML_VERSION = 0x4286
const EBML_READ_VERSION = 0x42f7
const EBML_MAX_ID_LENGTH = 0x42f2
const EBML_MAX_SIZE_LENGTH = 0x42f3
const DOC_TYPE = 0x4282
const DOC_TYPE_VERSION = 0x4287
const DOC_TYPE_READ_VERSION = 0x4285
const SEGMENT = 0x18538067
const SEEK_HEAD = 0x114d9b74
const SEEK = 0x4dbb
const SEEK_ID = 0x53ab
const SEEK_POSITION = 0x53ac
const INFO = 0x1549a966
const TIMECODE_SCALE = 0x2ad7b1
const DURATION = 0x4489
const MUXING_APP = 0x4d80
const WRITING_APP = 0x5741
const TRACKS = 0x1654ae6b
const TRACK_ENTRY = 0xae
const TRACK_NUMBER = 0xd7
const TRACK_UID = 0x73c5
const TRACK_TYPE = 0x83
const CODEC_ID = 0x86
const CODEC_PRIVATE = 0x63a2
const CODEC_DELAY = 0x56aa
const SEEK_PRE_ROLL = 0x56bb
const VIDEO = 0xe0
const PIXEL_WIDTH = 0xb0
const PIXEL_HEIGHT = 0xba
const COLOUR = 0x55b0
const MATRIX_COEFFICIENTS = 0x55b1
const RANGE = 0x55b9
const TRANSFER_CHARACTERISTICS = 0x55ba
const PRIMARIES = 0x55bb
const AUDIO = 0xe1
const SAMPLING_FREQUENCY = 0xb5
const CHANNELS = 0x9f
const BIT_DEPTH = 0x6264
const CLUSTER = 0x1f43b675
const TIMECODE = 0xe7
const SIMPLE_BLOCK = 0xa3
const CUES = 0x1c53bb6b
const CUE_POINT = 0xbb
const CUE_TIME = 0xb3
const CUE_TRACK_POSITIONS = 0xb7
const CUE_TRACK = 0xf7
const CUE_CLUSTER_POSITION = 0xf1

const UNKNOWN_SIZE = [0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]
const NANOS_PER_TICK = 1_000_000
const MICROS_PER_TICK = 1000
const TRACK_VIDEO = 1
const TRACK_AUDIO = 2
const BROADCAST_RANGE = 1
const FULL_RANGE = 2
const OPUS_RATE = 48_000
const OPUS_SEEK_PRE_ROLL_NANOS = 80_000_000
const PCM_FLOAT_BITS = 32
const KEY = 0x80
const MAX_RELATIVE_TICKS = 32_767
const SEEK_POSITION_BYTES = 8
const APP = 'acde'

const MATRICES: Record<string, number> = { rgb: 0, bt709: 1, bt470bg: 5, smpte170m: 6, 'bt2020-ncl': 9 }
const PRIMARIES_CODES: Record<string, number> = { bt709: 1, bt470bg: 5, smpte170m: 6, bt2020: 9, smpte432: 12 }
const TRANSFERS: Record<string, number> = { bt709: 1, smpte170m: 6, linear: 8, 'iec61966-2-1': 13, pq: 16, hlg: 18 }

function id(value: number): number[] {
  const bytes: number[] = []
  for (let v = value; v > 0; v = Math.floor(v / 256)) bytes.unshift(v % 256)
  return bytes
}

function unsigned(value: number, length?: number): number[] {
  const bytes: number[] = []
  for (let v = Math.max(0, Math.trunc(value)); v > 0; v = Math.floor(v / 256)) bytes.unshift(v % 256)
  if (bytes.length === 0) bytes.push(0)
  while (length !== undefined && bytes.length < length) bytes.unshift(0)
  return bytes
}

function size(n: number): number[] {
  let length = 1
  while (length < 8 && n >= 2 ** (7 * length) - 1) length++
  const bytes = unsigned(n, length)
  bytes[0]! |= 0x80 >> (length - 1)
  return bytes
}

function element(kind: number, ...parts: Part[]): Uint8Array {
  const body = concat(parts)
  return concat([id(kind), size(body.length), body])
}

function open(kind: number, ...parts: Part[]): Uint8Array {
  return concat([id(kind), UNKNOWN_SIZE, ...parts])
}

const uint = (kind: number, value: number) => element(kind, unsigned(value))

function float32(kind: number, value: number): Uint8Array {
  const bytes = new Uint8Array(4)
  new DataView(bytes.buffer).setFloat32(0, value)
  return element(kind, bytes)
}

function float64(kind: number, value: number): Uint8Array {
  const bytes = new Uint8Array(8)
  new DataView(bytes.buffer).setFloat64(0, value)
  return element(kind, bytes)
}

function uid(): number {
  return 1 + Math.floor(Math.random() * (2 ** 48 - 1))
}

function ebmlHeader(): Uint8Array {
  return element(
    EBML,
    uint(EBML_VERSION, 1),
    uint(EBML_READ_VERSION, 1),
    uint(EBML_MAX_ID_LENGTH, 4),
    uint(EBML_MAX_SIZE_LENGTH, 8),
    element(DOC_TYPE, text('webm')),
    uint(DOC_TYPE_VERSION, 4),
    uint(DOC_TYPE_READ_VERSION, 2),
  )
}

function info(durationTicks?: number): Uint8Array {
  return element(
    INFO,
    uint(TIMECODE_SCALE, NANOS_PER_TICK),
    ...(durationTicks === undefined ? [] : [float64(DURATION, durationTicks)]),
    element(MUXING_APP, text(APP)),
    element(WRITING_APP, text(APP)),
  )
}

function colour(space: ColorSpace | null): Uint8Array[] {
  if (!space) return []
  const code = (table: Record<string, number>, name: string | null | undefined) => (name ? table[name] : undefined)
  const fields = [
    [MATRIX_COEFFICIENTS, code(MATRICES, space.matrix)],
    [RANGE, typeof space.fullRange === 'boolean' ? (space.fullRange ? FULL_RANGE : BROADCAST_RANGE) : undefined],
    [TRANSFER_CHARACTERISTICS, code(TRANSFERS, space.transfer)],
    [PRIMARIES, code(PRIMARIES_CODES, space.primaries)],
  ].filter((f): f is [number, number] => f[1] !== undefined)
  return fields.length === 0 ? [] : [element(COLOUR, ...fields.map(([kind, value]) => uint(kind, value)))]
}

function opusPreSkip(head: Uint8Array): number {
  return head.length >= 12 ? new DataView(head.buffer, head.byteOffset, head.byteLength).getUint16(10, true) : 0
}

function trackEntry(track: TrackInfo, number: number, uidValue: number): Uint8Array {
  if (track.kind === 'video') {
    return element(
      TRACK_ENTRY,
      uint(TRACK_NUMBER, number),
      uint(TRACK_UID, uidValue),
      uint(TRACK_TYPE, TRACK_VIDEO),
      element(CODEC_ID, text(track.codec === 'vp9' ? 'V_VP9' : 'V_VP8')),
      element(VIDEO, uint(PIXEL_WIDTH, track.width), uint(PIXEL_HEIGHT, track.height), ...colour(track.colorSpace)),
    )
  }
  const delay = Math.round((opusPreSkip(track.description) * 1e9) / OPUS_RATE)
  return element(
    TRACK_ENTRY,
    uint(TRACK_NUMBER, number),
    uint(TRACK_UID, uidValue),
    uint(TRACK_TYPE, TRACK_AUDIO),
    element(CODEC_ID, text('A_OPUS')),
    element(CODEC_PRIVATE, track.description),
    uint(CODEC_DELAY, delay),
    uint(SEEK_PRE_ROLL, OPUS_SEEK_PRE_ROLL_NANOS),
    element(AUDIO, float32(SAMPLING_FREQUENCY, track.sampleRate), uint(CHANNELS, track.channels), uint(BIT_DEPTH, PCM_FLOAT_BITS)),
  )
}

interface Block {
  track: number
  tick: number
  key: boolean
  data: Uint8Array
}

interface Cluster {
  tick: number
  cue: number | null
  body: Uint8Array
}

function simpleBlock(block: Block, base: number): Uint8Array {
  const relative = block.tick - base
  return element(SIMPLE_BLOCK, size(block.track), [(relative >> 8) & 0xff, relative & 0xff], [block.key ? KEY : 0], block.data)
}

export class WebmMuxer implements Muxer {
  #tracks: TrackInfo[] | null = null
  #uids: number[] = []
  #clusters: Cluster[] = []
  #live = false
  #endTick = 0

  timescale(): number {
    return 1_000_000
  }

  fragment(tracks: TrackInfo[], runs: Run[]): void {
    if (!this.#tracks) {
      this.#tracks = tracks
      this.#uids = tracks.map(uid)
    }
    const video = tracks.findIndex((t) => t.kind === 'video') + 1
    const blocks: Block[] = runs
      .flatMap((run) =>
        run.samples.map((s) => {
          this.#endTick = Math.max(this.#endTick, (s.time + s.duration) / MICROS_PER_TICK)
          return { track: run.track, tick: Math.round(s.time / MICROS_PER_TICK), key: s.key, data: s.data }
        }),
      )
      .sort((a, b) => a.tick - b.tick || a.track - b.track)
    const isVideoKey = (b: Block) => b.track === video && b.key
    while (blocks.length > 0) {
      const base = blocks[0]!.tick
      const end = blocks.findIndex((b, i) => b.tick - base > MAX_RELATIVE_TICKS || (i > 0 && isVideoKey(b)))
      const here = blocks.splice(0, end === -1 ? blocks.length : end)
      const key = video === 0 ? here[0] : here.find(isVideoKey)
      this.#clusters.push({ tick: base, cue: key ? key.tick : null, body: concat([uint(TIMECODE, base), ...here.map((b) => simpleBlock(b, base))]) })
    }
  }

  take(final: boolean): Uint8Array[] {
    if (!this.#tracks) return []
    if (final && !this.#live) return [this.#whole()]
    const parts: Uint8Array[] = []
    if (!this.#live) {
      parts.push(ebmlHeader(), open(SEGMENT), info(), this.#trackList())
      this.#live = true
    }
    for (const cluster of this.#clusters) parts.push(open(CLUSTER, cluster.body))
    this.#clusters = []
    return parts
  }

  #trackList(): Uint8Array {
    return element(TRACKS, ...this.#tracks!.map((t, i) => trackEntry(t, i + 1, this.#uids[i]!)))
  }

  #whole(): Uint8Array {
    const head = [info(this.#endTick), this.#trackList()]
    const infoAt = this.#seekHead([0, 0, 0, 0]).length
    const tracksAt = infoAt + head[0]!.length
    const clustersAt = tracksAt + head[1]!.length
    let at = clustersAt
    const clusters = this.#clusters.map((c) => {
      const bytes = element(CLUSTER, c.body)
      const position = at
      at += bytes.length
      return { bytes, position, cue: c.cue }
    })
    const cueTrack = this.#tracks!.findIndex((t) => t.kind === 'video') + 1 || 1
    const cues = element(
      CUES,
      ...clusters
        .filter((c) => c.cue !== null)
        .map((c) => element(CUE_POINT, uint(CUE_TIME, c.cue!), element(CUE_TRACK_POSITIONS, uint(CUE_TRACK, cueTrack), uint(CUE_CLUSTER_POSITION, c.position)))),
    )
    const body = concat([this.#seekHead([infoAt, tracksAt, clustersAt, at]), ...head, ...clusters.map((c) => c.bytes), cues])
    this.#clusters = []
    this.#live = true
    return concat([ebmlHeader(), element(SEGMENT, body)])
  }

  #seekHead([infoAt, tracksAt, clustersAt, cuesAt]: number[]): Uint8Array {
    const seek = (kind: number, position: number) => element(SEEK, element(SEEK_ID, id(kind)), element(SEEK_POSITION, unsigned(position, SEEK_POSITION_BYTES)))
    return element(SEEK_HEAD, seek(INFO, infoAt!), seek(TRACKS, tracksAt!), seek(CLUSTER, clustersAt!), seek(CUES, cuesAt!))
  }
}
