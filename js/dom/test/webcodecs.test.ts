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
    supported: (config: Record<string, unknown>) => String(config.codec).startsWith('avc1.') || config.codec === 'fail.on.decode',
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
    encodeVideo: () => false,
    encodeAudio: () => false,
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
