import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb } from './harness.ts'

const written = (check: string) =>
  `<!doctype html><html><head><title>${check} written</title></head><body><h1 id="new">new</h1><script>` +
  `window.seen = { ran: true, oldGone: !document.getElementById('old'), title: document.title, newShown: !!document.getElementById('new'), ` +
  `bodies: document.getElementsByTagName('body').length, heads: document.getElementsByTagName('head').length }` +
  `</script></body></html>`

/** a string literal that can stand inside an inline <script>: its "</script>" must not end that script */
const inScript = (text: string) => JSON.stringify(text).replace(/<\//g, '<\\/')

test('document.write while the page is parsed puts the markup into the document', async () => {
  using web = createWeb()
  await web.internals.loadPage(`<!doctype html><html><head><title>A</title></head><body><h1 id="old">old</h1>` +
    `<script>document.write('<p id="inline">inline</p>')</script></body></html>`)
  await web.wait(5)
  assert.deepEqual(web.json(`({ inserted: !!document.getElementById('inline'), title: document.title, old: !!document.getElementById('old') })`), {
    inserted: true, title: 'A', old: true,
  })
})

test('document.open, write and close after load replace the document: its title, its body, and its scripts run', async () => {
  using web = createWeb()
  await web.internals.loadPage(`<!doctype html><html><head><title>B old</title></head><body><h1 id="old">old</h1></body></html>`)
  await web.wait(5)
  web.run(`document.open(); document.write(${JSON.stringify(written('B'))}); document.close()`)
  await web.wait(5)
  assert.deepEqual(web.json('window.seen ?? null'), { ran: true, oldGone: true, title: 'B written', newShown: true, bodies: 1, heads: 1 })
  assert.deepEqual(web.json(`({ title: document.title, old: !!document.getElementById('old'), first: document.body.firstElementChild.id })`), {
    title: 'B written', old: false, first: 'new',
  })
})

test('document.write after load with no open opens the document by itself, as open would', async () => {
  using web = createWeb()
  await web.internals.loadPage(`<!doctype html><html><head><title>C old</title></head><body><h1 id="old">old</h1>` +
    `<script>window.loads = 0; window.addEventListener('load', () => {` +
    ` window.loads++; setTimeout(() => document.write(${inScript(written('C'))}), 0) })</script></body></html>`)
  await web.wait(20)
  assert.deepEqual(web.json('window.seen ?? null'), { ran: true, oldGone: true, title: 'C written', newShown: true, bodies: 1, heads: 1 })
  assert.equal(web.json('window.loads'), 1, "the old page's load handler runs once: writing does not load the page again")
})

test('document.write strings written in several calls between open and close make one document', async () => {
  using web = createWeb()
  await web.internals.loadPage(`<!doctype html><html><head><title>D old</title></head><body><h1 id="old">old</h1></body></html>`)
  await web.wait(5)
  web.run(`document.open(); document.write('<!doctype html><html><head><title>D'); document.writeln(' written</title></head>');` +
    ` document.write('<body><p id="p">p</p></body></html>'); document.close()`)
  await web.wait(5)
  assert.deepEqual(web.json(`({ title: document.title, p: !!document.getElementById('p'), old: !!document.getElementById('old') })`), {
    title: 'D written', p: true, old: false,
  })
})
