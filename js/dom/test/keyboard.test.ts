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

test('Enter in a text field submits implicitly as in Chrome: beforeinput, then a click on the default button', async () => {
  using web = await form('<form id="f"><input id="a"><input id="b"><button id="go">go</button><button id="other">other</button></form>')
  assert.deepEqual(press(web, 'a', 'Enter'), [
    'keydown a Enter 13',
    'keypress a Enter 13',
    'beforeinput a insertLineBreak null true',
    'click go PointerEvent true 0 -1 ""',
    'submit f by go',
    'keyup a Enter 13',
  ])
  web.run(`document.getElementById('go').addEventListener('click', (e) => e.preventDefault(), { once: true })`)
  assert.ok(!press(web, 'a', 'Enter').includes('submit f by go'), 'a cancelled click on the default button submits nothing')

  web.run(`document.addEventListener('beforeinput', (e) => e.preventDefault(), { once: true })`)
  assert.deepEqual(press(web, 'a', 'Enter'), ['keydown a Enter 13', 'keypress a Enter 13', 'beforeinput a insertLineBreak null true', 'keyup a Enter 13'])
  web.run(`document.addEventListener('keypress', (e) => e.preventDefault(), { once: true })`)
  assert.deepEqual(press(web, 'a', 'Enter'), ['keydown a Enter 13', 'keypress a Enter 13', 'keyup a Enter 13'])
  assert.equal(web.run(`document.getElementById('a').value`), '')

  web.run(`document.getElementById('go').disabled = true`)
  assert.ok(!press(web, 'a', 'Enter').some((e) => e.startsWith('click') || e.startsWith('submit')), 'a disabled default button blocks implicit submission, even with another button after it')
})

test('implicit submission without a default button: only a form with one field that blocks it submits', async () => {
  using web = await form('<form id="f"><input id="a"><input id="b" type="number"><input id="c" type="checkbox"></form>')
  assert.ok(!press(web, 'a', 'Enter').some((e) => e.startsWith('submit')), 'two blocking fields: no submission')
  web.run(`document.getElementById('b').type = 'button'`)
  assert.ok(press(web, 'a', 'Enter').includes('submit f by null'), 'one blocking field: the form submits with no submitter')
  assert.ok(!press(web, 'c', 'Enter').some((e) => e.startsWith('submit')), 'Enter on a checkbox without a submit button does nothing')
})

test('Enter on a checkbox or radio clicks the first enabled submit button, as in Chrome', async () => {
  using web = await form('<form id="f"><input id="c" type="checkbox"><input id="r" type="radio"><button id="off" disabled>off</button><input id="go" type="submit"></form>')
  for (const id of ['c', 'r']) {
    assert.deepEqual(press(web, id, 'Enter'), [`keydown ${id} Enter 13`, `keypress ${id} Enter 13`, 'click go PointerEvent true 0 -1 ""', 'submit f by go', `keyup ${id} Enter 13`])
  }
  assert.equal(web.run(`document.getElementById('c').checked`), false, 'Enter does not toggle a checkbox')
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

test('Enter in a textarea and in contenteditable fires keypress before the line break; a cancelled keypress inserts nothing', async () => {
  using web = await form('<textarea id="t"></textarea><div id="c" contenteditable tabindex="0"></div>')
  const typed = press(web, 't', 'Enter').filter((e) => !e.startsWith('keyup'))
  assert.deepEqual(typed.slice(0, 3), ['keydown t Enter 13', 'keypress t Enter 13', 'beforeinput t insertLineBreak null true'])
  assert.equal(web.run(`document.getElementById('t').value`), '\n')
  web.run(`document.addEventListener('keypress', (e) => e.preventDefault(), { once: true })`)
  assert.deepEqual(press(web, 't', 'Enter'), ['keydown t Enter 13', 'keypress t Enter 13', 'keyup t Enter 13'])
  assert.equal(web.run(`document.getElementById('t').value`), '\n')
  assert.deepEqual(press(web, 'c', 'Enter').filter((e) => e.startsWith('key')), ['keydown c Enter 13', 'keypress c Enter 13', 'keyup c Enter 13'])
})

test('keys pressed for an Agent carry its token, frozen; a person\'s keys and a page\'s own events carry none', async () => {
  using web = await form('<input id="a">')
  web.run(`
    globalThis.marks = []
    for (const type of ['keydown', 'keypress', 'beforeinput', 'keyup', 'ping'])
      document.addEventListener(type, (e) => {
        const mark = Object.getOwnPropertyDescriptor(e, 'acdeInput')
        marks.push([type, e.isTrusted, mark ? mark.value.token : null, mark ? !mark.writable && !mark.configurable && Object.isFrozen(mark.value) : null])
      }, true)
  `)
  const { agentInput } = web.context['__acdeDom'] as { agentInput: (token: string, run: () => void) => void }
  agentInput('tok-1', () => void press(web, 'a', 'Enter'))
  assert.deepEqual(web.json('marks'), [
    ['keydown', true, 'tok-1', true], ['keypress', true, 'tok-1', true], ['beforeinput', true, 'tok-1', true], ['keyup', true, 'tok-1', true],
  ])
  web.run('marks.length = 0')
  press(web, 'a', 'Enter')
  web.run(`document.getElementById('a').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' })); document.dispatchEvent(new Event('ping'))`)
  assert.deepEqual(web.json('marks'), [
    ['keydown', true, null, null], ['keypress', true, null, null], ['beforeinput', true, null, null], ['keyup', true, null, null],
    ['keydown', false, null, null], ['ping', false, null, null],
  ])
})
