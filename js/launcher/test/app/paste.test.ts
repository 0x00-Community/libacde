import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { WireMenu } from '../../../page/src/contract.ts'
import { pastesFromMenu } from '../../src/app/paste.ts'

const menus: WireMenu[] = [{
  id: 'edit',
  label: 'Edit',
  items: [
    { id: 'paste', label: 'Paste', shortcut: 'mod+V', action: true },
    { id: 'plain', label: 'Paste as text', shortcut: 'shift+mod+V', action: true },
    { id: 'insert', label: 'Paste', shortcut: 'shift+Insert', action: true },
    { id: 'save', label: 'Paste', action: true },
    { type: 'separator' },
    { id: 'copy', label: 'Copy', shortcut: 'mod+C', action: true },
  ],
}]

test('only the item bound to the platform paste chord pastes', () => {
  for (const mac of [true, false]) {
    assert.equal(pastesFromMenu(menus, 'edit', 'paste', mac), true)
    assert.equal(pastesFromMenu(menus, 'edit', 'save', mac), false, 'a label is not a paste')
    assert.equal(pastesFromMenu(menus, 'edit', 'copy', mac), false)
    assert.equal(pastesFromMenu(menus, 'edit', 'plain', mac), false)
    assert.equal(pastesFromMenu(menus, 'other', 'paste', mac), false)
  }
  assert.equal(pastesFromMenu(menus, 'edit', 'insert', false), true)
  assert.equal(pastesFromMenu(menus, 'edit', 'insert', true), false)
  assert.equal(pastesFromMenu([{ id: 'e', label: 'E', items: [{ id: 'p', label: 'P', shortcut: 'ctrl+V', action: true }] }], 'e', 'p', true), false)
  assert.equal(pastesFromMenu([{ id: 'e', label: 'E', items: [{ id: 'p', label: 'P', shortcut: 'cmd+V', action: true }] }], 'e', 'p', true), true)
})
