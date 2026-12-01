import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { Sample, TrackInfo } from '../src/media/recorder/track.ts'
import { WebmMuxer } from '../src/media/recorder/webm.ts'

type Node = { id: number; size: number | null; body: Uint8Array; children: Node[] }

const MASTERS = new Set([0x1a45dfa3, 0x18538067, 0x114d9b74, 0x4dbb, 0x1549a966, 0x1654ae6b, 0xae, 0xe0, 0x55b0, 0xe1, 0x1f43b675, 0x1c53bb6b, 0xbb, 0xb7])
const UNKNOWN = -1

function vint(d: Uint8Array, at: number, mask: boolean): [number, number] {
  const first = d[at]!
  let n = 1
  while (n <= 8 && !(first & (0x80 >> (n - 1)))) n++
  let v = mask ? first & (0xff >> n) : first
  let all = v === 0xff >> n
  for (let i = 1; i < n; i++) {
    v = v * 256 + d[at + i]!
    all &&= d[at + i] === 0xff
  }
  return [mask && all ? UNKNOWN : v, n]
}

const CLUSTER = 0x1f43b675
const LEVEL_ONE = new Set([CLUSTER, 0x1c53bb6b, 0x1549a966, 0x1654ae6b, 0x114d9b74])

function parse(d: Uint8Array, at = 0, end = d.length, inUnknownCluster = false): [Node[], number] {
  const out: Node[] = []
  while (at < end) {
    const [id, n] = vint(d, at, false)
    if (inUnknownCluster && LEVEL_ONE.has(id)) return [out, at]
    const [size, m] = vint(d, at + n, true)
    const start = at + n + m
    const node: Node = { id, size: size === UNKNOWN ? null : size, body: d.subarray(start, size === UNKNOWN ? end : start + size), children: [] }
    out.push(node)
    if (MASTERS.has(id)) {
      const [kids, stop] = parse(d, start, size === UNKNOWN ? end : start + size, id === CLUSTER && size === UNKNOWN)
      node.children = kids
      if (size === UNKNOWN) node.body = d.subarray(start, stop)
      at = size === UNKNOWN ? stop : start + size
    } else {
      at = start + size
    }
  }
  return [out, at]
}

const uint = (n: Node) => n.body.reduce((v, b) => v * 256 + b, 0)
const child = (n: Node, id: number) => n.children.find((c) => c.id === id)!
const blocks = (cluster: Node) =>
  cluster.children.filter((c) => c.id === 0xa3).map((b) => ({ track: b.body[0]! & 0x7f, rel: new DataView(b.body.buffer, b.body.byteOffset + 1, 2).getInt16(0), key: (b.body[3]! & 0x80) !== 0, size: b.body.length - 4 }))
const join = (parts: Uint8Array[]) => {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  parts.reduce((at, p) => (all.set(p, at), at + p.length), 0)
  return all
}
const clustersOf = (segment: Node) => segment.children.filter((n) => n.id === CLUSTER)

const opusHead = Uint8Array.of(0x4f, 0x70, 0x75, 0x73, 0x48, 0x65, 0x61, 0x64, 1, 2, 0x38, 0x01, 0x80, 0xbb, 0, 0, 0, 0, 0)
const colorSpace = { fullRange: false, matrix: 'bt709', primaries: 'bt709', transfer: 'iec61966-2-1' }
const tracks: TrackInfo[] = [
  { kind: 'video', codec: 'vp8', width: 320, height: 240, description: null, colorSpace },
  { kind: 'audio', codec: 'opus', sampleRate: 48000, channels: 2, description: opusHead, priming: 0 },
]
const video = (time: number, key: boolean): Sample => ({ data: new Uint8Array([time % 256, 1, 2]), time, duration: 33_333, key })
const audio = (time: number): Sample => ({ data: new Uint8Array([9]), time, duration: 20_000, key: true })

function firstSlice(muxer: WebmMuxer): void {
  muxer.fragment(tracks, [
    { track: 1, base: 0, samples: [video(0, true), video(33_333, false), video(66_666, false)] },
    { track: 2, base: 0, samples: [audio(0), audio(20_000), audio(40_000), audio(60_000)] },
  ])
}

function secondSlice(muxer: WebmMuxer): void {
  muxer.fragment(tracks, [
    { track: 1, base: 1_000_000, samples: [video(1_000_000, true), video(1_033_333, false)] },
    { track: 2, base: 980_000, samples: [audio(980_000), audio(1_000_000)] },
  ])
}

test('WebM: blobs handed out while recording are live, as Chrome writes them', () => {
  const muxer = new WebmMuxer()
  firstSlice(muxer)
  const first = muxer.take(false)
  assert.equal(muxer.take(false).length, 0, 'nothing twice')
  secondSlice(muxer)
  const second = muxer.take(false)
  const [top] = parse(join([...first, ...second]))
  const ebml = top[0]!
  assert.equal(new TextDecoder().decode(child(ebml, 0x4282).body), 'webm')
  assert.deepEqual([uint(child(ebml, 0x4287)), uint(child(ebml, 0x4285))], [4, 2])
  const segment = top[1]!
  assert.equal(segment.size, null, 'the segment has no size')
  assert.equal(segment.children.find((c) => c.id === 0x114d9b74), undefined, 'no seek head while live')
  const info = child(segment, 0x1549a966)
  assert.equal(uint(child(info, 0x2ad7b1)), 1_000_000)
  assert.equal(info.children.find((c) => c.id === 0x4489), undefined, 'no duration while live')
  const entries = child(segment, 0x1654ae6b).children
  assert.deepEqual(entries.map((e) => new TextDecoder().decode(child(e, 0x86).body)), ['V_VP8', 'A_OPUS'])
  const videoEntry = entries[0]!
  assert.deepEqual([uint(child(child(videoEntry, 0xe0), 0xb0)), uint(child(child(videoEntry, 0xe0), 0xba))], [320, 240])
  assert.deepEqual(child(child(videoEntry, 0xe0), 0x55b0).children.map((c) => [c.id, uint(c)]), [[0x55b1, 1], [0x55b9, 1], [0x55ba, 13], [0x55bb, 1]], 'the colour the encoder reports: BT.709, limited range, sRGB transfer')
  assert.deepEqual(Array.from(child(entries[1]!, 0x63a2).body), Array.from(opusHead), 'the OpusHead as CodecPrivate')
  assert.equal(uint(child(entries[1]!, 0x56aa)), 6_500_000, 'CodecDelay is the pre-skip of 312 frames')
  assert.equal(uint(child(entries[1]!, 0x56bb)), 80_000_000, 'SeekPreRoll is 80 ms')
  const clusters = clustersOf(segment)
  assert.ok(clusters.every((c) => c.size === null), 'clusters have no size either')
  assert.deepEqual(clusters.map((c) => uint(child(c, 0xe7))), [0, 980, 1000], 'audio ahead of the next key frame gets its own cluster; a key frame starts one')
  assert.deepEqual(blocks(clusters[0]!).map((b) => [b.track, b.rel, b.key]), [
    [1, 0, true], [2, 0, true], [2, 20, true], [1, 33, false], [2, 40, true], [2, 60, true], [1, 67, false],
  ], 'blocks of both tracks interleaved by time')
  assert.deepEqual(blocks(clusters[1]!).map((b) => [b.track, b.rel, b.key]), [[2, 0, true]])
  assert.deepEqual(blocks(clusters[2]!).map((b) => [b.track, b.rel, b.key]), [[1, 0, true], [2, 0, true], [1, 33, false]])
})

test('WebM: a recording taken as one blob is finished: sizes, duration, a seek head and cues', () => {
  const muxer = new WebmMuxer()
  firstSlice(muxer)
  secondSlice(muxer)
  const [whole] = muxer.take(true)
  const [top] = parse(whole!)
  const segment = top[1]!
  assert.equal(segment.size, whole!.length - (segment.body.byteOffset - whole!.byteOffset), 'the segment knows its size')
  const info = child(segment, 0x1549a966)
  assert.ok(Math.abs(new DataView(child(info, 0x4489).body.buffer, child(info, 0x4489).body.byteOffset).getFloat64(0) - 1066.666) < 0.01, 'duration in ms')
  const clusters = clustersOf(segment)
  assert.equal(clusters.length, 3)
  assert.ok(clusters.every((c) => c.size !== null))
  const start = segment.body.byteOffset - whole!.byteOffset
  const seeks = child(segment, 0x114d9b74).children.map((s) => [Array.from(child(s, 0x53ab).body), uint(child(s, 0x53ac))] as const)
  assert.deepEqual(seeks.map(([id]) => id.map((b) => b.toString(16).padStart(2, '0')).join('')), ['1549a966', '1654ae6b', '1f43b675', '1c53bb6b'], 'Info, Tracks, the first Cluster and Cues, as Chrome lists them')
  for (const [id, position] of seeks) assert.deepEqual(Array.from(whole!.subarray(start + position, start + position + id.length)), id, `the seek head points at ${id}`)
  const cues = child(segment, 0x1c53bb6b).children
  assert.deepEqual(cues.map((p) => uint(child(p, 0xb3))), [0, 1000], 'a cue for each video key frame')
  const positions = cues.map((point) => uint(child(child(point, 0xb7), 0xf1)))
  const clusterAt = (position: number) => clusters.findIndex((c) => c.body.byteOffset - whole!.byteOffset - start <= position + 12 && c.body.byteOffset - whole!.byteOffset - start > position)
  assert.deepEqual(positions.map(clusterAt), [0, 2], 'each cue points at the cluster holding its key frame')
  assert.deepEqual(cues.map((p) => uint(child(child(p, 0xb7), 0xf7))), [1, 1], 'cued on the video track')
  assert.equal(muxer.take(true).length, 0, 'the clusters went out with the blob')
})

test('WebM: a cluster ends before a block would be more than 32767 ms past its timecode', () => {
  const muxer = new WebmMuxer()
  const only: TrackInfo[] = [tracks[1]!]
  muxer.fragment(only, [{ track: 1, base: 0, samples: [audio(0), audio(32_767_000), audio(32_768_000), audio(70_000_000)] }])
  const [top] = parse(join(muxer.take(false)))
  const clusters = clustersOf(top[1]!)
  assert.deepEqual(clusters.map((c) => uint(child(c, 0xe7))), [0, 32_768, 70_000])
  assert.deepEqual(clusters.map((c) => blocks(c).map((b) => b.rel)), [[0, 32_767], [0], [0]])
})

test('WebM: audio-only recordings cue every cluster on the audio track', () => {
  const muxer = new WebmMuxer()
  const only: TrackInfo[] = [tracks[1]!]
  muxer.fragment(only, [{ track: 1, base: 0, samples: [audio(0), audio(20_000)] }])
  muxer.fragment(only, [{ track: 1, base: 40_000, samples: [audio(1_000_000)] }])
  const [top] = parse(muxer.take(true)[0]!)
  const segment = top[1]!
  assert.deepEqual(child(segment, 0x1654ae6b).children.map((e) => uint(child(e, 0x83))), [2])
  const cues = child(segment, 0x1c53bb6b).children
  assert.deepEqual(cues.map((p) => [uint(child(p, 0xb3)), uint(child(child(p, 0xb7), 0xf7))]), [[0, 1], [1000, 1]])
})
