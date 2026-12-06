import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from '../../dom/test/harness.ts'
import { PageCalls, type FolderPicker } from '../src/pagecalls.ts'
import type { Rpc } from '../src/rpc.ts'

function picker(same: (a: string, b: string, kind: string) => boolean, asked: string[]): FolderPicker {
  const none = async () => {
    throw new Error('not used')
  }
  return {
    entries: none,
    entry: none,
    remove: none,
    read: none,
    write: none,
    same: async (a, b, kind) => (asked.push(`${a} ${b} ${kind}`), same(a, b, kind)),
  }
}

test('isSameEntry asks the native picker only about entries lent to this page', async () => {
  using web = await page()
  const asked: string[] = []
  const rpc = { call: async () => null } as unknown as Rpc
  const setup = { picker: picker((a, b) => a !== 'lent-file:file-3' && b !== 'lent-file:file-3', asked), label: null, language: () => 'en', privateDirectory: null, notify: false }
  const calls = new PageCalls(web.internals, rpc, 'editor', setup)
  const context = web.context as Record<string, unknown>
  context['opened'] = calls.lent({ name: 'file', label: 'poster.psd', writable: false, kind: 'file' })
  context['target'] = calls.lent({ name: 'file-2', label: 'poster.psd', writable: true, kind: 'file' })
  context['other'] = calls.lent({ name: 'file-3', label: 'other.psd', writable: true, kind: 'file' })
  context['folder'] = calls.lent({ name: 'work', label: 'work', writable: false, kind: 'directory' })
  context['folder2'] = calls.lent({ name: 'work-2', label: 'work', writable: false, kind: 'directory' })
  context['stray'] = web.internals.handles.of({ name: 'poster.psd', path: 'lent-file:file-9' }, 'file', 'read')
  web.run(`globalThis.out = []; (async () => {
    out.push(await opened.isSameEntry(target), await opened.isSameEntry(other), await folder.isSameEntry(folder2))
    out.push(await opened.isSameEntry(stray), await stray.isSameEntry(opened), await opened.isSameEntry(folder))
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(10)
  assert.deepEqual(web.json('out'), [true, false, true, false, false, false])
  assert.deepEqual(asked, ['lent-file:file lent-file:file-2 file', 'lent-file:file lent-file:file-3 file', 'lent:work lent:work-2 directory'])
})
