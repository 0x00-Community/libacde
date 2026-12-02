import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindNatives } from '../../page/src/sys/natives.ts'
import { Lending } from '../src/app/lending.ts'
import type { ManagerLink } from '../src/manager/manager.ts'

const adopted: { app: string; lent: unknown[]; fds: string[] }[] = []
bindNatives({
  host: {},
  sys: {
    adoptLent: (app: string, lent: { name: string; kind: string }[], fds: string[]) => {
      adopted.push({ app, lent, fds })
      return { folders: [], files: lent.filter((l) => l.kind !== 'directory').map((l) => l.name) }
    },
  },
} as never)

function manager(answers: Record<string, (args: unknown) => unknown>): { link: ManagerLink; calls: unknown[] } {
  const calls: unknown[] = []
  const link = {
    welcome: {},
    call: async (service: string, method: string, args: readonly unknown[] = []) => {
      calls.push([service, method, ...args])
      const answer = answers[method]
      if (!answer) throw Object.assign(new Error(`no ${method}`), { status: 501 })
      return answer(args[0])
    },
    onEvents: () => {},
    pump: () => [],
  } as unknown as ManagerLink
  return { link, calls }
}

test('in a session an opened file asks the manager for write access, and a save goes through a draft the manager puts in place', async () => {
  adopted.length = 0
  const file = { name: 'file', label: 'a.psd', kind: 'file', writable: true, fd: 0 }
  const { link, calls } = manager({
    permit: () => ({ ...file, granted: true, fds: ['fd:1'] }),
    draft: () => ({ ...file, kind: 'draft', fds: ['fd:2'] }),
    replace: () => ({ ...file, kind: 'reopened', fds: ['fd:3'] }),
    pick: () => ({ files: [file], fds: ['fd:4'] }),
  })
  const lending = new Lending({ manager: link, app: () => 'ps', post: () => {} })
  assert.equal(await lending.permit('t', 'm', 'file'), true)
  assert.deepEqual(await lending.stage('file'), { done: true })
  assert.deepEqual(await lending.replace('file', true), { done: true })
  await lending.saveFile('Save', 'b.psd', [], 'lent-file:file')
  await lending.openFiles('Open', false, [], 'documents')
  assert.deepEqual(calls, [
    ['fs', 'permit', { name: 'file' }],
    ['fs', 'draft', { name: 'file' }],
    ['fs', 'replace', { name: 'file', discard: false }],
    ['fs', 'pick', { kind: 'save', title: 'Save', name: 'b.psd', filters: [], startIn: 'lent-file:file' }],
    ['fs', 'pick', { kind: 'open', title: 'Open', multiple: false, filters: [] }],
  ])
  assert.deepEqual(adopted.slice(0, 3).map((a) => [(a.lent[0] as { kind: string }).kind, a.fds]), [['file', ['fd:1']], ['draft', ['fd:2']], ['reopened', ['fd:3']]])
})

test('a refused write, a moved file and a file the manager cannot replace come back as codes the page maps to DOM errors', async () => {
  const { link } = manager({
    permit: () => ({ granted: false }),
    draft: () => {
      throw Object.assign(new Error('a.psd was moved or deleted after it was opened; nothing was written'), { status: 404 })
    },
    replace: () => {
      throw Object.assign(new Error('a.psd was replaced by another file'), { status: 409 })
    },
  })
  const lending = new Lending({ manager: link, app: () => 'ps', post: () => {} })
  assert.equal(await lending.permit('t', 'm', 'file'), false)
  assert.equal((await lending.stage('file')).code, 'ENOENT')
  assert.equal((await lending.replace('file', true)).code, 'ECONFLICT')
  const host = new Lending({ manager: null, app: () => 'ps', post: () => {} })
  assert.deepEqual(await host.stage('file'), { done: false })
})
