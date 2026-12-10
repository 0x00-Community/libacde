import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Window } from 'happy-dom'
import { agentToken, type DomNative, type WebInternals } from '@acde/dom'
import type { Host } from '../../src/host'
import { PageInspect } from '../../src/dev/inspect.ts'

function page(html: string) {
  const window = new Window({ url: 'http://acde.local/' })
  window.document.body.innerHTML = html
  const ids = new Map<unknown, number>()
  const nodes = new Map<number, unknown>()
  const idOf = (node: unknown) => {
    if (!ids.has(node)) {
      ids.set(node, ids.size + 1)
      nodes.set(ids.size, node)
    }
    return ids.get(node)!
  }
  const typed: string[] = []
  const tokens: (string | null)[] = []
  const pressed: [readonly (readonly number[])[], string | null][] = []
  const internals = {
    window: window as unknown as typeof globalThis,
    document: window.document as unknown as Document,
    editing: {
      insertText: () => {},
      disabledControl: (field: HTMLInputElement) => field.disabled || field.closest('fieldset[disabled]') !== null,
      readOnlyControl: (field: HTMLInputElement) => field.readOnly && field.type !== 'range',
    },
    idOf,
    nodeOf: (id: number) => nodes.get(id) ?? null,
  } as unknown as WebInternals
  const host = {
    zoom: 1,
    insertText: (text: string) => {
      typed.push(text)
      tokens.push(agentToken())
    },
    agentKeys: (chords: readonly (readonly number[])[], token: string | null) => {
      pressed.push([chords, token])
      return true
    },
  } as unknown as Host
  const inspect = new PageInspect(internals, {} as DomNative, host, () => [0, 0])
  const id = (selector: string) => idOf(window.document.querySelector(selector))
  const events: string[] = []
  for (const type of ['input', 'change']) {
    window.document.addEventListener(type, (event) => void events.push(`${event.type} ${(event.target as unknown as HTMLInputElement).id} ${event.bubbles}`))
  }
  return { window, inspect, id, typed, tokens, pressed, events }
}

test('settext sets the value of a range and fires input then change, as Playwright fill does', () => {
  const { window, inspect, id, typed, events } = page('<input id="quality" type="range" min="0" max="100" value="80">')
  assert.deepEqual(inspect.type(id('#quality'), ' 35 ', true), { value: '35' })
  assert.equal((window.document.querySelector('#quality') as unknown as HTMLInputElement).value, '35')
  assert.deepEqual(events, ['input quality true', 'change quality true'])
  assert.deepEqual(typed, [])
  assert.equal(window.document.activeElement?.id, 'quality')
})

test('every type Playwright sets instead of typing into takes settext', () => {
  const values: Record<string, string> = {
    color: '#336699', date: '2026-12-09', time: '13:45', 'datetime-local': '2026-12-09T13:45', month: '2026-12', range: '7', week: '2026-W50',
  }
  for (const [kind, value] of Object.entries(values)) {
    const { inspect, id, events } = page(`<input id="field" type="${kind}">`)
    assert.deepEqual(inspect.type(id('#field'), value, true), { value }, kind)
    assert.deepEqual(events, ['input field true', 'change field true'], kind)
  }
})

test('the value goes through the prototype setter, so a framework tracking the element\'s own value property sees a change', () => {
  const { window, inspect, id } = page('<input id="quality" type="range" value="80">')
  const input = window.document.querySelector('#quality') as unknown as HTMLInputElement
  const tracked: string[] = []
  const own = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), 'value')!
  Object.defineProperty(input, 'value', {
    configurable: true,
    get: () => own.get!.call(input),
    set: (value: string) => {
      tracked.push(value)
      own.set!.call(input, value)
    },
  })
  inspect.type(id('#quality'), '20', true)
  assert.deepEqual(tracked, [])
  assert.equal(input.value, '20')
})

test('type, which adds text, refuses a range instead of reporting a value it did not change', () => {
  const { inspect, id, events } = page('<input id="quality" type="range" value="80">')
  assert.throws(() => inspect.type(id('#quality'), '5', false), /an input of type "range" takes no typed text; settext sets its value/)
  assert.deepEqual(events, [])
})

test('inputs that hold no text say so', () => {
  for (const kind of ['checkbox', 'radio', 'file', 'submit', 'button', 'reset', 'image', 'hidden']) {
    const { inspect, id, typed } = page(`<input id="field" type="${kind}">`)
    assert.throws(() => inspect.type(id('#field'), 'x', true), new RegExp(`an input of type "${kind}" cannot be typed into`), kind)
    assert.deepEqual(typed, [], kind)
  }
})

test('settext on a number field takes a number only', () => {
  const { inspect, id, typed } = page('<input id="count" type="number">')
  assert.throws(() => inspect.type(id('#count'), 'many', true), /an input of type "number" takes a number/)
  assert.deepEqual(typed, [])
  inspect.type(id('#count'), '12', true)
  assert.deepEqual(typed, ['12'])
})

test('a disabled or read-only field is refused, so the text does not land in whatever had focus', () => {
  const fields = '<input id="on"><input id="off" disabled><input id="fixed" readonly><input id="level" type="range" disabled>'
  const { inspect, id, typed } = page(`${fields}<fieldset disabled><input id="inside"></fieldset>`)
  assert.throws(() => inspect.type(id('#off'), 'x', true), /this field is disabled/)
  assert.throws(() => inspect.type(id('#inside'), 'x', true), /this field is disabled/)
  assert.throws(() => inspect.type(id('#fixed'), 'x', false), /this field is read-only/)
  assert.throws(() => inspect.type(id('#level'), '3', true), /this field is disabled/)
  assert.deepEqual(typed, [])
})

test('text fields still take the text through the input method', () => {
  const { inspect, id, typed } = page('<input id="name"><textarea id="note"></textarea>')
  inspect.type(id('#name'), 'Ada', true)
  inspect.type(id('#note'), 'hi', false)
  assert.deepEqual(typed, ['Ada', 'hi'])
})

test('given a wrapper, the text goes to the first field inside that takes it, not to a hidden input before it', () => {
  const { window, inspect, id, typed } = page('<label id="wrap"><input type="hidden" value="token"><input type="checkbox"><input id="name"></label>')
  inspect.type(id('#wrap'), 'Ada', true)
  assert.deepEqual(typed, ['Ada'])
  assert.equal(window.document.activeElement?.id, 'name')
})

test('an Agent\'s typing carries its token while the text goes in, and nothing after', () => {
  const { inspect, id, typed, tokens } = page('<input id="name">')
  inspect.serve('type', [id('#name'), 'ls', true, 'tok-1'])
  inspect.serve('type', [id('#name'), 'pwd', false])
  assert.deepEqual(typed, ['ls', 'pwd'])
  assert.deepEqual(tokens, ['tok-1', null])
  assert.equal(agentToken(), null)
})

test('an Agent\'s keys go to the page with its token, and a malformed chord list is refused', () => {
  const { inspect, pressed } = page('<input id="name">')
  assert.equal(inspect.serve('keys', [[[17, 65], [13]], 'tok-2']), true)
  assert.equal(inspect.serve('keys', [[[13]], '']), true)
  assert.deepEqual(pressed, [[[[17, 65], [13]], 'tok-2'], [[[13]], null]])
  assert.throws(() => inspect.serve('keys', [[['Enter']], 'tok-3']), /keys: a list of chords of key codes/)
})
