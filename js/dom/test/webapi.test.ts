import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createConsole } from '../src/core/console.ts'
import { bindHost } from '../src/core/host.ts'
import { observe, Tracked, type NetworkObserver } from '../src/core/observe.ts'
import { page } from './harness.ts'

const PAGE = '<!doctype html><html><body><a id="frag" href="#part">to part</a><div style="height:3000px"></div><h2 id="part">Part</h2></body></html>'

test('links: a fragment moves location.hash (hashchange); other URLs and new windows go to the host', async () => {
  using web = await page(PAGE)
  const navigated: [string, string][] = []
  web.internals.env.navigate = (url, target) => void navigated.push([url, target])
  web.internals.env.open = (url, noopener) => {
    navigated.push([url, noopener ? 'new window, noopener' : 'new window'])
    return { send: () => {}, origin: () => 'null', open: () => false, focus: () => {}, up: () => null, close: () => {}, navigate: () => {} }
  }
  web.run(`globalThis.out = []; addEventListener('hashchange', (e) => out.push(new URL(e.newURL).hash))
    document.getElementById('frag').click()`)
  assert.equal(web.run('location.hash'), '#part')
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['#part'])
  web.run(`const a = document.createElement('a'); a.href = '/other/page.html'; document.body.append(a); a.click()
    const b = document.createElement('a'); b.href = 'https://example.com/x'; b.target = '_blank'; document.body.append(b); b.click()
    const c = document.createElement('a'); c.href = '#part'; c.onclick = (e) => e.preventDefault(); document.body.append(c); c.click()`)
  assert.deepEqual(navigated, [
    ['http://acde.local/other/page.html', '_self'],
    ['https://example.com/x', 'new window, noopener'],
  ])
  web.run(`history.replaceState(null, '', location.pathname); globalThis.out = []; globalThis.depth = history.length
    const empty = document.createElement('a'); empty.href = '#'; document.body.append(empty); empty.click()`)
  await web.wait(5)
  web.run('empty.click()')
  await web.wait(5)
  assert.deepEqual(web.json('[location.href.endsWith("#"), location.hash, out, history.length - depth]'), [true, '', [''], 1], 'href="#" stays in the page, as in Chrome: one hashchange, one history entry')
  assert.equal(navigated.length, 2, 'and does not load the page again')
  web.run(`location.hash = 'a'`)
  await web.wait(5)
  web.run(`globalThis.out = []; location.hash = ''`)
  await web.wait(5)
  assert.deepEqual(web.json('[location.href.endsWith("#"), out]'), [true, ['']], "location.hash = '' keeps an empty fragment, as the HTML spec and Chrome do")
  assert.equal(navigated.length, 2)
})

test('links: <a download>, blob: and data: URLs are saved through the host (the blob taken at the click)', async () => {
  using web = await page()
  const saved: { url: string; name: string; text?: string }[] = []
  const pending: Promise<void>[] = []
  web.internals.env.download = (request) => {
    const entry: { url: string; name: string; text?: string } = { url: request.url.replace(/[0-9a-f-]{36}$/, 'ID'), name: request.name }
    saved.push(entry)
    if (request.blob) pending.push(request.blob.text().then((text) => void (entry.text = text)))
  }
  web.run(`const url = URL.createObjectURL(new Blob(['a,b\\n1,2'], { type: 'text/csv' }))
    const a = document.createElement('a'); a.href = url; a.download = 'table.csv'; a.click(); URL.revokeObjectURL(url)
    const d = document.createElement('a'); d.href = 'data:text/plain,hi'; d.click()
    const f = document.createElement('a'); f.href = '/app/x/report.pdf'; f.setAttribute('download', ''); f.click()
    window.open(URL.createObjectURL(new Blob(['x'])))`)
  await Promise.all(pending)
  assert.deepEqual(saved, [
    { url: 'blob:http://acde.local/ID', name: 'table.csv', text: 'a,b\n1,2' },
    { url: 'data:text/plain,hi', name: '' },
    { url: 'http://acde.local/app/x/report.pdf', name: '' },
    { url: 'blob:http://acde.local/ID', name: '', text: 'x' },
  ])
})

test('Notification: granted where the host shows them; the page gets show', async () => {
  using web = await page()
  const shown: unknown[] = []
  web.internals.env.notify = (notification) => void shown.push(notification)
  web.run(`globalThis.out = [Notification.permission]
    Notification.requestPermission().then((p) => out.push(p))
    const n = new Notification('Build done', { body: '3 files', icon: 'icon.png', tag: 'build' })
    n.onshow = () => out.push('show')`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['granted', 'granted', 'show'])
  assert.deepEqual(JSON.parse(JSON.stringify(shown)), [{ title: 'Build done', body: '3 files', icon: 'http://acde.local/icon.png', tag: 'build' }])
})

test('beforeunload: preventDefault, a returnValue or an answering onbeforeunload cancel it', async () => {
  using web = await page()
  const fire = () => web.run<boolean>(`dispatchEvent(new BeforeUnloadEvent('beforeunload', { cancelable: true }))`)
  assert.equal(fire(), true)
  web.run(`globalThis.h = (e) => { e.returnValue = 'unsaved' }; addEventListener('beforeunload', h)`)
  assert.equal(fire(), false)
  web.run(`removeEventListener('beforeunload', h); onbeforeunload = () => 'unsaved'`)
  assert.equal(fire(), false)
  web.run(`onbeforeunload = () => undefined`)
  assert.equal(fire(), true)
  web.run(`addEventListener('beforeunload', (e) => e.preventDefault(), { once: true })`)
  assert.equal(fire(), false)
  assert.equal(web.run(`new BeforeUnloadEvent('beforeunload').returnValue`), '')
})

test('visibility follows the host (document.hidden, visibilitychange); navigator.language from the options', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { language: 'en-US', languages: ['en-US', 'en'] })
  web.run(`globalThis.out = []; document.addEventListener('visibilitychange', () => out.push(document.visibilityState, document.hidden))`)
  web.internals.setVisible(false)
  web.internals.setVisible(false)
  web.internals.setVisible(true)
  assert.deepEqual(web.json('out'), ['hidden', true, 'visible', false])
  assert.deepEqual(web.json('[navigator.language, navigator.languages]'), ['en-US', ['en-US', 'en']])
})

test('live tag collections, location after pushState, validity, anchors, constants and canvas setters', async () => {
  using web = await page('<!doctype html><html><body><img id="i"><form id="f"><input id="x" required></form></body></html>')
  web.run(`const imgs = document.images, tags = document.getElementsByTagName('img')
    const before = [imgs.length, tags.length]
    document.getElementById('i').setAttribute('alt', 'a')
    const img = document.createElement('img'); document.body.append(img)
    const after = [imgs.length, tags.length]
    img.remove()
    after.push(imgs.length, tags.length)
    history.pushState(null, '', '/a/b?q=1#h')
    const loc = [location.pathname, location.search, location.hash, location.origin]
    history.replaceState(null, '', '/c')
    loc.push(location.pathname, location.hash)
    const x = document.getElementById('x')
    const v = [x.validity.valueMissing, x.validity.valid, x.validationMessage]
    x.value = 'ok'
    v.push(x.validity.valueMissing, x.validity.valid)
    const a = document.createElement('a'); a.href = '/p?z'; a.rel = 'noopener'; a.text = 'link'
    const link = [a.href, a.search, a.textContent, a.relList.contains('noopener'), a.nonce, a.autofocus]
    a.nonce = 'n'; a.autofocus = true
    link.push(a.getAttribute('nonce'), a.hasAttribute('autofocus'))
    link.push(Object.keys(Node.prototype).includes('ELEMENT_NODE'), KeyboardEvent.prototype.DOM_KEY_LOCATION_NUMPAD)
    const ctx = document.createElement('canvas').getContext('2d')
    ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(NaN, 1); ctx.arc(5, 5, 2, 0, 1); ctx.roundRect(0, 0, 4, 4, [1, 2])
    ctx.lineCap = 'round'; ctx.lineCap = 'nope'; ctx.shadowBlur = -1; ctx.shadowOffsetX = 3
    globalThis.out = { before, after, loc, v, link, canvas: [ctx.lineCap, ctx.shadowBlur, ctx.shadowOffsetX] }`)
  assert.deepEqual(web.json('out'), {
    before: [1, 1],
    after: [2, 2, 1, 1],
    loc: ['/a/b', '?q=1', '#h', 'http://acde.local', '/c', ''],
    v: [true, false, 'Please fill out this field.', false, true],
    link: ['http://acde.local/p?z', '?z', 'link', true, '', false, 'n', true, true, 3],
    canvas: ['round', 0, 3],
  })
})

test('MediaQueryList: a list without change listeners is no longer watched', async () => {
  using web = await page()
  web.run(`globalThis.out = []
    const mq = matchMedia('(min-width: 1px)')
    const f = () => out.push('change')
    mq.addEventListener('change', f)
    mq.removeEventListener('change', f)
    mq.onchange = f
    mq.onchange = null`)
  web.internals.mediaChanged()
  assert.deepEqual(web.json('out'), [])
})

test('navigator languages follow the session: languagechange on window', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { language: 'en-US', languages: ['en-US', 'en'] })
  web.run(`globalThis.seen = []; addEventListener('languagechange', (e) => seen.push([e.type, e.bubbles, navigator.language, navigator.languages.join()]))`)
  web.internals.setLanguages({ language: 'zh-CN', languages: ['zh-CN', 'zh'] })
  web.internals.setLanguages({ language: 'zh-CN', languages: ['zh-CN', 'zh'] })
  assert.deepEqual(web.json(`seen`), [['languagechange', false, 'zh-CN', 'zh-CN,zh']])
})

test('popover: show / hide / toggle with beforetoggle and toggle, auto popovers close each other, light dismiss, popovertarget', async () => {
  using web = await page('<!doctype html><html><body><div id="a" popover>A<div id="b" popover>B</div></div><div id="c" popover>C</div>'
    + '<div id="m" popover="manual">M</div><button id="t" popovertarget="c">open c</button><p id="out">x</p><div id="n">plain</div></body></html>')
  web.run(`globalThis.log = []
    const $ = (id) => document.getElementById(id)
    for (const id of ['a', 'b', 'c', 'm']) {
      $(id).addEventListener('beforetoggle', (e) => log.push(id + ' before ' + e.newState))
      $(id).addEventListener('toggle', (e) => log.push(id + ' toggle ' + e.oldState + '>' + e.newState))
    }
    let threw = ''
    try { $('n').showPopover() } catch (e) { threw = e.name }
    $('a').showPopover(); $('b').showPopover(); $('m').showPopover()
    globalThis.mid = [$('a').matches(':popover-open'), $('b').matches(':popover-open')]
    $('c').showPopover()
    globalThis.after = { threw, open: ['a', 'b', 'c', 'm'].filter((id) => $(id).togglePopover !== undefined && log.includes(id + ' before open')) }`)
  await web.wait(0)
  const states = (id: string) => web.dom.openStates.get(web.internals.idOf(web.run(`document.getElementById('${id}')`)))?.open
  assert.equal(web.json<{ threw: string }>('after').threw, 'NotSupportedError')
  assert.deepEqual(['a', 'b', 'c', 'm'].map(states), [false, false, true, true], 'c closes a and b (not its ancestors); manual m stays')
  assert.deepEqual(
    web.json<string[]>('log').slice(0, 6),
    ['a before open', 'b before open', 'm before open', 'c before open', 'b before closed', 'a before closed'],
    'the opening one first, as HTML orders it',
  )
  web.run(`document.getElementById('t').click()`)
  assert.equal(states('c'), false, 'popovertarget toggles c closed')
  web.run(`document.getElementById('c').addEventListener('beforetoggle', (e) => e.preventDefault(), { once: true })`)
  web.run(`document.getElementById('t').click()`)
  assert.equal(states('c'), false, 'a canceled beforetoggle keeps it closed')
  web.run(`document.getElementById('t').click()`)
  assert.equal(states('c'), true, 'and the next click opens it')
  web.run(`document.getElementById('out').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))`)
  assert.deepEqual([states('c'), states('m')], [false, true], 'a press outside closes auto popovers, not manual ones')
  web.run(`document.getElementById('a').showPopover(); document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`)
  assert.equal(states('a'), false, 'Escape closes the top auto popover')
})

test('canvas: filter keeps the last valid <filter-value-list>, and save / restore it', async () => {
  using web = await page()
  web.run(`const ctx = document.createElement('canvas').getContext('2d')
    const seen = [ctx.filter]
    for (const v of ['blur(4px)', 'bogus(1)', 'blur(4)', 'grayscale(50%) hue-rotate(90deg)', 'drop-shadow(2px 3px red)',
      'drop-shadow(red 2px 3px 4px)', 'drop-shadow(2px red 3px)', 'contrast(-1)', 'none']) { ctx.filter = v; seen.push(ctx.filter) }
    ctx.filter = 'blur(2px)'; ctx.save(); ctx.filter = 'invert()'; ctx.restore(); seen.push(ctx.filter)
    globalThis.out = seen`)
  assert.deepEqual(web.json('out'), [
    'none', 'blur(4px)', 'blur(4px)', 'blur(4px)', 'grayscale(50%) hue-rotate(90deg)', 'drop-shadow(2px 3px red)',
    'drop-shadow(red 2px 3px 4px)', 'drop-shadow(red 2px 3px 4px)', 'drop-shadow(red 2px 3px 4px)', 'none', 'blur(2px)',
  ])
})

test('canvas: setting width or height resets the 2d state right away, not at the next draw', async () => {
  using web = await page()
  web.run(`const c = document.createElement('canvas'); const ctx = c.getContext('2d')
    ctx.fillStyle = '#ff0000'; ctx.lineWidth = 4; ctx.fillRect(0, 0, 1, 1)
    c.width = 640; const reset = [ctx.fillStyle, ctx.lineWidth]
    ctx.fillStyle = '#ffffff'; ctx.fillRect(0, 0, 640, 150)
    globalThis.out = [...reset, ctx.fillStyle]`)
  assert.deepEqual(web.json('out'), ['#000000', 1, '#ffffff'])
})

test('canvas: past the size limits getContext("2d") is null with a warning; getImageData larger than any canvas is a RangeError', async () => {
  using web = await page()
  web.run(`const warned = []; const warn = console.warn; console.warn = (m) => warned.push(String(m))
    const big = document.createElement('canvas'); big.width = 16385; big.height = 10
    const none = big.getContext('2d')
    const wide = document.createElement('canvas'); wide.width = 16384; wide.height = 16384
    const ctx = wide.getContext('2d')
    wide.height = 16385
    let range = ''
    try { ctx.getImageData(0, 0, 16385, 16385) } catch (e) { range = e.constructor.name }
    console.warn = warn
    globalThis.out = [none, ctx !== null, wide.getContext('2d') === ctx, range, warned.length, warned.every((w) => w.startsWith('Canvas area exceeds the maximum limit'))]`)
  assert.deepEqual(web.json('out'), [null, true, true, 'RangeError', 2, true])
})

test('fetch bodies: a null body is never used, reading locks the stream, clone keeps error responses, credentials in URLs throw', async () => {
  using web = await page()
  const out = await web.run<Promise<unknown>>(`(async () => {
    const empty = new Response(null); await empty.text()
    const full = new Response('x'); await full.text()
    const error = Response.error().clone()
    let credentials = 'made'
    try { new Request('https://user:pw@example.com/') } catch (e) { credentials = e.constructor.name }
    return JSON.stringify([empty.bodyUsed, full.bodyUsed, full.body.locked, error.status, error.type, credentials])
  })()`)
  assert.deepEqual(JSON.parse(out as string), [false, true, true, 0, 'error', 'TypeError'])
})

test('DataTransferItemList: items[i] and length like the web platform, undefined past the end, live and iterable', async () => {
  using web = await page()
  web.run(`globalThis.out = []
    const dt = new DataTransfer(); const items = dt.items
    dt.setData('text/plain', 'hi'); items.add(new File(['x'], 'x.txt', { type: 'text/plain' }))
    out.push(items.length, items[0].kind, items[0].type, items[1].kind, items[1].getAsFile().name, items[2] === undefined, items[-1] === undefined)
    out.push(items[1] === items[1], items['1'] === items[1], 0 in items, 2 in items, Object.keys(items).join(), [...items].map((i) => i.kind).join())
    out.push([...items][0] === items[0], items instanceof DataTransferItemList, String(items))
    items[0] = 'replaced'; items.remove(0)
    out.push(items.length, items[0].kind, items[1] === undefined, dt.items === items)
    items.remove(0)
    out.push(items.length, items[0] === undefined, 0 in items)`)
  assert.deepEqual(web.json('out'), [
    2, 'string', 'text/plain', 'file', 'x.txt', true, true,
    true, true, true, false, '0,1', 'string,file',
    true, true, '[object DataTransferItemList]',
    1, 'file', true, true,
    0, true, false,
  ])
})

test('DataTransferItemList.clear() removes strings and files; clearData() leaves the files', async () => {
  using web = await page()
  web.run(`globalThis.out = []
    const dt = new DataTransfer(); const items = dt.items
    const fill = () => { dt.setData('text/plain', 'hi'); dt.setData('text/uri-list', 'https://a.example/'); items.add(new File(['x'], 'x.txt')) }
    fill(); const before = dt.files
    dt.clearData()
    out.push(items.length, items[0].kind, dt.files.length, [...dt.types])
    fill(); items.clear()
    out.push(items.length, items[0] === undefined, 0 in items, dt.files.length, [...dt.types], dt.getData('text/plain'), before.length)
    items.add('again', 'text/plain')
    out.push(items.length, items[0].kind, dt.getData('text/plain'))`)
  assert.deepEqual(web.json('out'), [
    1, 'file', 1, ['Files'],
    0, true, false, 0, [], '', 1,
    1, 'string', 'again',
  ])
})

test('document.fonts lists the faces of @font-face rules and the ones added', async () => {
  const face = '@font-face { font-family: "Inter"; src: url(/inter.woff2); font-weight: 700 }'
  using web = await page(`<!doctype html><html><head><style>${face}</style></head><body></body></html>`)
  const out = web.run(`const faces = () => [...document.fonts].map((f) => f.family + ':' + f.weight + ':' + f.status)
    const first = faces()
    const same = [...document.fonts][0] === [...document.fonts][0]
    document.fonts.add(new FontFace('Extra', 'url(/x.woff2)'))
    JSON.stringify({ first, same, size: document.fonts.size, all: faces() })`)
  assert.deepEqual(JSON.parse(out as string), { first: ['Inter:700:loaded'], same: true, size: 2, all: ['Inter:700:loaded', 'Extra:normal:unloaded'] })
})

test('document.fonts also lists the @font-face rules of a cross-origin stylesheet, whose cssRules the page cannot read', async () => {
  using web = await page('<!doctype html><html><head><link rel="stylesheet" href="https://fonts.example/css"></head><body></body></html>')
  const link = web.internals.idOf(web.run(`document.querySelector('link')`))
  web.dom._sheet(link, 1, true, 'https://fonts.example/css', [
    '@font-face { font-family: "Lobster"; src: url(https://fonts.example/l.woff2) }',
    'p { color: red }',
  ])
  web.frame()
  const out = web.run(`let read = 'readable'
    try { document.styleSheets[0].cssRules } catch (e) { read = e.name }
    JSON.stringify({ read, fonts: [...document.fonts].map((f) => f.family) })`)
  assert.deepEqual(JSON.parse(out as string), { read: 'SecurityError', fonts: ['Lobster'] })
})

test('CSS.supports asks render: a condition text or a property and a value; no argument throws', async () => {
  using web = await page()
  assert.equal(web.run('CSS.supports("display", "grid")'), true)
  assert.equal(web.run('CSS.supports("no-such-property", "zzz")'), false)
  assert.equal(web.run('CSS.supports("(display: grid) and (not (display: nope))")'), true)
  assert.equal(web.run('CSS.supports("selector(:nope)")'), false)
  assert.equal(web.run('CSS.supports(1, 2)'), false)
  assert.deepEqual(web.dom.supported, [
    ['display', 'grid'],
    ['no-such-property', 'zzz'],
    ['condition', '(display: grid) and (not (display: nope))'],
    ['condition', 'selector(:nope)'],
    ['1', '2'],
  ])
  assert.equal(web.run('try { CSS.supports() } catch (e) { e instanceof TypeError }'), true)
})

test('CSS.registerProperty reads the dictionary in member order and turns the engine refusals into DOMExceptions', async () => {
  using web = await page()
  const result = web.json(`(() => {
    const read = []
    const definition = new Proxy({ name: '--size', syntax: '<length>', inherits: false, initialValue: '0px' }, { get: (o, k) => (read.push(k), o[k]) })
    CSS.registerProperty(definition)
    const caught = (f) => { try { f(); return 'none' } catch (e) { return e.name } }
    return {
      read,
      again: caught(() => CSS.registerProperty({ name: '--size', inherits: true })),
      notCustom: caught(() => CSS.registerProperty({ name: 'width', inherits: true })),
      noInherits: caught(() => CSS.registerProperty({ name: '--a' })),
      noName: caught(() => CSS.registerProperty({ inherits: true })),
      none: caught(() => CSS.registerProperty()),
      notObject: caught(() => CSS.registerProperty(5)),
    }
  })()`)
  assert.deepEqual(result, {
    read: ['inherits', 'initialValue', 'name', 'syntax'],
    again: 'InvalidModificationError',
    notCustom: 'SyntaxError',
    noInherits: 'TypeError',
    noName: 'TypeError',
    none: 'TypeError',
    notObject: 'TypeError',
  })
  assert.deepEqual(web.dom.registered, [['--size', '<length>', 0, 1, '0px']])
})

test('getBBox of SVG shapes and groups comes from their geometry, also after a script sets it', async () => {
  using web = await page(`<!doctype html><html><body><svg width="200" height="200">
    <g id="g" transform="translate(10 20)"><rect id="r" x="5" y="6" width="30" height="40"/><circle cx="100" cy="100" r="10"/></g>
    <path id="p"/><path id="arc" d="M0 50 A50 50 0 0 1 100 50"/><path id="curve" d="M0 0 C0 100 100 100 100 0"/>
    <polygon id="poly" points="1,2 9,4 5,8"/>
    <g id="n"><svg x="10" y="10" width="20" height="20" viewBox="0 0 100 100"><rect width="100" height="50"/></svg>
    <rect style="display: none" x="-50" y="-50" width="5" height="5"/></g></svg></body></html>`)
  const out = web.run(`const round = (v) => Math.round(v * 100) / 100
    const box = (id) => { const b = document.getElementById(id).getBBox(); return [b.x, b.y, b.width, b.height].map(round) }
    const empty = box('p')
    document.getElementById('p').setAttribute('d', 'M130 113 l4 -3 L138 106 H150 v10 z')
    JSON.stringify({ r: box('r'), g: box('g'), empty, p: box('p'), arc: box('arc'), curve: box('curve'), poly: box('poly'), n: box('n') })`)
  assert.deepEqual(JSON.parse(out as string), {
    r: [5, 6, 30, 40],
    g: [5, 6, 105, 104],
    empty: [0, 0, 0, 0],
    p: [130, 106, 20, 10],
    arc: [0, 0, 100, 50],
    curve: [0, 0, 100, 75],
    poly: [1, 2, 8, 6],
    n: [10, 10, 20, 10],
  })
})

type ConsoleMethods = Record<string, (...args: unknown[]) => void>

function consolePage(inspected: boolean) {
  const printed: string[] = []
  const reached: [string, unknown[]][] = []
  const names = ['log', 'warn', 'error', 'group', 'groupCollapsed', 'groupEnd']
  const global = { console: Object.fromEntries(names.map((name) => [name, (...args: unknown[]) => void reached.push([name, args])])) as unknown }
  bindHost(global, { inspected: () => inspected, print: (_: number, text: string) => void printed.push(text), now: () => 0 } as never)
  return { printed, reached, global }
}

test('console: an inspected page also hands each call to the V8 console, once, with the values themselves', () => {
  const { printed, reached, global } = consolePage(true)
  const console = createConsole() as unknown as ConsoleMethods
  const object = { a: 1 }
  console.log!('hi', object)
  console.groupCollapsed!('g')
  console.groupEnd!()
  console.info!('no V8 info here')
  assert.deepEqual(reached, [['log', ['hi', object]], ['groupCollapsed', ['g']], ['groupEnd', []]])
  assert.deepEqual(printed, ['hi { a: 1 }', 'g', 'no V8 info here'])
  global.console = console
  reached.length = 0
  ;(createConsole() as unknown as ConsoleMethods).log!('again')
  assert.deepEqual(reached, [], 'a console made over ours does not forward twice')
})

test('console: a page without an inspector keeps only the dev log', () => {
  const { printed, reached } = consolePage(false)
  ;(createConsole() as unknown as ConsoleMethods).log!('plain')
  assert.deepEqual([printed, reached], [['plain'], []])
})

test('network: a tracked request hands headers and bodies to the network observer only while it records', () => {
  const calls: unknown[][] = []
  let recording = true
  const network: NetworkObserver = {
    recording: () => recording,
    start: (...args) => void calls.push(['start', ...args]),
    response: (...args) => void calls.push(['response', ...args]),
    data: (id, chunk) => void calls.push(['data', id, [...chunk]]),
    end: (...args) => void calls.push(['end', ...args]),
    error: (...args) => void calls.push(['error', ...args]),
  }
  observe({ network })
  const tracked = Tracked.start('fetch', 'POST', 'http://app.acde/a', 2, false, [['x-a', '1']], new Uint8Array([1, 2]))!
  tracked.response(200, 'OK', [['content-type', 'text/plain']])
  tracked.received(3, new Uint8Array([7, 8, 9]))
  tracked.end()
  tracked.error('late')
  const id = tracked.id
  assert.deepEqual(calls, [
    ['start', id, 'fetch', 'POST', 'http://app.acde/a', [['x-a', '1']], new Uint8Array([1, 2])],
    ['response', id, 200, 'OK', [['content-type', 'text/plain']], false],
    ['data', id, [7, 8, 9]],
    ['end', id, 3],
  ])
  recording = false
  assert.equal(Tracked.start('fetch', 'GET', 'http://app.acde/b'), null, 'no observer wants it')
  observe(null)
})

test('network: app files the renderer serves itself are reported with their type, and only while recording', async () => {
  using web = await page()
  web.host.assets.set('/public/logo.png', new Uint8Array([1, 2, 3]))
  web.host.assets.set('/public/site.css', 'p { color: red }')
  const calls: unknown[][] = []
  let recording = true
  const network: NetworkObserver = {
    recording: () => recording,
    start: (id, kind, method, url) => void calls.push(['start', kind, method, url]),
    response: (id, status, statusText, headers) => void calls.push(['response', status, headers]),
    data: (id, chunk) => void calls.push(['data', chunk.length]),
    end: (id, bytes) => void calls.push(['end', bytes]),
    error: (id, message) => void calls.push(['error', message]),
  }
  web.context['__network'] = network
  web.run('__acdeDom.observe({ network: globalThis.__network })')
  web.dom.loader!(-1, 'http://acde.local/public/logo.png', 'image', '', true)
  web.dom.loader!(-1, 'http://acde.local/public/site.css', 'style', '', true)
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [
    ['start', 'image', 'GET', 'http://acde.local/public/logo.png'],
    ['response', 200, [['content-length', '3'], ['content-type', 'image/png']]],
    ['data', 3],
    ['end', 3],
    ['start', 'stylesheet', 'GET', 'http://acde.local/public/site.css'],
    ['response', 200, [['content-length', '16'], ['content-type', 'text/css']]],
    ['data', 16],
    ['end', 16],
  ])
  recording = false
  calls.length = 0
  web.dom.loader!(-1, 'http://acde.local/public/logo.png', 'image', '', true)
  assert.deepEqual(calls, [])
  web.run('__acdeDom.observe(null)')
})

test('network: an image the renderer takes from its cache is still reported, also from another host', async () => {
  using web = await page()
  web.host.assets.set('/pic.svg', '<svg xmlns="http://www.w3.org/2000/svg"/>')
  const calls: unknown[][] = []
  const network: NetworkObserver = {
    recording: () => true,
    start: (id, kind, method, url) => void calls.push(['start', kind, url]),
    response: (id, status) => void calls.push(['response', status]),
    data: (id, chunk) => void calls.push(['data', chunk.length]),
    end: (id, bytes) => void calls.push(['end', bytes]),
    error: (id, message) => void calls.push(['error', message]),
  }
  web.context['__network'] = network
  web.run('__acdeDom.observe({ network: globalThis.__network })')
  web.dom.loader!(-1, 'http://acde.local/pic.svg', 'image', '', true)
  web.dom.loader!(-1, 'https://elsewhere.example/favicon.ico', 'image', '', true)
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [
    ['start', 'image', 'http://acde.local/pic.svg'],
    ['response', 200],
    ['data', 41],
    ['end', 41],
    ['start', 'image', 'https://elsewhere.example/favicon.ico'],
    ['response', 200],
    ['end', 0],
  ])
  web.run('__acdeDom.observe(null)')
})

test('network: an image taken from the renderer cache is reported once as a cache hit, without reading the file', async () => {
  using web = await page()
  let reads = 0
  const read = web.host.readAsset.bind(web.host)
  web.host.readAsset = (url: string) => (reads++, read(url))
  const calls: unknown[][] = []
  const network: NetworkObserver = {
    recording: () => true,
    start: (id, kind, method, url) => void calls.push(['start', kind, url]),
    response: (id, status, statusText, headers, fromCache) => void calls.push(['response', status, headers, fromCache]),
    data: (id, chunk) => void calls.push(['data', chunk.length]),
    end: (id, bytes) => void calls.push(['end', bytes]),
    error: (id, message) => void calls.push(['error', message]),
  }
  web.context['__network'] = network
  web.run('__acdeDom.observe({ network: globalThis.__network })')
  web.dom.loader!(-1, 'http://acde.local/pic.svg', 'image', '', true, true)
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [
    ['start', 'image', 'http://acde.local/pic.svg'],
    ['response', 200, [['content-type', 'image/svg+xml']], true],
    ['end', 0],
  ])
  assert.equal(reads, 0)
  web.run('__acdeDom.observe(null)')
})
