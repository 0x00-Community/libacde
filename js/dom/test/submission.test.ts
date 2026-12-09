import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { SessionHandoff } from '../src/dom/navigation.ts'
import { page } from './harness.ts'

type Left = { url: string; target: string; resource: { body: string; type: string } | null; type: string | null }

function leaves(web: Awaited<ReturnType<typeof page>>): Left[] {
  const out: Left[] = []
  web.internals.env.navigate = (url: string, target: string, session?: SessionHandoff) => {
    const entry = session?.entries[session.index]
    const resource = entry?.resource ? { body: Buffer.from(entry.resource.body, 'base64').toString('latin1'), type: entry.resource.type } : null
    out.push({ url, target, resource, type: session?.type ?? null })
  }
  return out
}

const FORM = `<!doctype html><html><body><form id="f" action="/search">
  <input name="q" value="a b&c">
  <input type="hidden" name="_charset_">
  <input type="checkbox" name="on" checked><input type="checkbox" name="off">
  <input type="radio" name="r" value="2" checked>
  <select name="s" multiple><option selected>x</option><option value="y" selected>Y</option><option selected disabled>z</option></select>
  <input name="dis" value="no" disabled>
  <fieldset disabled><input name="inside" value="no"></fieldset>
  <input type="file" name="up">
  <input name="d" value="dir" dirname="d.dir">
  <button name="b" value="pressed" id="go">Go</button>
  <input type="submit" name="other" value="no">
  <input type="image" name="pic" id="pic">
</form></body></html>`

test('form submission: GET puts the entry list in the action URL, as Chrome does, from a click on the submit button', async () => {
  using web = await page(FORM)
  const left = leaves(web)
  web.run(`document.getElementById('go').click()`)
  await web.wait(5)
  assert.deepEqual(left, [{
    url: 'http://acde.local/search?q=a+b%26c&_charset_=UTF-8&on=on&r=2&s=x&s=y&up=&d=dir&d.dir=ltr&b=pressed',
    target: '_self', resource: null, type: 'push',
  }])
})

test('form submission: submit() plans a navigation without firing submit or validating, and the latest plan wins', async () => {
  using web = await page(`<!doctype html><html><body><form id="f" action="/one"><input name="a" value="1" required pattern="x"></form></body></html>`)
  const left = leaves(web)
  web.run(`globalThis.log = []
    const f = document.getElementById('f')
    f.addEventListener('submit', () => log.push('submit'))
    f.submit()
    f.action = '/two'
    f.submit()`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), [])
  assert.deepEqual(left.map((l) => l.url), ['http://acde.local/two?a=1'])
})

test('form submission: requestSubmit validates, fires submit with the submitter, honours preventDefault and the formaction / formmethod / formtarget of the submitter', async () => {
  using web = await page(`<!doctype html><html><body><form id="f" action="/a" method="post">
    <input name="n" value="v"><button id="b" formaction="/b" formmethod="get">b</button><button id="t" formtarget="_blank" formmethod="get">t</button>
    <input id="text" name="text"><input type="checkbox" id="c"></form><form id="g"><button id="foreign">x</button></form></body></html>`)
  const left = leaves(web)
  web.run(`globalThis.log = []
    const f = document.getElementById('f')
    f.addEventListener('submit', (e) => { log.push([e.constructor.name, e.submitter?.id ?? null, e.bubbles, e.cancelable]); if (globalThis.cancel) e.preventDefault() })
    globalThis.cancel = true
    f.requestSubmit()
    globalThis.cancel = false
    f.requestSubmit(document.getElementById('b'))
    log.push(['errors', ...[document.getElementById('text'), document.getElementById('c'), document.getElementById('foreign')].map((s) => { try { f.requestSubmit(s) } catch (e) { return e.name } })])`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), [['SubmitEvent', null, true, true], ['SubmitEvent', 'b', true, true], ['errors', 'TypeError', 'TypeError', 'NotFoundError']])
  assert.deepEqual(left.map((l) => [l.url, l.target, l.resource]), [['http://acde.local/b?n=v&text=', '_self', null]])
  web.run(`document.getElementById('t').click()`)
  await web.wait(5)
  assert.deepEqual(left.at(-1), { url: 'http://acde.local/a?n=v&text=', target: '_blank', resource: null, type: null }, 'another window gets the URL')
})

test('form submission: requestSubmit or a click inside a submit listener does nothing; submit() there is still planned', async () => {
  using web = await page(`<!doctype html><html><body><form id="f" action="/x"><input name="a" value="1"><button id="b">b</button></form></body></html>`)
  const left = leaves(web)
  web.run(`globalThis.log = []
    const f = document.getElementById('f')
    f.addEventListener('submit', () => { log.push('submit'); f.requestSubmit(); document.getElementById('b').click() })
    f.requestSubmit()`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), ['submit'])
  assert.equal(left.length, 1)
})

test('form submission: POST sends the entry list as the body in each enctype, newlines as CRLF, lone surrogates as U+FFFD', async () => {
  for (const [enctype, check] of [
    ['', (l: Left) => assert.deepEqual(l.resource, { body: 'a%0D%0Ab=x%0D%0Ay%0D%0Az&u=%EF%BF%BD', type: 'application/x-www-form-urlencoded' })],
    ['TEXT/plain', (l: Left) => assert.deepEqual(l.resource, { body: 'a\r\nb=x\r\ny\r\nz\r\nu=�\r\n'.replace('�', '\xEF\xBF\xBD'), type: 'text/plain' })],
    ['multipart/form-data', (l: Left) => {
      const boundary = /^multipart\/form-data; boundary=(.+)$/.exec(l.resource!.type)![1]!
      assert.equal(l.resource!.body, [
        `--${boundary}\r\nContent-Disposition: form-data; name="a%0D%0Ab"\r\n\r\nx\r\ny\r\nz\r\n`,
        `--${boundary}\r\nContent-Disposition: form-data; name="u"\r\n\r\n\xEF\xBF\xBD\r\n`,
        `--${boundary}\r\nContent-Disposition: form-data; name="f"; filename="n.txt"\r\nContent-Type: text/plain\r\n\r\nhi\r\n`,
        `--${boundary}--\r\n`,
      ].join(''))
    }],
  ] as const) {
    using web = await page(`<!doctype html><html><body><form id="f" method="POST" action="/post" enctype="${enctype}"><textarea name="a&#10;b"></textarea></form></body></html>`)
    const left = leaves(web)
    web.run(`const f = document.getElementById('f')
      f.querySelector('textarea').value = 'x\\ry\\nz'
      f.addEventListener('formdata', (e) => { e.formData.append('u', '\\uD800'); if (${JSON.stringify(enctype)} === 'multipart/form-data') e.formData.append('f', new File(['hi'], 'n.txt', { type: 'text/plain' })) })
      f.submit()`)
    await web.wait(5)
    assert.equal(left.length, 1, enctype)
    assert.equal(left[0]!.url, 'http://acde.local/post', enctype)
    check(left[0]!)
  }
})

test('form submission: a POST to the current URL is not a fragment navigation, and navigate sees its formData', async () => {
  using web = await page(`<!doctype html><html><body><form id="f" method="post" action="#here"><input name="a" value="1"></form><form id="g" action="#there"><input name="b" value="2"></form></body></html>`)
  const left = leaves(web)
  web.run(`globalThis.log = []
    navigation.addEventListener('navigate', (e) => log.push([e.destination.url, e.formData ? [...e.formData] : null, e.sourceElement?.id ?? null]))
    document.getElementById('f').submit()`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), [['http://acde.local/#here', [['a', '1']], 'f']])
  assert.deepEqual(left.map((l) => [l.url, l.resource]), [['http://acde.local/#here', { body: 'a=1', type: 'application/x-www-form-urlencoded' }]])
  web.run(`document.getElementById('g').submit()`)
  await web.wait(5)
  assert.deepEqual(left.at(-1)!.url, 'http://acde.local/?b=2#there', 'a GET changes the query, so it leaves the document')
})

test('form submission: a POST this window cannot carry is refused, a disconnected form submits nothing, mailto gets a query', async () => {
  using web = await page(`<!doctype html><html><body><form id="away" method="post" action="https://example.com/x"><input name="a" value="1"></form>
    <form id="blank" method="post" target="_blank" action="/x"></form><form id="mail" action="mailto:a@b.c"><input name="subject" value="a b"></form></body></html>`)
  const left = leaves(web)
  web.run(`document.getElementById('away').submit(); document.getElementById('blank').submit(); const loose = document.createElement('form'); loose.action = '/x'; loose.submit()`)
  await web.wait(5)
  assert.equal(left.length, 0)
  assert.ok(web.host.logs.some(([, line]) => line.includes('https://example.com/x') && line.includes('not sent')))
  web.run(`document.getElementById('mail').submit()`)
  await web.wait(5)
  assert.deepEqual(left.map((l) => l.url), ['mailto:a@b.c?subject=a%20b'])
})

test('form submission: an image button adds its coordinate; the formdata event can change the entry list; FormData(form, submitter) checks the submitter', async () => {
  using web = await page(FORM)
  const result = web.json(`(() => {
    const f = document.getElementById('f')
    const pic = document.getElementById('pic')
    let seen = null
    f.addEventListener('submit', (e) => { e.preventDefault(); seen = [...new FormData(f, e.submitter)].filter(([k]) => k.startsWith('pic')) })
    pic.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, clientX: 7, clientY: 9 }))
    const clicked = seen
    pic.click()
    const plain = seen
    let nested = null
    f.addEventListener('formdata', (e) => { e.formData.append('extra', 'yes'); try { new FormData(f) } catch (error) { nested = error.name } }, { once: true })
    const withExtra = new FormData(f).getAll('extra')
    const errors = [document.getElementById('f').querySelector('[name=q]'), document.createElement('button')].map((s) => { try { new FormData(f, s) } catch (e) { return e.name } })
    return { clicked, plain, nested, withExtra, errors, names: [...new FormData(f, document.getElementById('go'))].map(([k]) => k) }
  })()`)
  assert.deepEqual(result, {
    clicked: [['pic.x', '7'], ['pic.y', '9']],
    plain: [['pic.x', '0'], ['pic.y', '0']],
    nested: 'InvalidStateError',
    withExtra: ['yes'],
    errors: ['TypeError', 'NotFoundError'],
    names: ['q', '_charset_', 'on', 'r', 's', 's', 'up', 'd', 'd.dir', 'b'],
  })
})

test('form submission: action, enctype and the submitter overrides reflect as the HTML standard says', async () => {
  using web = await page(`<!doctype html><html><body><form id="f"><button id="b">b</button></form></body></html>`)
  const result = web.json(`(() => {
    const f = document.getElementById('f'), b = document.getElementById('b')
    const out = [f.action, f.enctype, f.encoding, f.method, b.formAction, b.formEnctype, b.formMethod]
    f.setAttribute('action', 'x'); f.setAttribute('enctype', 'bogus'); f.setAttribute('method', 'PoSt')
    b.setAttribute('formaction', ''); b.setAttribute('formenctype', 'TEXT/PLAIN'); b.setAttribute('formmethod', 'put')
    out.push(f.action, f.enctype, f.method, b.formAction, b.formEnctype, b.formMethod)
    return out
  })()`)
  assert.deepEqual(result, [
    'http://acde.local/', 'application/x-www-form-urlencoded', 'application/x-www-form-urlencoded', 'get', 'http://acde.local/', '', '',
    'http://acde.local/x', 'application/x-www-form-urlencoded', 'post', 'http://acde.local/', 'text/plain', 'get',
  ])
})
