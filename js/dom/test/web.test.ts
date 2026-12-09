import assert from 'node:assert/strict'
import { test } from 'node:test'
import vm from 'node:vm'
import { bundle, createWeb, page } from './harness.ts'
import { MockHost } from './mock/host.ts'
import { MockStorage } from './mock/storage.ts'

test('fetch and XMLHttpRequest: same-origin assets only, data: and blob: URLs; the rest is refused', async () => {
  using web = createWeb()
  web.host.assets.set('/ui/data.json', '{"a":1}')
  await web.internals.loadPage('<!doctype html><html><body></body></html>')
  const result = await web.run<Promise<string>>(`(async () => {
    const out = []
    const r = await fetch('/ui/data.json')
    out.push(r.ok, r.status, r.headers.get('content-type'), JSON.stringify(await r.json()))
    out.push(await (await fetch('data:text/plain;base64,aGk=')).text())
    const url = URL.createObjectURL(new Blob(['blob body'], { type: 'text/plain' }))
    out.push(await (await fetch(url)).text())
    out.push(await (await fetch(url + '#part')).text())
    for (const bad of ['https://example.com/x', '/missing']) {
      try { await fetch(bad); out.push('fetched?') } catch (e) { out.push(e instanceof TypeError) }
    }
    const xhr = new XMLHttpRequest()
    await new Promise((resolve) => { xhr.onload = resolve; xhr.open('GET', '/ui/data.json'); xhr.responseType = 'json'; xhr.send() })
    out.push(xhr.status, xhr.response.a)
    const controller = new AbortController(); controller.abort()
    try { await fetch('/ui/data.json', { signal: controller.signal }) } catch (e) { out.push(e.name) }
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), [true, 200, 'application/json', '{"a":1}', 'hi', 'blob body', 'blob body', true, true, 200, 1, 'AbortError'])
})

test('storage, location / history, matchMedia, navigator, screen, viewport', async () => {
  const storage = new MockStorage({ theme: 'dark' })
  using web = createWeb({ url: 'http://acde.local/index.html#desk', storage })
  web.dom.media['prefers-reduced-motion'] = 'reduce'
  await web.internals.loadPage('<!doctype html><html><body></body></html>')
  const result = web.json(`(() => {
    const out = {}
    out.storage = [localStorage.getItem('theme'), localStorage.theme, localStorage.length]
    localStorage.name = 'ada'
    localStorage.setItem('n', 2)
    delete localStorage.theme
    out.storageAfter = [localStorage.getItem('name'), localStorage.n, 'theme' in localStorage, Object.keys(localStorage).join()]
    sessionStorage.setItem('s', '1')
    out.location = [location.href, location.hash, location.pathname, location.origin]
    globalThis.hashes = []
    addEventListener('hashchange', (e) => hashes.push(e.newURL))
    location.hash = 'setup'
    history.replaceState({ step: 1 }, '', '?wp=2#setup')
    out.history = [location.search, location.hash, history.state.step, history.length]
    const mq = matchMedia('(prefers-reduced-motion: reduce)')
    out.media = [mq.matches, matchMedia('(min-width: 1000px)').matches, matchMedia('(max-width: 1000px)').matches]
    out.nav = [navigator.platform, navigator.language, typeof navigator.clipboard.writeText, navigator.userAgent.includes('Chrome')]
    out.ua = / acde\\/\\d+\\.\\d+\\.\\d+$/.test(navigator.userAgent)
    out.view = [innerWidth, innerHeight, devicePixelRatio, screen.width]
    return out
  })()`)
  assert.deepEqual(result, {
    storage: ['dark', 'dark', 1],
    storageAfter: ['ada', '2', false, 'name,n'],
    location: ['http://acde.local/index.html#desk', '#desk', '/index.html', 'http://acde.local'],
    history: ['?wp=2', '#setup', 1, 2],
    media: [true, true, false],
    nav: ['Linux x86_64', 'en-US', 'function', false],
    ua: true,
    view: [1280, 800, 1, 1280],
  })
  assert.deepEqual(Object.fromEntries(storage.items), { name: 'ada', n: '2' })
  await web.wait(5)
  assert.deepEqual(web.json('hashes'), ['http://acde.local/index.html#setup'])
  web.run('globalThis.mediaLog = []; matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", (e) => mediaLog.push(e.matches))')
  web.dom.media['prefers-reduced-motion'] = 'no-preference'
  web.internals.mediaChanged()
  assert.deepEqual(web.json('mediaLog'), [false])
  web.run('globalThis.resized = 0; addEventListener("resize", () => resized++)')
  web.dom.view = { width: 800, height: 600, scale: 2 }
  web.internals.resize()
  assert.deepEqual(web.json('[resized, innerWidth, devicePixelRatio]'), [1, 800, 2])
})

test('encoding, URL, structuredClone, crypto, atob, MessageChannel, AbortSignal.timeout, console', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = []
    const bytes = new TextEncoder().encode('héllo 你好')
    out.push(bytes.length, new TextDecoder().decode(bytes))
    const d = new TextDecoder()
    out.push(d.decode(bytes.subarray(0, 2), { stream: true }) + d.decode(bytes.subarray(2)))
    const u = new URL('../a/b?x=1&y=2#h', 'http://acde.local/ui/app/')
    u.searchParams.set('x', '3')
    out.push(u.href, u.searchParams.get('y'), new URLSearchParams({ a: 'b c' }).toString())
    const clone = structuredClone({ a: [1, { b: 2 }], d: new Date(0) })
    out.push(clone.a[1].b, clone.d.getTime())
    out.push(crypto.getRandomValues(new Uint8Array(4)).length, crypto.randomUUID().length, btoa('hi'), atob('aGk='))
    const channel = new MessageChannel()
    const got = await new Promise((resolve) => { channel.port1.onmessage = (e) => resolve(e.data); channel.port2.postMessage({ hi: 1 }) })
    out.push(got.hi)
    const signal = AbortSignal.timeout(1)
    await new Promise((resolve) => signal.addEventListener('abort', resolve))
    out.push(signal.reason.name)
    console.log('logged %s %d', 'x', 5, { k: [1] })
    console.warn(document.body)
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), [13, 'héllo 你好', 'héllo 你好', 'http://acde.local/ui/a/b?x=3&y=2#h', '2', 'a=b+c', 2, 0, 4, 36, 'aGk=', 'hi', 1, 'TimeoutError'])
  assert.deepEqual(web.host.logs, [[0, 'logged x 5 { k: [ 1 ] }'], [1, '<body>']])
})

test('crypto.subtle.digest: SHA-1/256/384/512 off the page thread, input copied at call time, WebCrypto errors', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = {}
    const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('')
    const abc = new TextEncoder().encode('abc')
    out.same = crypto.subtle === crypto.subtle
    out.iface = [crypto.subtle instanceof SubtleCrypto, Object.prototype.toString.call(crypto.subtle), typeof SubtleCrypto]
    try { new SubtleCrypto(); out.construct = 'made' } catch (e) { out.construct = e instanceof TypeError }
    out.others = ['encrypt', 'decrypt', 'sign', 'verify', 'generateKey', 'importKey', 'exportKey', 'deriveBits', 'deriveKey', 'wrapKey', 'unwrapKey']
      .filter((name) => name in crypto.subtle)
    out.sha1 = hex(await crypto.subtle.digest('SHA-1', abc))
    out.sha256 = hex(await crypto.subtle.digest({ name: 'sha-256' }, abc.buffer))
    out.sha384 = hex(await crypto.subtle.digest('Sha-384', new DataView(abc.buffer)))
    out.sha512 = (await crypto.subtle.digest('SHA-512', abc)).byteLength
    const big = new Uint8Array(1 << 20).fill(7)
    const pending = crypto.subtle.digest('SHA-256', big)
    out.promise = typeof pending.then === 'function'
    big.fill(0)
    out.copied = hex(await pending) === hex(await crypto.subtle.digest('SHA-256', new Uint8Array(1 << 20).fill(7)))
    const why = (p) => p.then(() => 'resolved', (e) => [e.constructor.name, e.name])
    out.errors = [
      await why(crypto.subtle.digest('MD5', abc)),
      await why(crypto.subtle.digest({ name: 'SHA-256 ' }, abc)),
      await why(crypto.subtle.digest({}, abc)),
      await why(crypto.subtle.digest('SHA-256', 'abc')),
      await why(crypto.subtle.digest('MD5', 'abc')),
      await why(crypto.subtle.digest('SHA-256')),
      await why(crypto.subtle.digest.call({}, 'SHA-256', abc)),
    ]
    let thrown = false
    try { crypto.subtle.digest('MD5', 1).catch(() => {}) } catch { thrown = true }
    out.thrown = thrown
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), {
    same: true,
    iface: [true, '[object SubtleCrypto]', 'function'],
    construct: true,
    others: ['encrypt', 'decrypt', 'sign', 'verify', 'generateKey', 'importKey', 'exportKey', 'deriveBits', 'deriveKey', 'wrapKey', 'unwrapKey'],
    sha1: 'a9993e364706816aba3e25717850c26c9cd0d89d',
    sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    sha384: 'cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7',
    sha512: 64,
    promise: true,
    copied: true,
    errors: [
      ['DOMException', 'NotSupportedError'],
      ['DOMException', 'NotSupportedError'],
      ['TypeError', 'TypeError'],
      ['TypeError', 'TypeError'],
      ['TypeError', 'TypeError'],
      ['TypeError', 'TypeError'],
      ['TypeError', 'TypeError'],
    ],
    thrown: false,
  })
})

test('crypto.getRandomValues and randomUUID: WebIDL conversion, integer arrays only, 65536-byte quota, brand checks', async () => {
  using web = await page()
  const result = web.run<string>(`(() => {
    const why = (f) => { try { f(); return 'returned' } catch (e) { return [e.constructor.name, e.name, e.quota ?? null, e.requested ?? null] } }
    class Bytes extends Uint8Array {}
    return JSON.stringify({
      float16: why(() => crypto.getRandomValues(new Float16Array(4))),
      float32: why(() => crypto.getRandomValues(new Float32Array(4))),
      view: why(() => crypto.getRandomValues(new DataView(new ArrayBuffer(4)))),
      quota: why(() => crypto.getRandomValues(new Uint32Array(16385))),
      max: crypto.getRandomValues(new Uint8Array(65536)).length,
      none: why(() => crypto.getRandomValues()),
      plain: why(() => crypto.getRandomValues([1, 2])),
      shared: why(() => crypto.getRandomValues(new Uint8Array(new SharedArrayBuffer(4)))),
      subclass: crypto.getRandomValues(new Bytes(8)) instanceof Bytes,
      unbound: [why(() => Crypto.prototype.getRandomValues.call(null, new Uint8Array(1))), why(() => Crypto.prototype.randomUUID.call({}))],
      construct: why(() => new Crypto()),
      lengths: [Crypto.prototype.getRandomValues.length, Crypto.prototype.randomUUID.length],
    })
  })()`)
  assert.deepEqual(JSON.parse(result), {
    float16: ['DOMException', 'TypeMismatchError', null, null],
    float32: ['DOMException', 'TypeMismatchError', null, null],
    view: ['DOMException', 'TypeMismatchError', null, null],
    quota: ['QuotaExceededError', 'QuotaExceededError', null, null],
    max: 65536,
    none: ['TypeError', 'TypeError', null, null],
    plain: ['TypeError', 'TypeError', null, null],
    shared: ['TypeError', 'TypeError', null, null],
    subclass: true,
    unbound: [['TypeError', 'TypeError', null, null], ['TypeError', 'TypeError', null, null]],
    construct: ['TypeError', 'TypeError', null, null],
    lengths: [1, 0],
  })
})

test('crypto.subtle keys: CryptoKey slots, usage order, JWK and raw round trips, errors in WebCrypto order', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = {}
    const why = (p) => p.then(() => 'resolved', (e) => [e.constructor.name, e.name])
    const key = await crypto.subtle.generateKey({ name: 'hmac', hash: 'sha-256' }, true, ['verify', 'sign', 'sign'])
    out.key = [key instanceof CryptoKey, Object.prototype.toString.call(key), key.type, key.extractable, key.algorithm.name, key.algorithm.hash.name, key.algorithm.length, key.usages.join()]
    out.cached = [key.algorithm === key.algorithm, key.usages === key.usages]
    try { new CryptoKey(); out.construct = 'made' } catch (e) { out.construct = e instanceof TypeError }
    const data = new TextEncoder().encode('message')
    const tag = await crypto.subtle.sign('HMAC', key, data)
    out.verify = [await crypto.subtle.verify({ name: 'HMAC' }, key, tag, data), await crypto.subtle.verify('HMAC', key, tag, new Uint8Array(3))]
    const jwk = await crypto.subtle.exportKey('jwk', key)
    out.jwk = [Object.keys(jwk).join(), jwk.alg, jwk.kty, jwk.ext, jwk.key_ops.join()]
    const raw = new Uint8Array(await crypto.subtle.exportKey('raw', key))
    const again = await crypto.subtle.importKey('jwk', jwk, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
    out.reimported = [again.extractable, again.usages.join(), raw.length, new Uint8Array(await crypto.subtle.sign('HMAC', again, data)).join() === new Uint8Array(tag).join()]
    const aes = await crypto.subtle.importKey('raw', new Uint8Array(16).fill(1), 'AES-GCM', false, ['decrypt', 'encrypt'])
    const iv = new Uint8Array(12)
    const sealed = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, aes, data)
    out.gcm = [sealed.byteLength, new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, aes, sealed))]
    const pbkdf2 = await crypto.subtle.importKey('raw', new Uint8Array(4), 'PBKDF2', false, ['deriveBits'])
    out.errors = [
      await why(crypto.subtle.exportKey('raw', aes)),
      await why(crypto.subtle.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, aes, data)),
      await why(crypto.subtle.sign('HMAC', aes, data)),
      await why(crypto.subtle.importKey('raw', new Uint8Array(15), 'AES-GCM', false, ['encrypt'])),
      await why(crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-GCM', false, ['sign'])),
      await why(crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-GCM', false, [])),
      await why(crypto.subtle.importKey('jwk', new Uint8Array(16), 'AES-GCM', false, ['encrypt'])),
      await why(crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-GCM', false, ['bogus'])),
      await why(crypto.subtle.decrypt({ name: 'AES-GCM', iv }, aes, new Uint8Array(20))),
      await why(crypto.subtle.generateKey({ name: 'AES-GCM', length: 100 }, true, ['encrypt'])),
      await why(crypto.subtle.exportKey('raw', pbkdf2)),
      await why(crypto.subtle.importKey('raw', new Uint8Array(4), 'PBKDF2', true, ['deriveBits'])),
      await why(crypto.subtle.importKey('raw', new Uint8Array(16), { name: 'AES-\u212AW' }, false, ['wrapKey'])),
    ]
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), {
    key: [true, '[object CryptoKey]', 'secret', true, 'HMAC', 'SHA-256', 512, 'sign,verify'],
    cached: [true, true],
    construct: true,
    verify: [true, false],
    jwk: ['alg,ext,k,key_ops,kty', 'HS256', 'oct', true, 'sign,verify'],
    reimported: [false, 'sign', 64, true],
    gcm: [23, 'message'],
    errors: [
      ['DOMException', 'InvalidAccessError'],
      ['DOMException', 'InvalidAccessError'],
      ['DOMException', 'InvalidAccessError'],
      ['DOMException', 'DataError'],
      ['DOMException', 'SyntaxError'],
      ['DOMException', 'SyntaxError'],
      ['TypeError', 'TypeError'],
      ['TypeError', 'TypeError'],
      ['DOMException', 'OperationError'],
      ['DOMException', 'OperationError'],
      ['DOMException', 'NotSupportedError'],
      ['DOMException', 'SyntaxError'],
      ['DOMException', 'NotSupportedError'],
    ],
  })
})

test('CryptoKey clones through structuredClone; the page can neither read key bytes through the clone hook nor forge a key', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = {}
    const why = (p) => p.then(() => 'resolved', (e) => [e.constructor.name, e.name])
    const aes = await crypto.subtle.importKey('raw', new Uint8Array(16).fill(1), 'AES-GCM', false, ['decrypt', 'encrypt'])
    const copy = structuredClone(aes)
    out.clone = [copy instanceof CryptoKey, copy !== aes, copy.type, copy.extractable, copy.usages.join(), copy.algorithm.name, copy.algorithm.length]
    const iv = new Uint8Array(12)
    const sealed = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, aes, new Uint8Array([1, 2, 3]))
    out.works = new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, copy, sealed)).join()
    const marks = Object.getOwnPropertySymbols(CryptoKey.prototype).filter((s) => typeof CryptoKey.prototype[s] === 'function')
    out.sealed = marks.map((s) => { try { aes[s](); return 'leaked' } catch (e) { return e.name } })
    out.forged = await why((async () => structuredClone({ [marks[0]]: () => ['CryptoKey', 'secret', true, { name: 'AES-GCM', length: 128 }, ['encrypt'], new Uint8Array(16)] }))())
    let reads = 0
    const shifty = [null, 'secret', true, { name: 'AES-GCM', length: 128 }, ['encrypt'], new Uint8Array(16)]
    Object.defineProperty(shifty, 0, { get: () => (reads++ ? 'CryptoKey' : 'Nope'), enumerable: true })
    out.shifty = await why((async () => structuredClone({ [marks[0]]: () => shifty }))())
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), {
    clone: [true, true, 'secret', false, 'encrypt,decrypt', 'AES-GCM', 128],
    works: '1,2,3',
    sealed: ['DataCloneError'],
    forged: ['DOMException', 'DataCloneError'],
    shifty: ['DOMException', 'DataCloneError'],
  })
})

test('MessagePort: closing one end fires close at the other, once; later messages are dropped; unstarted ports queue', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = []
    const tick = () => new Promise((resolve) => setTimeout(resolve, 5))
    const channel = new MessageChannel()
    let closes = 0, handler = 0
    channel.port2.addEventListener('close', () => closes++)
    channel.port2.onclose = () => handler++
    channel.port1.close()
    channel.port1.close()
    await tick()
    out.push(closes, handler, typeof channel.port1.onclose)
    const quiet = new MessageChannel()
    let heard = 0
    quiet.port1.addEventListener('close', () => heard++)
    quiet.port1.close()
    await tick()
    out.push(heard)
    const queued = new MessageChannel()
    const got = []
    queued.port1.addEventListener('message', (e) => got.push(e.data))
    queued.port2.postMessage('a'); queued.port2.postMessage('b')
    await tick()
    out.push(got.length)
    queued.port1.start()
    await tick()
    out.push(got.join(''))
    queued.port2.close()
    queued.port2.postMessage('c')
    await tick()
    out.push(got.join(''))
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), [1, 1, 'object', 0, 0, 'ab', 'ab'])
})

test('MessagePort transfer: ports move through postMessage and structuredClone, keep queued messages, neuter the original', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = {}
    const tick = () => new Promise((resolve) => setTimeout(resolve, 5))
    const a = new MessageChannel(), b = new MessageChannel()
    b.port1.postMessage('early')
    const event = await new Promise((resolve) => { a.port2.onmessage = resolve; a.port1.postMessage({ hello: 1, port: b.port2 }, [b.port2]) })
    const moved = event.ports[0]
    out.event = [event.ports.length, moved instanceof MessagePort, moved !== b.port2, event.data.port === moved, event.data.hello, Object.isFrozen(event.ports)]
    const heard = []
    moved.onmessage = (e) => heard.push(e.data)
    b.port1.postMessage('later')
    await tick()
    out.heard = heard
    const back = await new Promise((resolve) => { b.port1.onmessage = (e) => resolve(e.data); moved.postMessage('reply') })
    out.back = back
    b.port2.postMessage('from the old port')
    await tick()
    out.neutered = []
    try { a.port1.postMessage(null, [b.port2]) } catch (e) { out.neutered.push(e.name) }
    try { a.port1.postMessage(b.port1) } catch (e) { out.neutered.push(e.name) }
    try { a.port1.postMessage(null, [a.port1]) } catch (e) { out.neutered.push(e.name) }
    const custom = new Error('getter first')
    try { a.port1.postMessage({ get boom() { throw custom } }, [b.port2]) } catch (e) { out.neutered.push(e === custom) }
    const midway = new MessageChannel()
    try { a.port1.postMessage({ get a() { postMessage(null, '*', [midway.port1]) } }, [midway.port1]) } catch (e) { out.neutered.push(e.name) }
    try { postMessage({ get boom() { throw custom } }, '*', [b.port2]) } catch (e) { out.neutered.push(e === custom) }
    const c = new MessageChannel()
    const cloned = structuredClone({ p: c.port1 }, { transfer: [c.port1] })
    const viaClone = await new Promise((resolve) => { cloned.p.onmessage = (e) => resolve(e.data); c.port2.postMessage('cloned') })
    out.clone = [cloned.p !== c.port1, viaClone]
    let closed = 0
    b.port1.addEventListener('close', () => closed++)
    moved.close()
    await tick()
    out.closed = closed
    const d = new MessageChannel()
    const windowEvent = await new Promise((resolve) => { addEventListener('message', resolve, { once: true }); postMessage('w', '*', [d.port1]) })
    out.window = [windowEvent.data, windowEvent.ports.length, windowEvent.ports[0] instanceof MessagePort]
    const doomed = new MessageChannel()
    let doomedHeard = 0
    doomed.port2.onmessage = () => doomedHeard++
    doomed.port1.postMessage('x', [doomed.port2])
    await tick()
    out.doomed = doomedHeard
    out.blob = structuredClone(new Blob(['x'])) instanceof Blob
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), {
    event: [1, true, true, true, 1, true],
    heard: ['early', 'later'],
    back: 'reply',
    neutered: ['DataCloneError', 'DataCloneError', 'DataCloneError', true, 'DataCloneError', true],
    clone: [true, 'cloned'],
    closed: 1,
    window: ['w', 1, true],
    doomed: 0,
    blob: true,
  })
})

test('linePort: a MessagePort whose other end is lines of JSON, at most 256 KiB, with DataCloneError and messageerror', async () => {
  using web = await page()
  const result = await web.run<Promise<string>>(`(async () => {
    const out = []
    const tick = () => new Promise((resolve) => setTimeout(resolve, 5))
    const sent = []
    let closed = 0
    const line = __acdeDom.linePort({ send: (text) => sent.push(text), closed: () => closed++ })
    const port = line.port
    out.push(port instanceof MessagePort, __acdeDom.PORT_LIMIT)
    port.postMessage({ a: [1, 'é', null, true] })
    out.push(sent.join('|'))
    const refused = (value) => { try { port.postMessage(value); return 'sent' } catch (e) { return e.name + ': ' + e.message } }
    const loop = {}; loop.self = loop
    out.push(refused(undefined), refused({ m: new Map() }), refused(NaN), refused(loop), refused(1n))
    out.push(refused('x'.repeat(262144)), refused('x'.repeat(262142)))
    const got = []
    port.onmessage = (e) => got.push(JSON.stringify(e.data))
    port.onmessageerror = () => got.push('error')
    line.receive('{"b":2}')
    line.receive('not json')
    line.receive(null)
    line.receive(JSON.stringify('y'.repeat(262143)))
    line.receive('[3]')
    await tick()
    out.push(got.join('|'))
    port.close()
    await tick()
    out.push(closed)
    line.receive('[4]')
    const other = __acdeDom.linePort({ send: () => {}, closed: () => {} })
    let heard = 0
    other.port.onclose = () => heard++
    other.close()
    await tick()
    out.push(heard)
    return JSON.stringify(out)
  })()`)
  const refusal = (why: string) => `DataCloneError: this port carries JSON only (${why})`
  assert.deepEqual(JSON.parse(result), [
    true, 262144, '{"a":[1,"é",null,true]}',
    refusal('undefined values are not JSON'), refusal('Map values are not JSON'), refusal('NaN is not a JSON number'), refusal('it refers to itself'),
    refusal('bigint values are not JSON'),
    'DataCloneError: message is 262146 bytes, over the 262144-byte limit of this port', 'sent',
    '{"b":2}|error|error|error|[3]', 1, 1,
  ])
})

test('TextDecoder: the labels of the Encoding Standard, streaming any of them, RangeError for the rest', async () => {
  using web = await page()
  const result = web.run<string>(`(() => {
    const samples = [
      ['gb18030', [0xc4, 0xe3, 0xba, 0xc3, 0x81, 0x30, 0x81, 0x30]], ['GBK', [0xc4, 0xe3, 0xba, 0xc3]], ['big5', [0xa4, 0xa4, 0xa4, 0xe5]],
      ['sjis', [0x93, 0xfa, 0x96, 0x7b]], ['euc-kr', [0xc7, 0xd1, 0xb1, 0xb9]], ['cp1251', [0xcf, 0xf0, 0xe8, 0xe2, 0xe5, 0xf2]],
      ['windows-1250', [0xe8]], ['latin1', [0x80]],
    ]
    const out = []
    for (const [label, bytes] of samples) {
      const d = new TextDecoder(label)
      const whole = d.decode(new Uint8Array(bytes))
      const split = d.decode(new Uint8Array(bytes.slice(0, 1)), { stream: true }) + d.decode(new Uint8Array(bytes.slice(1)))
      out.push([d.encoding, whole, split === whole])
    }
    for (const label of ['', 'cp936', 'iso-2022-kr', 'nope']) {
      try { new TextDecoder(label); out.push('constructed ' + label) } catch (e) { out.push(e.name) }
    }
    try { new TextDecoder('gbk', { fatal: true }).decode(new Uint8Array([0xc4, 0xe3, 0xba])); out.push('decoded?') } catch (e) { out.push(e.name) }
    const fatal = new TextDecoder('gbk', { fatal: true })
    try { fatal.decode(new Uint8Array([0xc4]), { stream: true }); fatal.decode(new Uint8Array([0x30, 0x80])) } catch (e) { out.push(e.name) }
    out.push(fatal.decode(new Uint8Array([0xc4, 0xe3])))
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(result), [
    ['gb18030', '你好\u0080', true], ['gbk', '你好', true], ['big5', '中文', true], ['shift_jis', '日本', true], ['euc-kr', '한국', true],
    ['windows-1251', 'Привет', true], ['windows-1250', 'č', true], ['windows-1252', '€', true],
    'RangeError', 'RangeError', 'RangeError', 'RangeError', 'TypeError', 'TypeError', '你',
  ])
  assert.equal(web.host.decoders.size, 0, 'every streaming decoder was closed by its last chunk or its error')
})

test('canvas 2D commands reach render in page order; measureText; Path2D', async () => {
  using web = await page('<!doctype html><html><body><canvas id="c" width="100" height="50"></canvas></body></html>')
  web.run(`
    const ctx = document.getElementById('c').getContext('2d')
    ctx.fillStyle = '#ff0000'
    ctx.fillRect(0, 0, 10, 10)
    ctx.fill(new Path2D('M0 0 L10 0 A5 5 0 0 1 10 10 Z'))
    const off = document.createElement('canvas')
    off.getContext('2d').fillRect(1, 1, 2, 2)
    ctx.drawImage(off, 0, 0)
    globalThis.width = ctx.measureText('abc').width
    globalThis.webgl = document.createElement('canvas').getContext('webgl')
  `)
  const canvas = web.internals.idOf(web.run('document.getElementById("c")'))
  web.endTask()
  const commands = web.dom.canvasCommands.get(canvas)!
  assert.ok(commands.length >= 2, 'the run before the other canvas drew went first')
  assert.equal(web.run('width'), 18)
  assert.equal(web.run('webgl'), null)
})

test('attachShadow is a flattened root: CodeMirror-style use works', async () => {
  using web = await page('<!doctype html><html><body><div id="host"></div></body></html>')
  const result = web.json(`(() => {
    const host = document.getElementById('host')
    const root = host.shadowRoot ?? host.attachShadow({ mode: 'open' })
    const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = '/editor.css'
    const parent = document.createElement('div')
    root.replaceChildren(link, parent)
    const style = document.createElement('style'); style.textContent = '.cm {}'
    root.insertBefore(style, root.firstChild)
    const editable = document.createElement('div'); editable.contentEditable = 'true'; parent.appendChild(editable)
    editable.focus()
    let origin
    host.addEventListener('keydown', (e) => { origin = e.composedPath()[0] === editable })
    editable.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, composed: true }))
    return {
      same: host.shadowRoot === root, nodeType: root.nodeType, host: root.host === host, kids: host.children.length,
      active: root.activeElement === editable, selection: root.getSelection() === document.getSelection(),
      origin, adopted: 'adoptedStyleSheets' in document, isRoot: root instanceof ShadowRoot, editable: editable.isContentEditable,
    }
  })()`)
  assert.deepEqual(result, { same: true, nodeType: 11, host: true, kids: 3, active: true, selection: true, origin: true, adopted: true, isRoot: true, editable: true })
})

test('custom elements: define, create, upgrade, callbacks', async () => {
  using web = await page('<!doctype html><html><body><x-early id="early"></x-early></body></html>')
  const result = web.json(`(() => {
    const log = []
    const early = document.getElementById('early')
    class XEl extends HTMLElement {
      static observedAttributes = ['mode']
      constructor() { super(); this.made = true }
      connectedCallback() { log.push('connected ' + this.id) }
      attributeChangedCallback(n, o, v) { log.push(n + ' ' + o + '>' + v) }
    }
    customElements.define('x-early', XEl)
    const upgraded = early instanceof XEl && early.made
    const fresh = document.createElement('x-early'); fresh.id = 'fresh'
    fresh.setAttribute('mode', 'a')
    document.body.appendChild(fresh)
    const byNew = new XEl()
    return { upgraded, log, fresh: fresh instanceof XEl, byNew: byNew.localName, get: customElements.get('x-early') === XEl }
  })()`)
  assert.deepEqual(result, { upgraded: true, log: ['connected early', 'mode null>a', 'connected fresh'], fresh: true, byNew: 'x-early', get: true })
})

test('canvas width and height follow every way the attributes change, and a set resets the 2D state', async () => {
  using web = await page('<!doctype html><html><body><canvas id="c" width="100" height="50"></canvas></body></html>')
  const seen = web.run<string>(`(() => {
    const c = document.getElementById('c')
    const ctx = c.getContext('2d')
    const out = [c.width, c.height]
    c.setAttribute('width', '7')
    out.push(c.width)
    c.width = 20
    out.push(c.width, c.getAttribute('width'))
    c.removeAttribute('height')
    out.push(c.height)
    c.setAttribute('width', 'junk')
    out.push(c.width)
    c.setAttribute('WIDTH', '33')
    out.push(c.width)
    c.getAttributeNode('width').value = '44'
    out.push(c.width)
    c.setAttribute('height', '9')
    out.push(c.height)
    c.toggleAttribute('height')
    out.push(c.height)
    c.setAttribute('height', '-3')
    out.push(c.height)
    ctx.fillStyle = '#ff0000'
    c.width = c.width
    out.push(ctx.fillStyle, c.width)
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(seen), [100, 50, 7, 20, '20', 150, 300, 33, 44, 9, 150, 150, '#000000', 44])
})

test('installCore gives the Broker isolate the web globals without a DOM', () => {
  const host = new MockHost()
  const context = vm.createContext({})
  host.context = context
  vm.runInContext(bundle('src/core/index.ts', '__acdeCore'), context)
  context['__host'] = host
  vm.runInContext('__acdeCore.installCore(globalThis, __host, { nodeTimers: true })', context)
  const result = vm.runInContext(`JSON.stringify([
    typeof document, typeof URL, typeof TextEncoder, typeof AbortController, typeof EventTarget, typeof Blob, typeof MessageChannel,
    typeof setTimeout(() => {}, 1).unref, new URL('http://a/b').pathname, typeof structuredClone, typeof performance.now(),
  ])`, context) as string
  assert.deepEqual(JSON.parse(result), ['undefined', 'function', 'function', 'function', 'function', 'function', 'function', 'function', '/b', 'function', 'number'])
  host.dispose()
})

test('alert goes to the host when it takes it; Notification is denied and fires error', async () => {
  using web = await page()
  const alerts: string[] = []
  web.internals.env.alert = (message) => void alerts.push(message)
  web.run(`alert('saved'); alert()`)
  assert.deepEqual(alerts, ['saved', ''])
  web.run(`globalThis.out = []
    Notification.requestPermission((p) => out.push('callback ' + p)).then((p) => out.push('promise ' + p))
    const n = new Notification('hi', { body: 'there' })
    n.onerror = () => out.push('error ' + n.title + ' ' + n.body)
    out.push(Notification.permission, String(n))`)
  await web.wait(5)
  assert.deepEqual(web.json<string[]>('out').sort(), ['[object Notification]', 'callback denied', 'denied', 'error hi there', 'promise denied'])
})

test('Path2D strings go to render as they are, with addPath transforms composed', async () => {
  using web = await page('<!doctype html><html><body><canvas id="c" width="100" height="50"></canvas></body></html>')
  web.run(`
    const ctx = document.getElementById('c').getContext('2d')
    const outer = new Path2D()
    outer.addPath(new Path2D('M0 0 h10 v10 z'), { a: 2, d: 2, e: 5 })
    const twice = new Path2D()
    twice.addPath(outer, { e: 1, f: 3 })
    ctx.fill(twice)
  `)
  const canvas = web.internals.idOf(web.run('document.getElementById("c")'))
  web.endTask()
  const bytes = Buffer.concat(web.dom.canvasCommands.get(canvas)!)
  const d = Buffer.from('M0 0 h10 v10 z')
  const at = bytes.indexOf(d)
  assert.ok(at > 5 && bytes[at - 5] === 31 && bytes.readUInt32LE(at - 4) === d.length, 'opcode 31, then the string')
  const m = [0, 1, 2, 3, 4, 5].map((i) => bytes.readFloatLE(at + d.length + i * 4))
  assert.deepEqual(m, [2, 0, 0, 2, 6, 3])
})

test('a page given only its platform reports the default user agent, and appVersion follows it', () => {
  using web = createWeb({ platform: 'MacIntel' })
  const [ua, appVersion, platform] = web.json<[string, string, string]>('[navigator.userAgent, navigator.appVersion, navigator.platform]')
  assert.match(ua, /^Mozilla\/5\.0 \(X11; Linux x86_64\) AppleWebKit\/537\.36 \(KHTML, like Gecko\) acde\/\d+\.\d+\.\d+/)
  assert.equal(appVersion, ua.replace(/^Mozilla\//, ''))
  assert.equal(platform, 'MacIntel')
})

test('navigator.windowControlsOverlay: hidden with an empty rect until the window gives a titlebar area', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  assert.deepEqual(web.json('[navigator.windowControlsOverlay.visible, navigator.windowControlsOverlay.getTitlebarAreaRect().toJSON()]'), [
    false,
    { x: 0, y: 0, width: 0, height: 0, top: 0, right: 0, bottom: 0, left: 0 },
  ])
  assert.equal(web.run('navigator.windowControlsOverlay instanceof WindowControlsOverlay && navigator.windowControlsOverlay instanceof EventTarget'), true)
  assert.throws(() => web.run('new WindowControlsOverlay()'), /Illegal constructor/)
})

test('a new titlebar area fires geometrychange once with the rect and visible; the same area fires nothing', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`globalThis.seen = []
    navigator.windowControlsOverlay.ongeometrychange = (e) => {
      const { x, width } = e.titlebarAreaRect
      seen.push([e.type, e.visible, x, width, e instanceof WindowControlsOverlayGeometryChangeEvent])
    }`)
  web.internals.setTitlebarArea([78, 0, 562, 40])
  web.internals.setTitlebarArea([78, 0, 562, 40])
  assert.deepEqual(web.json('seen'), [['geometrychange', true, 78, 562, true]])
  const rect = { x: 78, y: 0, width: 562, height: 40, top: 0, right: 640, bottom: 40, left: 78 }
  assert.deepEqual(web.json('navigator.windowControlsOverlay.getTitlebarAreaRect().toJSON()'), rect)
  assert.deepEqual(Object.fromEntries(web.dom.environment), {
    'titlebar-area-x': '78px', 'titlebar-area-y': '0px', 'titlebar-area-width': '562px', 'titlebar-area-height': '40px',
  })
  web.internals.setTitlebarArea(null)
  assert.deepEqual(web.json('[seen.length, seen[1][1], navigator.windowControlsOverlay.visible]'), [2, false, false])
  assert.equal(web.dom.environment.size, 0, 'hidden buttons give env() back its built-in values')
})

test('drag regions the render reports reach the onDragRegions handler once, on the next frame', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const seen: number[][] = []
  web.internals.onDragRegions((rects) => seen.push([...rects]))
  web.dom.dragRegions = new Float64Array([0, 0, 100, 30])
  web.internals.frame(0)
  web.internals.frame(16)
  assert.deepEqual(seen, [[0, 0, 100, 30]])
})

test('WindowControlsOverlayGeometryChangeEvent needs a DOMRect and defaults visible to false', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  assert.equal(web.run("new WindowControlsOverlayGeometryChangeEvent('geometrychange', { titlebarAreaRect: new DOMRect(1, 2, 3, 4) }).visible"), false)
  assert.throws(() => web.run("new WindowControlsOverlayGeometryChangeEvent('geometrychange', {})"), /DOMRect/)
})

test('alert, confirm and prompt ask the window system when one answers, after acdev\'s preset answers', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const asked: [string, string, string | null][] = []
  web.internals.env.dialog = (kind, message, value) => {
    asked.push([kind, message, value])
    return kind === 'alert' ? { accept: false } : kind === 'confirm' ? { accept: true } : { accept: true, text: 'Ada' }
  }
  assert.deepEqual(web.json('[alert("Hi"), confirm("Go?"), prompt("Name?", "x")]'), [null, true, 'Ada'])
  assert.deepEqual(asked, [['alert', 'Hi', null], ['confirm', 'Go?', null], ['prompt', 'Name?', 'x']])
  web.internals.env.dialog = () => null
  assert.deepEqual(web.json('[confirm("Go?"), prompt("Name?", "x")]'), [false, null], 'no window system: as before')
})
