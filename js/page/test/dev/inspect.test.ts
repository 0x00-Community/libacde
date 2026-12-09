import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Window } from 'happy-dom'
import type { DomNative, WebInternals } from '@acde/dom'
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
  const host = { zoom: 1, insertText: (text: string) => void typed.push(text) } as unknown as Host
  const inspect = new PageInspect(internals, {} as DomNative, host, () => [0, 0])
  const id = (selector: string) => idOf(window.document.querySelector(selector))
  const events: string[] = []
  for (const type of ['input', 'change']) {
    window.document.addEventListener(type, (event) => void events.push(`${event.type} ${(event.target as unknown as HTMLInputElement).id} ${event.bubbles}`))
  }
  return { window, inspect, id, typed, events }
}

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
