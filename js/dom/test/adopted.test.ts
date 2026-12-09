import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

function adopted(web: Web, root: string): string[] {
  const keys = web.dom.adoptedSheets.get(web.internals.idOf(web.run(root))) ?? []
  return keys.map((key) => web.dom.constructedSheets.get(key)!.text)
}

const SHEETS = `
  globalThis.sheet = (text) => { const s = new CSSStyleSheet(); s.replaceSync(text); return s }
  globalThis.a = sheet('#t { color: red }')
  globalThis.b = sheet('#t { color: blue }')
  globalThis.c = sheet('#t { color: green }')
`

test('document.adoptedStyleSheets is an observable array: every way of changing it reaches the runtime, in order', async () => {
  using web = await page('<!doctype html><html><body><p id="t"></p></body></html>')
  web.run(SHEETS)
  assert.deepEqual(web.json(`[
    'adoptedStyleSheets' in Document.prototype, 'adoptedStyleSheets' in ShadowRoot.prototype, document.adoptedStyleSheets.length,
    Array.isArray(document.adoptedStyleSheets), document.adoptedStyleSheets === document.adoptedStyleSheets,
  ]`), [true, true, 0, true, true])
  web.run('document.adoptedStyleSheets.push(a)')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: red }'], 'push, as react-resizable-panels does')
  web.run('document.adoptedStyleSheets.push(b, c)')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: red }', '#t { color: blue }', '#t { color: green }'])
  web.run('document.adoptedStyleSheets.reverse()')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: green }', '#t { color: blue }', '#t { color: red }'])
  web.run('document.adoptedStyleSheets.splice(1, 1)')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: green }', '#t { color: red }'])
  web.run('document.adoptedStyleSheets[1] = b; document.adoptedStyleSheets[2] = b')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: green }', '#t { color: blue }', '#t { color: blue }'], 'a sheet may be adopted twice')
  web.run('document.adoptedStyleSheets.pop()')
  assert.deepEqual(web.json('[document.adoptedStyleSheets.length, document.adoptedStyleSheets[0] === c, document.adoptedStyleSheets[1] === b, 2 in document.adoptedStyleSheets]'), [2, true, true, false])
  assert.deepEqual(web.json('Object.keys(document.adoptedStyleSheets)'), ['0', '1'])
  assert.equal(web.run('document.adoptedStyleSheets[5] = a'), web.run('a'))
  assert.equal(web.json('document.adoptedStyleSheets.length'), 2, 'an index past the end is not set')
  web.run('document.adoptedStyleSheets.length = 1')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: green }'])
  web.run('document.adoptedStyleSheets = [a, c]')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: red }', '#t { color: green }'])
  web.run('document.adoptedStyleSheets = new Set([b])')
  assert.deepEqual(adopted(web, 'document'), ['#t { color: blue }'], 'any iterable')
  web.run('document.adoptedStyleSheets = []')
  assert.deepEqual(adopted(web, 'document'), [])
})

test('adoptedStyleSheets takes only constructed sheets of its document, and a refused assignment changes nothing', async () => {
  using web = await page('<!doctype html><html><head><style>p {}</style></head><body></body></html>')
  web.run(SHEETS)
  web.run('document.adoptedStyleSheets = [a]')
  const thrown = (code: string) => web.json(`(() => { try { ${code}; return 'no error' } catch (e) { return [e.constructor.name, e.name] } })()`)
  assert.deepEqual(thrown(`document.adoptedStyleSheets = [b, document.querySelector('style').sheet]`), ['DOMException', 'NotAllowedError'])
  assert.deepEqual(thrown(`document.adoptedStyleSheets.push(document.styleSheets[0])`), ['DOMException', 'NotAllowedError'])
  assert.deepEqual(thrown(`document.adoptedStyleSheets = [b, 'p {}']`), ['TypeError', 'TypeError'])
  assert.deepEqual(thrown(`document.adoptedStyleSheets.push({})`), ['TypeError', 'TypeError'])
  assert.deepEqual(thrown(`document.adoptedStyleSheets = 5`), ['TypeError', 'TypeError'])
  assert.deepEqual(thrown(`document.implementation.createHTMLDocument('').adoptedStyleSheets = [b]`), ['DOMException', 'NotAllowedError'])
  assert.deepEqual(adopted(web, 'document'), ['#t { color: red }'])
  assert.deepEqual(web.json('[document.adoptedStyleSheets.length, document.adoptedStyleSheets[0] === a]'), [1, true])
  assert.deepEqual(thrown(`document.adoptedStyleSheets.length = 1.5`), ['RangeError', 'RangeError'])
  assert.deepEqual(thrown(`Object.defineProperty(document.adoptedStyleSheets, 0, { get() { return b } })`), ['TypeError', 'TypeError'])
  assert.deepEqual(thrown(`Object.preventExtensions(document.adoptedStyleSheets)`), ['TypeError', 'TypeError'])
})

test('adoptedStyleSheets keeps its list to itself: setters on Array.prototype never see it', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(SHEETS)
  assert.equal(web.json(`(() => {
    let backing = null
    Object.defineProperty(Array.prototype, '1', { configurable: true, set(v) { backing = this } })
    document.adoptedStyleSheets = [a, b]
    document.adoptedStyleSheets.push(c)
    document.adoptedStyleSheets[1] = c
    delete Array.prototype['1']
    return backing
  })()`), null)
})

test('changing an adopted sheet gives the runtime its new rules, media and disabled flag', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(SHEETS)
  web.run('document.adoptedStyleSheets = [a]')
  web.run(`a.replaceSync('p { color: red } @import url(x.css); div { color: blue }')`)
  assert.deepEqual(adopted(web, 'document'), ['p { color: red }\ndiv { color: blue }'], 'replaceSync drops @import rules')
  web.run(`a.insertRule('span { margin: 0 }', 1)`)
  assert.deepEqual(adopted(web, 'document'), ['p { color: red }\nspan { margin: 0 }\ndiv { color: blue }'])
  web.run('a.deleteRule(0)')
  assert.deepEqual(adopted(web, 'document'), ['span { margin: 0 }\ndiv { color: blue }'])
  assert.deepEqual(web.json(`(() => { try { a.insertRule('@import url(x.css);') } catch (e) { return e.name } })()`), 'SyntaxError')
  web.run('a.disabled = true')
  const key = web.dom.adoptedSheets.get(web.internals.idOf(web.run('document')))![0]!
  assert.equal(web.dom.constructedSheets.get(key)!.disabled, true)
  await web.run(`a.replace('em { color: red }')`)
  assert.deepEqual(adopted(web, 'document'), ['em { color: red }'])
  web.run(`globalThis.m = new CSSStyleSheet({ media: 'print', baseURL: '/styles/' }); m.replaceSync('p { color: red }'); document.adoptedStyleSheets.push(m)`)
  const last = web.dom.adoptedSheets.get(web.internals.idOf(web.run('document')))!.at(-1)!
  assert.deepEqual(web.dom.constructedSheets.get(last), { text: 'p { color: red }', media: 'print', disabled: false, baseUrl: 'http://acde.local/styles/' })
  assert.equal(web.json(`(() => { try { new CSSStyleSheet({ baseURL: 'http://[' }) } catch (e) { return e.name } })()`), 'NotAllowedError')
})

test('a shadow root adopts its own sheets, under its host', async () => {
  using web = await page('<!doctype html><html><body><div id="host"></div></body></html>')
  web.run(SHEETS)
  web.run(`globalThis.root = document.getElementById('host').attachShadow({ mode: 'open' }); root.adoptedStyleSheets = [b]; document.adoptedStyleSheets = [a]`)
  assert.deepEqual(adopted(web, 'document.getElementById("host")'), ['#t { color: blue }'])
  assert.deepEqual(adopted(web, 'document'), ['#t { color: red }'])
  assert.deepEqual(web.json('[root.adoptedStyleSheets.length, root.adoptedStyleSheets !== document.adoptedStyleSheets, Array.isArray(root.adoptedStyleSheets), root.styleSheets.length]'), [1, true, true, 0])
  web.run(`b.replaceSync('#t { color: purple }')`)
  assert.deepEqual(adopted(web, 'document.getElementById("host")'), ['#t { color: purple }'], 'every tree that adopts it has the new rules')
})
