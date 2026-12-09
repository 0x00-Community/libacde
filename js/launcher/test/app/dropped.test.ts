import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Lending } from '../../src/app/lending.ts'
import type { ManagerLink } from '../../src/manager/manager.ts'
import { PageCalls } from '../../src/app/page.ts'
import { route } from '../../src/app/calls.ts'

function session(delivered: (string | null)[]) {
  const asked: unknown[] = []
  const manager = {
    welcome: {},
    call: async (service: string, method: string, args: readonly unknown[] = []) => {
      asked.push([service, method, ...args])
      return { files: [], fds: [] }
    },
    onEvents: () => {},
    pump: () => [],
  } as unknown as ManagerLink
  const lending = new Lending({ manager, app: () => 'app', post: () => {}, drop: () => delivered.shift() ?? null })
  const pages = new PageCalls({
    label: 'App',
    title: () => 'App',
    language: () => undefined,
    openFiles: async () => null,
    saveFile: async () => null,
    folder: async () => null,
    choose: async () => null,
    unlend: async () => {},
    dropped: (...given: unknown[]) => (lending.dropped as (...a: unknown[]) => ReturnType<Lending['dropped']>)(...given),
  })
  return { asked, drop: (uris: string) => pages.call('dropped', [{ uris }]) }
}

test('a page names no files to the session manager when nothing was dropped on its window', async () => {
  const { asked, drop } = session([])
  assert.equal(await drop('file:///Users/someone/.ssh/id_ed25519'), null)
  assert.deepEqual(asked, [])
})

test('the manager gets the URIs of the drop the host delivered, once, whatever the page sends', async () => {
  const { asked, drop } = session(['file:///tmp/j8probe/dropped.txt'])
  await drop('file:///Users/someone/.ssh/id_ed25519')
  assert.deepEqual(asked, [['fs', 'dropped', { uris: 'file:///tmp/j8probe/dropped.txt' }]])
  await drop('file:///Users/someone/.ssh/id_ed25519')
  assert.deepEqual(asked.length, 1, 'a drop is taken once')
})

test('a page cannot ask the session manager itself for the files the launcher asks for', () => {
  const managed = { window: 1, desktop: false, managed: true }
  for (const method of ['dropped', 'pick', 'choose']) {
    assert.equal(route('fs', method, [{ uris: 'file:///Users/someone/.ssh/id_ed25519' }], managed), 'wrapped')
    assert.equal(route('fs', method, [], { ...managed, desktop: true }), 'wrapped')
  }
  assert.equal(route('fs', 'unlend', [{ name: 'a' }], managed), 'manager')
  assert.equal(route('page', 'dropped', [], managed), 'page')
})
