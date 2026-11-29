import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../../../dom/src/core/host.ts'
import { page } from '../../../dom/test/harness.ts'
import { MockHost } from '../../../dom/test/mock/host.ts'
import { InputMethod } from '../../src/ime.ts'
import { TextEntry, type TextInputState } from '../../src/text.ts'

bindHost({}, new MockHost())

function recorded() {
  const calls: unknown[][] = []
  const ime = InputMethod.of({ textInput: true, setTextInput: (...args: unknown[]) => void calls.push(args) })!
  return { calls, ime }
}

const state = (secret: boolean): TextInputState => ({
  text: 'a', cursor: 1, anchor: 1, secret, purpose: secret ? 8 : 0, hints: secret ? 0xc0 : 0, rect: { x: 0, y: 0, width: 1, height: 10 },
})

test('a secret field reaches the input method as a password, without its text', () => {
  const { calls, ime } = recorded()
  ime.focus(state(true))
  assert.deepEqual(calls, [['', 0, 0, 8, 0xc0, 0, 0, 1, 10]])
})

test('an ordinary field sends its text and leaving it disables text input', () => {
  const { calls, ime } = recorded()
  ime.focus(state(false))
  ime.focus(state(false))
  assert.deepEqual(calls, [['a', 1, 1, 0, 0, 0, 0, 1, 10]], 'an unchanged state is not sent again')
  ime.blur()
  assert.deepEqual(calls.at(-1), [])
})

test('without text-input the host window only places its own input method', () => {
  const rects: number[][] = []
  const ime = InputMethod.of({ setImeArea: (...rect: number[]) => void rects.push(rect) })!
  ime.focus(state(false))
  assert.deepEqual(rects, [[0, 0, 1, 10]])
  assert.equal(InputMethod.of({}), null)
})

test('password inputs and secret autocomplete tokens count as secret fields', async () => {
  using web = await page(`<!doctype html><html><body>
    <input id="plain"><input id="pw" type="password"><input id="otp" autocomplete="one-time-code">
    <input id="login" autocomplete="section-a Current-Password"><textarea id="key" autocomplete="new-password"></textarea>
    <input id="user" autocomplete="username"><div id="div" autocomplete="current-password"></div>
  </body></html>`)
  const secret = (id: string) => TextEntry.secret(web.run(`document.getElementById('${id}')`))
  assert.deepEqual(['plain', 'pw', 'otp', 'login', 'key', 'user', 'div'].map(secret), [false, true, true, true, true, false, false])
})

test('the field type and inputmode become the text-input content type', async () => {
  using web = await page(`<!doctype html><html><body>
    <input id="text"><input id="mail" type="email"><input id="link" type="url"><input id="phone" type="tel">
    <input id="count" type="number"><input id="code" inputmode="numeric"><textarea id="note"></textarea>
    <input id="pw" type="password"><input id="otp" autocomplete="one-time-code"><input id="plain" spellcheck="false">
  </body></html>`)
  const type = (id: string) => {
    const field = web.run(`document.getElementById('${id}')`) as Element
    const { purpose, hints } = TextEntry.contentType(field, TextEntry.secret(field))
    return [purpose, hints]
  }
  assert.deepEqual(
    ['text', 'mail', 'link', 'phone', 'count', 'code', 'note', 'pw', 'otp', 'plain'].map(type),
    [[0, 0x2], [6, 0], [5, 0], [4, 0], [3, 0], [2, 0], [0, 0x202], [8, 0xc0], [9, 0xc0], [0, 0]],
  )
})

test('a field focused by script or by the window coming back takes the input method without a frame or a key', async () => {
  using web = await page('<!doctype html><html><body><input id="search"><button id="other">x</button></body></html>')
  const { calls, ime } = recorded()
  const text = new TextEntry(web.internals, web.dom as never)
  text.attachIme(ime)
  web.run(`document.getElementById('search').focus()`)
  await Promise.resolve()
  assert.ok(calls.some((c) => c.length > 0), `focus() alone hands the field to the input method: ${JSON.stringify(calls)}`)
  calls.length = 0
  web.run(`document.getElementById('other').focus()`)
  await Promise.resolve()
  assert.deepEqual(calls, [[]])
  calls.length = 0
  text.surfaceActive = false
  web.run(`document.getElementById('search').focus()`)
  await Promise.resolve()
  assert.equal(calls.length, 0, 'not while the window is inactive')
  text.surfaceActive = true
  await Promise.resolve()
  assert.ok(calls.some((c) => c.length > 0), `the window coming back hands it over again: ${JSON.stringify(calls)}`)
})

test('deleting around the cursor counts UTF-8 bytes back to characters', async () => {
  using web = await page('<!doctype html><html><body><input id="field" value="你好ab"></body></html>')
  const { ime } = recorded()
  const text = new TextEntry(web.internals, web.dom as never)
  text.attachIme(ime)
  web.run(`const f = document.getElementById('field'); f.focus(); f.setSelectionRange(4, 4)`)
  await Promise.resolve()
  text.report()
  text.deleteSurrounding(5, 0)
  assert.equal(web.run(`document.getElementById('field').value`), '你')
})
