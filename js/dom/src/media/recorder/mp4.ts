export interface VideoTrackInfo {
  kind: 'video'
  codec: 'avc1'
  width: number
  height: number
  description: Uint8Array
}

export interface AudioTrackInfo {
  kind: 'audio'
  codec: 'mp4a' | 'opus'
  sampleRate: number
  channels: number
  description: Uint8Array
  priming: number
}

export type TrackInfo = VideoTrackInfo | AudioTrackInfo

export interface Sample {
  data: Uint8Array
  time: number
  duration: number
  key: boolean
}

const VIDEO_TIMESCALE = 1_000_000
const MOVIE_TIMESCALE = 1000
const KEY_FLAGS = 0x02000000
const DELTA_FLAGS = 0x01010000

const text = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))

function u8(n: number): number[] {
  return [n & 0xff]
}
function u16(n: number): number[] {
  return [(n >>> 8) & 0xff, n & 0xff]
}
function u32(n: number): number[] {
  return [(n >>> 24) & 0xff, (n >>> 16) & 0xff, (n >>> 8) & 0xff, n & 0xff]
}
function u64(n: number): number[] {
  const high = Math.floor(n / 2 ** 32)
  return [...u32(high), ...u32(n - high * 2 ** 32)]
}

type Part = Uint8Array | number[]

function concat(parts: Part[]): Uint8Array {
  const size = parts.reduce((n, p) => n + p.length, 0)
  const out = new Uint8Array(size)
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}

function box(kind: string, ...parts: Part[]): Uint8Array {
  const body = concat(parts)
  return concat([u32(body.length + 8), text(kind), body])
}

function full(kind: string, version: number, flags: number, ...parts: Part[]): Uint8Array {
  return box(kind, [version, (flags >>> 16) & 0xff, (flags >>> 8) & 0xff, flags & 0xff], ...parts)
}

const MATRIX = [...u32(0x10000), ...u32(0), ...u32(0), ...u32(0), ...u32(0x10000), ...u32(0), ...u32(0), ...u32(0), ...u32(0x40000000)]

function descriptor(tag: number, body: Uint8Array): Uint8Array {
  const n = body.length
  return concat([[tag, 0x80 | ((n >>> 21) & 0x7f), 0x80 | ((n >>> 14) & 0x7f), 0x80 | ((n >>> 7) & 0x7f), n & 0x7f], body])
}

function esds(asc: Uint8Array): Uint8Array {
  const specific = descriptor(0x05, asc)
  const config = descriptor(0x04, concat([[0x40, 0x15], [0, 0, 0], u32(0), u32(0), specific]))
  const es = descriptor(0x03, concat([u16(1), [0], config, descriptor(0x06, Uint8Array.of(2))]))
  return full('esds', 0, 0, es)
}

function dOps(head: Uint8Array): Uint8Array {
  const view = new DataView(head.buffer, head.byteOffset, head.byteLength)
  const channels = head[9] ?? 2
  const preSkip = view.getUint16(10, true)
  const rate = view.getUint32(12, true)
  const gain = view.getInt16(16, true)
  const family = head[18] ?? 0
  return box('dOps', [0, channels], u16(preSkip), u32(rate), u16(gain & 0xffff), [family])
}

function sampleEntry(track: TrackInfo): Uint8Array {
  const reserved = [0, 0, 0, 0, 0, 0, ...u16(1)]
  if (track.kind === 'video') {
    return box(
      'avc1',
      reserved,
      new Array(16).fill(0),
      u16(track.width),
      u16(track.height),
      u32(0x00480000),
      u32(0x00480000),
      u32(0),
      u16(1),
      new Array(32).fill(0),
      u16(0x18),
      u16(0xffff),
      box('avcC', track.description),
    )
  }
  const audio = [...reserved, ...u32(0), ...u32(0), ...u16(track.channels), ...u16(16), ...u16(0), ...u16(0), ...u32(Math.min(track.sampleRate, 0xffff) * 0x10000)]
  return track.codec === 'opus' ? box('Opus', audio, dOps(track.description)) : box('mp4a', audio, esds(track.description))
}

function trak(track: TrackInfo, id: number): Uint8Array {
  const video = track.kind === 'video'
  const timescale = video ? VIDEO_TIMESCALE : track.sampleRate
  const tkhd = full('tkhd', 0, 3, u32(0), u32(0), u32(id), u32(0), u32(0), u32(0), u32(0), u16(0), u16(video ? 0 : 1), u16(video ? 0 : 0x0100), u16(0), MATRIX,
    u32(video ? track.width * 0x10000 : 0), u32(video ? track.height * 0x10000 : 0))
  const edts = !video && track.priming > 0 ? [box('edts', full('elst', 0, 0, u32(1), u32(0), u32(track.priming), u16(1), u16(0)))] : []
  const mdhd = full('mdhd', 0, 0, u32(0), u32(0), u32(timescale), u32(0), u16(0x55c4), u16(0))
  const hdlr = full('hdlr', 0, 0, u32(0), text(video ? 'vide' : 'soun'), u32(0), u32(0), u32(0), text(video ? 'VideoHandler\0' : 'SoundHandler\0'))
  const header = video ? full('vmhd', 0, 1, u16(0), u16(0), u16(0), u16(0)) : full('smhd', 0, 0, u16(0), u16(0))
  const dinf = box('dinf', full('dref', 0, 0, u32(1), full('url ', 0, 1)))
  const stbl = box(
    'stbl',
    full('stsd', 0, 0, u32(1), sampleEntry(track)),
    full('stts', 0, 0, u32(0)),
    full('stsc', 0, 0, u32(0)),
    full('stsz', 0, 0, u32(0), u32(0)),
    full('stco', 0, 0, u32(0)),
  )
  return box('trak', tkhd, ...edts, box('mdia', mdhd, hdlr, box('minf', header, dinf, stbl)))
}

export function initSegment(tracks: TrackInfo[]): Uint8Array {
  const ftyp = box('ftyp', text('isom'), u32(0x200), text('isom'), text('iso6'), text('iso2'), text('avc1'), text('mp41'))
  const mvhd = full('mvhd', 0, 0, u32(0), u32(0), u32(MOVIE_TIMESCALE), u32(0), u32(0x10000), u16(0x0100), u16(0), u32(0), u32(0), MATRIX, new Array(24).fill(0), u32(tracks.length + 1))
  const trex = tracks.map((_, i) => full('trex', 0, 0, u32(i + 1), u32(1), u32(0), u32(0), u32(0)))
  return concat([ftyp, box('moov', mvhd, ...tracks.map((t, i) => trak(t, i + 1)), box('mvex', ...trex))])
}

export function timescaleOf(track: TrackInfo): number {
  return track.kind === 'video' ? VIDEO_TIMESCALE : track.sampleRate
}

export function fragment(sequence: number, runs: { track: number; base: number; samples: Sample[] }[]): Uint8Array {
  const used = runs.filter((r) => r.samples.length > 0)
  const trunSize = (r: { samples: Sample[] }) => 8 + 4 + 4 + 4 + r.samples.length * 12
  const trafSizes = used.map((r) => 8 + (8 + 4 + 4) + (8 + 4 + 8) + trunSize(r))
  const moofSize = 8 + (8 + 4 + 4) + trafSizes.reduce((a, b) => a + b, 0)
  let offset = moofSize + 8
  const trafs = used.map((r) => {
    const tfhd = full('tfhd', 0, 0x020000, u32(r.track))
    const tfdt = full('tfdt', 1, 0, u64(r.base))
    const entries = r.samples.flatMap((s) => [...u32(s.duration), ...u32(s.data.length), ...u32(s.key ? KEY_FLAGS : DELTA_FLAGS)])
    const trun = full('trun', 0, 0x000701, u32(r.samples.length), u32(offset), entries)
    offset += r.samples.reduce((n, s) => n + s.data.length, 0)
    return box('traf', tfhd, tfdt, trun)
  })
  const moof = box('moof', full('mfhd', 0, 0, u32(sequence)), ...trafs)
  const mdat = box('mdat', ...used.flatMap((r) => r.samples.map((s) => s.data)))
  return concat([moof, mdat])
}
