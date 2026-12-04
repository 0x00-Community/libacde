import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

async function form(html: string): Promise<Web> {
  const web = await page(`<!doctype html><html><body>${html}</body></html>`)
  for (const id of web.json<string[]>('[...document.querySelectorAll("[id]")].map((e) => e.id)')) {
    web.dom.boxes.set(web.internals.idOf(web.run(`document.getElementById('${id}')`)), { x: 0, y: 0, width: 80, height: 20 })
  }
  web.internals.input.onKeyDefault = (target, key, _code, modifiers) =>
    void web.internals.editing.editKey(target as never, key, !!(modifiers.ctrl || modifiers.meta), !!modifiers.shift)
  web.run(`
    globalThis.log = []
    for (const type of ['keydown', 'keypress', 'beforeinput', 'input', 'change', 'click', 'submit', 'keyup'])
      document.addEventListener(type, (e) => {
        const what = type.startsWith('key') ? e.key + ' ' + e.which
          : type === 'beforeinput' ? e.inputType + ' ' + e.data + ' ' + e.cancelable
          : type === 'click' ? [e.constructor.name, e.isTrusted, e.detail, e.pointerId, JSON.stringify(e.pointerType)].join(' ')
          : type === 'submit' ? 'by ' + (e.submitter ? e.submitter.id : null)
          : ''
        log.push((type + ' ' + e.target.id + ' ' + what).trim())
        if (type === 'submit') e.preventDefault()
      }, true)
  `)
  return web
}

function press(web: Web, id: string, key: string, code = key): string[] {
  web.run(`document.getElementById('${id}').focus(); log.length = 0`)
  web.internals.input.key('keydown', key, code)
  web.internals.input.key('keyup', key, code)
  return web.json<string[]>('log')
}

test('Enter in a text field fires keypress with which 13 that a page can act on, as a game\'s name box does', async () => {
  using web = await form('<input id="name">')
  web.run(`globalThis.started = 0; document.getElementById('name').addEventListener('keypress', (e) => { if ((e.which || e.keyCode) === 13) started++ })`)
  assert.deepEqual(press(web, 'name', 'Enter').filter((e) => e.startsWith('key')), ['keydown name Enter 13', 'keypress name Enter 13', 'keyup name Enter 13'])
  assert.equal(web.run('started'), 1)
  web.run(`document.getElementById('name').addEventListener('keydown', (e) => e.preventDefault(), { once: true })`)
  assert.deepEqual(press(web, 'name', 'Enter'), ['keydown name Enter 13', 'keyup name Enter 13'], 'a cancelled keydown has no keypress')
  for (const [key, code] of [['Shift', 'ShiftLeft'], ['ArrowLeft', 'ArrowLeft'], ['Escape', 'Escape'], ['Backspace', 'Backspace'], ['Tab', 'Tab'], ['F5', 'F5']]) {
    assert.ok(!press(web, 'name', key!, code).some((e) => e.startsWith('keypress')), `no keypress for ${key}`)
  }
})

test('input buttons activate with Enter on keypress and Space on keyup; Space toggles a checkbox, as in Chrome', async () => {
  using web = await form('<form id="f"><input id="a"><input id="go" type="submit"><input id="c" type="checkbox"><input id="r" type="radio" name="g"></form>')
  assert.deepEqual(press(web, 'go', 'Enter'), ['keydown go Enter 13', 'keypress go Enter 13', 'click go PointerEvent true 0 -1 ""', 'submit f by go', 'keyup go Enter 13'])
  assert.deepEqual(press(web, 'go', ' ', 'Space'), ['keydown go   32', 'keypress go   32', 'keyup go   32', 'click go PointerEvent true 0 -1 ""', 'submit f by go'])
  assert.deepEqual(press(web, 'c', ' ', 'Space'), ['keydown c   32', 'keypress c   32', 'keyup c   32', 'click c PointerEvent true 0 -1 ""', 'input c', 'change c'])
  assert.equal(web.run(`document.getElementById('c').checked`), true)
  press(web, 'r', ' ', 'Space')
  assert.equal(web.run(`document.getElementById('r').checked`), true)
  web.run(`document.getElementById('c').addEventListener('keydown', (e) => e.preventDefault(), { once: true })`)
  assert.deepEqual(press(web, 'c', ' ', 'Space'), ['keydown c   32', 'keyup c   32'])
  assert.equal(web.run(`document.getElementById('c').checked`), true)
})
