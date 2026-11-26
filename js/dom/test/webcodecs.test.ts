import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

type Event = Record<string, unknown>

function fakeCodecs() {
  const open = new Map<number, { config: Record<string, unknown>; emit: (e: Event) => void }>()
  const calls: string[] = []
  let next = 1
  const later = (fn: () => void) => setTimeout(fn, 1)
  const native = {
    supported: (config: Record<string, unknown>) =>
      String(config.codec).startsWith('avc1.') || config.codec === 'mp4a.40.2' || config.codec === 'fail.on.decode' || (config.codec === 'opus' && config.kind === 'audio-encoder'),

    open(config: Record<string, unknown>, emit: (e: Event) => void) {
      const id = next++
      open.set(id, { config, emit })
      calls.push(`open ${config.kind} ${config.codec} ${config.description ? (config.description as number[]).length : '-'} ${config.codedWidth ?? '-'}`)
      return id
    },
    decode(id: number, data: Uint8Array, timestamp: number, duration: number | undefined, key: boolean) {
      const codec = open.get(id)
      if (!codec) return false
      calls.push(`decode ${id} ${data.length} ${timestamp} ${duration} ${key}`)
      later(() => {
        codec.emit({ type: 'taken' })
        if (codec.config.codec === 'fail.on.decode') return codec.emit({ type: 'error', message: 'the decoder broke' })
        if (codec.config.kind === 'audio-decoder') {
          return codec.emit({ type: 'sound', timestamp, sampleRate: 48000, channels: 2, frames: 2, data: new Float32Array([0.5, -0.5, 0.25, -1]) })
        }
        codec.emit({ type: 'picture', width: 2, height: 2, timestamp, duration: duration ?? null, data: new Uint8Array(16).fill(timestamp % 256) })
      })
      return true
    },
    flush(id: number, flush: number) {
      const codec = open.get(id)
      if (!codec) return false
      calls.push(`flush ${id} ${flush}`)
      later(() => later(() => codec.emit({ type: 'flushed', id: flush })))
      return true
    },
    close(id: number) {
      calls.push(`close ${id}`)
      open.delete(id)
    },
    encodeVideo(id: number, rgba: Uint8Array, width: number, height: number, timestamp: number, duration: number | undefined, key: boolean) {
      const codec = open.get(id)
      if (!codec) return false
      calls.push(`encodeVideo ${id} ${rgba.length} ${width}x${height} ${timestamp} ${duration} ${key} ${rgba[0]}`)
      const first = !calls.some((c, i) => i < calls.length - 1 && c.startsWith(`encodeVideo ${id} `))
      later(() => {
        codec.emit({ type: 'taken' })
        codec.emit({ type: 'chunk', timestamp, duration: duration ?? null, key: first || key, data: new Uint8Array([1, 2, 3]),
          ...(first ? { description: new Uint8Array([1, 0x42]), codedWidth: width, codedHeight: height } : { codedWidth: null, codedHeight: null }) })
      })
      return true
    },
    encodeAudio(id: number, planar: Float32Array, timestamp: number, sampleRate: number, channels: number, frames: number) {
      const codec = open.get(id)
      if (!codec) return false
      calls.push(`encodeAudio ${id} ${planar.length} ${timestamp} ${sampleRate} ${channels} ${frames} ${planar[1]}`)
      const first = !calls.some((c, i) => i < calls.length - 1 && c.startsWith(`encodeAudio ${id} `))
      later(() => {
        codec.emit({ type: 'taken' })
        codec.emit({ type: 'chunk', timestamp, duration: 21333, key: true, data: new Uint8Array([9]), codedWidth: null, codedHeight: null,
          ...(first && codec.config.aacFormat !== 'adts' && { description: new Uint8Array([0x11, 0x88]) }) })
      })
      return true
    },
  }
  return { native, calls }
}

test('EncodedVideoChunk: its fields, a copy of its data, copyTo, and what it refuses', async () => {
  using web = await page(undefined, { codecs: fakeCodecs().native as never })
  const out = web.json<Record<string, unknown>>(`(() => {
    const data = new Uint8Array([1, 2, 3])
    const c = new EncodedVideoChunk({ type: 'key', timestamp: -5, duration: 40, data })
    data[0] = 9
    const into = new Uint8Array(4)
    c.copyTo(into)
    const errors = []
    for (const make of [
      () => new EncodedVideoChunk({ type: 'both', timestamp: 0, data }),
      () => new EncodedVideoChunk({ type: 'key', data }),
      () => new EncodedVideoChunk({ type: 'key', timestamp: 0 }),
      () => new EncodedVideoChunk({ type: 'key', timestamp: 0, duration: -1, data }),
      () => c.copyTo(new Uint8Array(2)),
    ]) { try { make(); errors.push('none') } catch (e) { errors.push(e.name) } }
    const a = new EncodedAudioChunk({ type: 'delta', timestamp: 7, data: new ArrayBuffer(2) })
    return { type: c.type, timestamp: c.timestamp, duration: c.duration, byteLength: c.byteLength, copied: Array.from(into), errors,
      audio: [a.type, a.timestamp, a.duration, a.byteLength], tag: Object.prototype.toString.call(c), hidden: 'bytes' in EncodedVideoChunk }
  })()`)
  assert.deepEqual(out, {
    type: 'key', timestamp: -5, duration: 40, byteLength: 3, copied: [1, 2, 3, 0], errors: ['TypeError', 'TypeError', 'TypeError', 'TypeError', 'TypeError'],
    audio: ['delta', 7, null, 2], tag: '[object EncodedVideoChunk]', hidden: false,
  })
})

test('VideoDecoder: isConfigSupported, configure, decode to VideoFrames, the queue and dequeue, flush', async () => {
  const codecs = fakeCodecs()
  using web = await page(undefined, { codecs: codecs.native as never })
  web.run(`
    globalThis.log = []
    globalThis.decoder = new VideoDecoder({
      output: (f) => { log.push('frame ' + f.timestamp + ' ' + f.codedWidth + 'x' + f.codedHeight + ' ' + f.format + ' ' + f.duration); f.close() },
      error: (e) => log.push('error ' + e.name),
    })
    decoder.ondequeue = () => log.push('dequeue ' + decoder.decodeQueueSize)
    globalThis.support = Promise.all([
      VideoDecoder.isConfigSupported({ codec: 'avc1.42001e', codedWidth: 64, codedHeight: 48, extra: 1 }),
      VideoDecoder.isConfigSupported({ codec: 'vp8' }),
      VideoDecoder.isConfigSupported({ codec: '' }).catch((e) => e.name),
      VideoDecoder.isConfigSupported({ codec: 'avc1.42001e', codedWidth: 64 }).catch((e) => e.name),
    ])
  `)
  const support = await web.run<Promise<unknown>>('support.then((r) => JSON.stringify(r))')
  assert.deepEqual(JSON.parse(support as string), [
    { supported: true, config: { codec: 'avc1.42001e', codedWidth: 64, codedHeight: 48 } },
    { supported: false, config: { codec: 'vp8' } },
    'TypeError',
    'TypeError',
  ])
  const early = web.json<string[]>(`(() => {
    const out = [decoder.state]
    try { decoder.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1) })) } catch (e) { out.push(e.name) }
    decoder.configure({ codec: 'avc1.42001e', description: new Uint8Array([1, 2]), codedWidth: 64, codedHeight: 48 })
    out.push(decoder.state)
    try { decoder.decode(new EncodedVideoChunk({ type: 'delta', timestamp: 0, data: new Uint8Array(1) })) } catch (e) { out.push(e.name) }
    for (const [t, type] of [[0, 'key'], [40, 'delta'], [80, 'delta']]) decoder.decode(new EncodedVideoChunk({ type, timestamp: t, duration: 40, data: new Uint8Array(3) }))
    out.push(decoder.decodeQueueSize)
    globalThis.flushed = decoder.flush().then(() => log.push('flushed'))
    return out
  })()`)
  assert.deepEqual(early, ['unconfigured', 'InvalidStateError', 'configured', 'DataError', 3])
  await web.run('flushed')
  const log = web.json<string[]>('log')
  assert.deepEqual(log.filter((l) => l.startsWith('frame') || l === 'flushed'), ['frame 0 2x2 RGBA 40', 'frame 40 2x2 RGBA 40', 'frame 80 2x2 RGBA 40', 'flushed'])
  assert.equal(log.filter((l) => l.startsWith('dequeue')).at(-1), 'dequeue 0', 'every input taken: the queue is empty and dequeue fired')
  assert.deepEqual(codecs.calls.slice(0, 2), ['open video-decoder avc1.42001e 2 64', 'decode 1 3 0 40 true'])
  const after = web.json<string[]>(`(() => {
    const out = []
    try { decoder.decode(new EncodedVideoChunk({ type: 'delta', timestamp: 120, data: new Uint8Array(1) })) } catch (e) { out.push('after flush ' + e.name) }
    decoder.close()
    out.push(decoder.state)
    try { decoder.configure({ codec: 'avc1.42001e' }) } catch (e) { out.push(e.name) }
    return out
  })()`)
  assert.deepEqual(after, ['after flush DataError', 'closed', 'InvalidStateError'])
  assert.equal(codecs.calls.at(-1), 'close 1')
})

test('VideoDecoder: reset rejects a pending flush, an unsupported config and a decoder error close it', async () => {
  const codecs = fakeCodecs()
  using web = await page(undefined, { codecs: codecs.native as never })
  web.run(`
    globalThis.log = []
    const make = () => new VideoDecoder({ output: (f) => { log.push('frame'); f.close() }, error: (e) => log.push('error ' + e.name + ' ' + e.message) })
    globalThis.a = make()
    a.configure({ codec: 'avc1.42001e' })
    a.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1) }))
    globalThis.reset = a.flush().catch((e) => log.push('flush ' + e.name))
    a.reset()
    log.push('after reset ' + a.state + ' ' + a.decodeQueueSize)
    globalThis.b = make()
    b.configure({ codec: 'vp8' })
    globalThis.c = make()
    c.configure({ codec: 'fail.on.decode' })
    c.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1) }))
    globalThis.broken = c.flush().catch((e) => log.push('c flush ' + e.name))
  `)
  await web.run('Promise.all([reset, broken])')
  await web.wait(5)
  const log = web.json<string[]>('log')
  assert.ok(log.includes('flush AbortError'), log.join(' | '))
  assert.ok(log.includes('after reset unconfigured 0'), log.join(' | '))
  assert.ok(log.includes('error NotSupportedError Unsupported configuration.'), log.join(' | '))
  assert.ok(log.includes('error EncodingError the decoder broke'), log.join(' | '))
  assert.ok(log.includes('c flush EncodingError'), 'a flush pending when the codec fails is rejected with that error')
  assert.ok(!log.includes('frame'), 'nothing from the reset codec reaches the page')
  assert.deepEqual(web.json('[a.state, b.state, c.state]'), ['unconfigured', 'closed', 'closed'])
})

test('AudioData: attributes, allocationSize and copyTo in every format, byte for byte as Chrome converts', async () => {
  using web = await page(undefined, { codecs: fakeCodecs().native as never })
  const out = web.json<Record<string, unknown>>(`(() => {
    const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('')
    const d = new AudioData({ format: 's16', sampleRate: 8000, numberOfFrames: 4, numberOfChannels: 2, timestamp: 5, data: new Int16Array([0, 16384, -32768, 32767, 100, -100, 1, 2]) })
    const out = { format: d.format, duration: d.duration, sizes: {}, copies: {} }
    for (const format of ['u8', 's16', 's32', 'f32', 'u8-planar', 's16-planar', 's32-planar', 'f32-planar']) {
      for (const planeIndex of [0, 1]) {
        try {
          out.sizes[format + planeIndex] = d.allocationSize({ planeIndex, format })
          const buf = new ArrayBuffer(out.sizes[format + planeIndex])
          d.copyTo(buf, { planeIndex, format })
          out.copies[format + planeIndex] = hex(buf)
        } catch (e) { out.sizes[format + planeIndex] = e.name }
      }
    }
    out.sizes.frameOffset = d.allocationSize({ planeIndex: 1, format: 'f32-planar', frameOffset: 1, frameCount: 2 })
    const part = new Float32Array(2)
    d.copyTo(part, { planeIndex: 1, format: 'f32-planar', frameOffset: 2 })
    out.part = Array.from(part, (v) => Math.round(v * 1e4) / 1e4)
    const wide = new AudioData({ format: 's32', sampleRate: 1, numberOfFrames: 2, numberOfChannels: 2, timestamp: 0, data: new Int32Array([1073741823, -7, 2147483647, -2147483648]) })
    const right = new Int32Array(2)
    wide.copyTo(right, { planeIndex: 1, format: 's32-planar' })
    out.exact = Array.from(right)
    const c = d.clone(); d.close(); out.closed = [d.format, d.sampleRate, d.numberOfFrames, d.duration, d.timestamp, c.format]
    out.errors = []
    for (const run of [
      () => d.clone(),
      () => c.allocationSize({ planeIndex: 0, frameOffset: 4 }),
      () => c.copyTo(new ArrayBuffer(4), { planeIndex: 0 }),
      () => new AudioData({ format: 'f32', sampleRate: 0, numberOfFrames: 1, numberOfChannels: 1, timestamp: 0, data: new Float32Array(1) }),
      () => new AudioData({ format: 'f64', sampleRate: 1, numberOfFrames: 1, numberOfChannels: 1, timestamp: 0, data: new Float32Array(1) }),
      () => new AudioData({ format: 'f32', sampleRate: 1, numberOfFrames: 2, numberOfChannels: 1, timestamp: 0, data: new Float32Array(1) }),
    ]) { try { run(); out.errors.push('none') } catch (e) { out.errors.push(e.name) } }
    const buffer = new Float32Array([0.5]).buffer
    const moved = new AudioData({ format: 'f32', sampleRate: 1, numberOfFrames: 1, numberOfChannels: 1, timestamp: 0, data: buffer, transfer: [buffer] })
    out.transfer = [buffer.byteLength, moved.numberOfFrames]
    return out
  })()`)
  const errorName = (v: unknown) => (typeof v === 'string' ? v.split(':')[0] : v)
  const chromeSizes = Object.fromEntries(Object.entries(CHROME_AUDIODATA.sizes).map(([k, v]) => [k, errorName(v)]))
  assert.deepEqual({ format: out.format, duration: out.duration, sizes: out.sizes, copies: out.copies, closed: out.closed }, { ...CHROME_AUDIODATA, sizes: chromeSizes })
  assert.deepEqual(out.part, [-0.0031, 0.0001])
  assert.deepEqual(out.exact, [-7, -2147483648], 'the same sample type moves between layouts untouched')
  assert.deepEqual(out.errors, ['InvalidStateError', 'RangeError', 'RangeError', 'TypeError', 'TypeError', 'TypeError'])
  assert.deepEqual(out.transfer, [0, 1])
})

test('AudioDecoder: isConfigSupported, decode to f32-planar AudioData, flush and the key chunk rule', async () => {
  const codecs = fakeCodecs()
  using web = await page(undefined, { codecs: codecs.native as never })
  web.run(`
    globalThis.log = []
    globalThis.decoder = new AudioDecoder({
      output: (d) => {
        const right = new Float32Array(d.numberOfFrames)
        d.copyTo(right, { planeIndex: 1 })
        log.push([d.timestamp, d.format, d.sampleRate, d.numberOfChannels, d.numberOfFrames, d.duration, ...right].join(' '))
        d.close()
      },
      error: (e) => log.push('error ' + e.name),
    })
    globalThis.support = Promise.all([
      AudioDecoder.isConfigSupported({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, description: new Uint8Array([0x11, 0x90]), extra: 1 }),
      AudioDecoder.isConfigSupported({ codec: 'vorbis', sampleRate: 48000, numberOfChannels: 2 }),
      AudioDecoder.isConfigSupported({ codec: 'opus', numberOfChannels: 2 }).catch((e) => e.name),
      AudioDecoder.isConfigSupported({ codec: 'opus', sampleRate: 0, numberOfChannels: 2 }).catch((e) => e.name),
    ]).then((r) => JSON.stringify(r, (k, v) => v instanceof Uint8Array ? Array.from(v) : v))
  `)
  assert.deepEqual(JSON.parse(await web.run<Promise<string>>('support')), [
    { supported: true, config: { codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, description: [17, 144] } },
    { supported: false, config: { codec: 'vorbis', sampleRate: 48000, numberOfChannels: 2 } },
    'TypeError',
    'TypeError',
  ])
  const early = web.json<string[]>(`(() => {
    const out = []
    decoder.configure({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, description: new Uint8Array([0x11, 0x90]) })
    try { decoder.decode(new EncodedAudioChunk({ type: 'delta', timestamp: 0, data: new Uint8Array(1) })) } catch (e) { out.push(e.name) }
    try { decoder.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1) })) } catch (e) { out.push(e.name) }
    decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: 1000, data: new Uint8Array(4) }))
    out.push(decoder.decodeQueueSize)
    globalThis.flushed = decoder.flush().then(() => log.push('flushed'))
    return out
  })()`)
  assert.deepEqual(early, ['DataError', 'TypeError', 1])
  await web.run('flushed')
  assert.deepEqual(web.json<string[]>('log').filter((l) => !l.startsWith('dequeue')), ['1000 f32-planar 48000 2 2 41 0.25 -1', 'flushed'])
  assert.equal(codecs.calls[0], 'open audio-decoder mp4a.40.2 2 -')
})

const CHROME_AUDIODATA = {
  "format": "s16",
  "duration": 500,
  "sizes": {
    "u80": 8,
    "u81": "RangeError: Failed to execute 'allocationSize' on 'AudioData': Invalid planeIndex.",
    "s160": 16,
    "s161": "RangeError: Failed to execute 'allocationSize' on 'AudioData': Invalid planeIndex.",
    "s320": 32,
    "s321": "RangeError: Failed to execute 'allocationSize' on 'AudioData': Invalid planeIndex.",
    "f320": 32,
    "f321": "RangeError: Failed to execute 'allocationSize' on 'AudioData': Invalid planeIndex.",
    "u8-planar0": 4,
    "u8-planar1": 4,
    "s16-planar0": 8,
    "s16-planar1": 8,
    "s32-planar0": 16,
    "s32-planar1": 16,
    "f32-planar0": 16,
    "f32-planar1": 16,
    "frameOffset": 8
  },
  "copies": {
    "u80": "80bf00ff807f8080",
    "s160": "000000400080ff7f64009cff01000200",
    "s320": "000000000080004000000080ffffff7fc800640000009cff0200010004000200",
    "f320": "000000000001003f000080bf0000803f9001483b000048bb0001003800018038",
    "u8-planar0": "80008080",
    "u8-planar1": "bfff7f80",
    "s16-planar0": "0000008064000100",
    "s16-planar1": "0040ff7f9cff0200",
    "s32-planar0": "0000000000000080c800640002000100",
    "s32-planar1": "00800040ffffff7f00009cff04000200",
    "f32-planar0": "00000000000080bf9001483b00010038",
    "f32-planar1": "0001003f0000803f000048bb00018038"
  },
  "closed": [
    null,
    0,
    0,
    0,
    5,
    "s16"
  ]
}

test('VideoEncoder: isConfigSupported copies as Chrome, encode with metadata, key frames, closed frames', async () => {
  const codecs = fakeCodecs()
  using web = await page(undefined, { codecs: codecs.native as never })
  web.run(`
    globalThis.log = []
    globalThis.encoder = new VideoEncoder({
      output: (chunk, meta) => log.push([chunk.type, chunk.timestamp, chunk.duration, chunk.byteLength, JSON.stringify(meta, (k, v) => v instanceof ArrayBuffer ? Array.from(new Uint8Array(v)) : v)].join(' ')),
      error: (e) => log.push('error ' + e.name),
    })
    globalThis.support = Promise.all([
      VideoEncoder.isConfigSupported({ codec: 'avc1.42001f', width: 320, height: 240, bitrate: 1e6, framerate: 30, avc: { format: 'annexb' }, latencyMode: 'realtime', bitrateMode: 'variable', unknownKey: 1 }),
      VideoEncoder.isConfigSupported({ codec: 'avc1.42001f', width: 320, height: 240, scalabilityMode: 'L1T3' }),
      VideoEncoder.isConfigSupported({ codec: 'avc1.42001f', width: 320, height: 240, alpha: 'keep' }),
      VideoEncoder.isConfigSupported({ codec: 'vp8', width: 320, height: 240 }),
      VideoEncoder.isConfigSupported({ codec: 'avc1.42001f', width: 0, height: 240 }).catch((e) => e.name),
      VideoEncoder.isConfigSupported({ codec: 'avc1.42001f', width: 320, height: 240, latencyMode: 'fast' }).catch((e) => e.name),
    ]).then((r) => JSON.stringify(r))
  `)
  const support = JSON.parse(await web.run<Promise<string>>('support'))
  assert.equal(JSON.stringify(support[0].config), JSON.stringify(CHROME_ENCODER_CONFIG), 'the same members in the same order as Chrome')
  assert.deepEqual(support.map((r: { supported?: boolean } | string) => (typeof r === 'string' ? r : r.supported)), [true, false, false, false, 'TypeError', 'TypeError'])
  const early = web.json<string[]>(`(() => {
    const out = []
    const frame = (t) => new VideoFrame(new Uint8Array(320 * 240 * 4).fill(t / 1000), { format: 'RGBA', codedWidth: 320, codedHeight: 240, timestamp: t, duration: 1000 })
    try { encoder.encode(frame(0)) } catch (e) { out.push(e.name) }
    encoder.configure({ codec: 'avc1.42001f', width: 320, height: 240, bitrate: 1e6 })
    const closed = frame(0); closed.close()
    try { encoder.encode(closed) } catch (e) { out.push(e.name) }
    for (const t of [0, 1000, 2000]) { const f = frame(t); encoder.encode(f, { keyFrame: t === 2000 }); f.close() }
    out.push(encoder.encodeQueueSize)
    globalThis.flushed = encoder.flush().then(() => log.push('flushed'))
    return out
  })()`)
  assert.deepEqual(early, ['InvalidStateError', 'TypeError', 3])
  await web.run('flushed')
  assert.deepEqual(codecs.calls.filter((c) => c.startsWith('encodeVideo')), [
    'encodeVideo 1 307200 320x240 0 1000 false 0',
    'encodeVideo 1 307200 320x240 1000 1000 false 1',
    'encodeVideo 1 307200 320x240 2000 1000 true 2',
  ])
  const decoderConfig = { codec: 'avc1.42001f', codedHeight: 240, codedWidth: 320, colorSpace: { fullRange: false, matrix: 'bt709', primaries: 'bt709', transfer: 'iec61966-2-1' },
    description: [1, 0x42], flip: false, hardwareAcceleration: 'no-preference', rotation: 0 }
  assert.deepEqual(web.json<string[]>('log').filter((l) => !l.startsWith('dequeue')), [
    `key 0 1000 3 ${JSON.stringify({ decoderConfig })}`,
    'delta 1000 1000 3 {}',
    'key 2000 1000 3 {}',
    'flushed',
  ])
})

const CHROME_ENCODER_CONFIG = {"alpha": "discard", "avc": {"format": "annexb"}, "bitrate": 1000000, "bitrateMode": "variable", "codec": "avc1.42001f", "contentHint": "", "framerate": 30, "hardwareAcceleration": "no-preference", "height": 240, "latencyMode": "realtime", "width": 320}

test('AudioEncoder: isConfigSupported copies as Chrome, encode AudioData, decoderConfig on the first chunk', async () => {
  const codecs = fakeCodecs()
  using web = await page(undefined, { codecs: codecs.native as never })
  web.run(`
    globalThis.log = []
    const make = () => new AudioEncoder({
      output: (chunk, meta) => log.push([chunk.type, chunk.timestamp, chunk.duration, chunk.byteLength, JSON.stringify(meta, (k, v) => v instanceof ArrayBuffer ? Array.from(new Uint8Array(v)) : v)].join(' ')),
      error: (e) => log.push('error ' + e.name),
    })
    globalThis.encoder = make()
    globalThis.adts = make()
    globalThis.support = Promise.all([
      AudioEncoder.isConfigSupported({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2, bitrate: 64000, opus: { frameDuration: 10000, complexity: 5 }, unknownKey: 1 }),
      AudioEncoder.isConfigSupported({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, aac: { format: 'adts' } }),
      AudioEncoder.isConfigSupported({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, bitrateMode: 'constant' }),
      AudioEncoder.isConfigSupported({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2, opus: { useinbandfec: true } }),
      AudioEncoder.isConfigSupported({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2, opus: { format: 'ogg' } }),
      AudioEncoder.isConfigSupported({ codec: 'mp4a.40.2', numberOfChannels: 2 }).catch((e) => e.name),
      AudioEncoder.isConfigSupported({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, aac: { format: 'raw' } }).catch((e) => e.name),
    ]).then((r) => JSON.stringify(r))
  `)
  const support = JSON.parse(await web.run<Promise<string>>('support'))
  assert.equal(JSON.stringify(support[0].config), JSON.stringify(CHROME_AUDIO_ENCODER_CONFIG))
  assert.equal(support[0].supported, true)
  assert.deepEqual(support.slice(1).map((r: { supported?: boolean; config?: unknown } | string) => (typeof r === 'string' ? r : [r.supported, r.config])), [
    [true, { aac: { format: 'adts' }, bitrateMode: 'variable', codec: 'mp4a.40.2', numberOfChannels: 2, sampleRate: 48000 }],
    [false, { bitrateMode: 'constant', codec: 'mp4a.40.2', numberOfChannels: 2, sampleRate: 48000 }],
    [false, { bitrateMode: 'variable', codec: 'opus', numberOfChannels: 2, opus: { application: 'audio', format: 'opus', frameDuration: 20000, packetlossperc: 0, signal: 'auto', usedtx: false, useinbandfec: true }, sampleRate: 48000 }],
    [false, { bitrateMode: 'variable', codec: 'opus', numberOfChannels: 2, opus: { application: 'audio', format: 'ogg', frameDuration: 20000, packetlossperc: 0, signal: 'auto', usedtx: false, useinbandfec: false }, sampleRate: 48000 }],
    'TypeError',
    'TypeError',
  ])
  const early = web.json<string[]>(`(() => {
    const out = []
    const data = (t) => new AudioData({ format: 's16', sampleRate: 48000, numberOfFrames: 2, numberOfChannels: 2, timestamp: t, data: new Int16Array([0, 16384, 0, -32768]) })
    encoder.configure({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2 })
    adts.configure({ codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2, aac: { format: 'adts' } })
    const closed = data(0); closed.close()
    try { encoder.encode(closed) } catch (e) { out.push(e.name) }
    for (const t of [1000, 22333]) { const d = data(t); encoder.encode(d); d.close() }
    adts.encode(data(0))
    out.push(encoder.encodeQueueSize)
    globalThis.flushed = Promise.all([encoder.flush(), adts.flush()]).then(() => log.push('flushed'))
    return out
  })()`)
  assert.deepEqual(early, ['TypeError', 2])
  await web.run('flushed')
  assert.equal(codecs.calls.find((c) => c.startsWith('encodeAudio 1 ')), 'encodeAudio 1 4 1000 48000 2 2 0', 'f32-planar: the left channel first')
  const lines = web.json<string[]>('log').filter((l) => !l.startsWith('dequeue'))
  assert.deepEqual([...lines].sort(), [
    'flushed',
    'key 0 21333 1 ' + JSON.stringify({ decoderConfig: { codec: 'mp4a.40.2', numberOfChannels: 2, sampleRate: 48000 } }),
    'key 1000 21333 1 ' + JSON.stringify({ decoderConfig: { codec: 'mp4a.40.2', description: [0x11, 0x88], numberOfChannels: 2, sampleRate: 48000 } }),
    'key 22333 21333 1 {}',
  ])
  assert.ok(lines.indexOf('key 22333 21333 1 {}') > lines.findIndex((l) => l.startsWith('key 1000')), 'one encoder answers in order')
})

const CHROME_AUDIO_ENCODER_CONFIG = {"bitrate": 64000, "bitrateMode": "variable", "codec": "opus", "numberOfChannels": 2, "opus": {"application": "audio", "complexity": 5, "format": "opus", "frameDuration": 10000, "packetlossperc": 0, "signal": "auto", "usedtx": false, "useinbandfec": false}, "sampleRate": 48000}
