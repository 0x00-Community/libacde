import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import type { ManagerEvent } from '../../src/manager/manager.ts'
import { HostOperations, resultOf, type ActionPage, type ActionUpdate } from '../../src/local/dev/operate.ts'

function host(declared = true) {
  const pushed: ManagerEvent[] = []
  const told: ActionUpdate[] = []
  const page: ActionPage = { push: (event) => void pushed.push(event) }
  const started: string[] = []
  const operations = new HostOperations({
    declares: () => declared,
    page: (app) => {
      started.push(app)
      return page
    },
  }, 20)
  const request = (given: Readonly<Record<string, unknown>>) => operations.request(given, (update) => void told.push(update))
  return { operations, request, page, pushed, told, started }
}

const ASK = { app: 'notes', action: 'export', args: { format: 'md' }, call: 'c1' }

describe('actions on a host', () => {
  test('the page gets operate with a host caller; pending and progress are updates of the request; the result is not approved', async () => {
    const { operations, request, page, pushed, told, started } = host()
    const answer = request(ASK)
    assert.deepEqual(started, ['notes'])
    assert.deepEqual(pushed, [{ type: 'operate', id: 'op-1', name: 'export', args: { format: 'md' }, caller: { id: 'acdev', session: 'host', run: 'c1' } }])
    operations.event(page, { type: 'pending', id: 'op-1' })
    operations.event(page, { type: 'progress', id: 'op-1', done: 0.5, text: 'half' })
    operations.event(page, { type: 'result', id: 'op-1', result: { ok: true, output: { path: '/x.md' } } })
    assert.deepEqual(await answer, { ok: true, output: { path: '/x.md' }, approved: false })
    assert.deepEqual(told, [{ kind: 'pending' }, { kind: 'progress', done: 0.5, text: 'half' }])
  })

  test('no pending in time answers no_handler and cancels the call on the page', async () => {
    const { request, pushed } = host()
    const answer = (await request(ASK)) as { error?: { code: string } }
    assert.equal(answer.error?.code, 'no_handler')
    assert.deepEqual(pushed.at(-1), { type: 'cancel', id: 'op-1' })
  })

  test('cancel by the caller tag ends the call and tells the page', async () => {
    const { operations, request, page, pushed } = host()
    const answer = request(ASK)
    operations.event(page, { type: 'pending', id: 'op-1' })
    assert.deepEqual(await request({ cancel: 'c1' }), { cancelled: true })
    assert.deepEqual(await answer, { error: { code: 'cancelled', message: 'the caller cancelled it' }, approved: false })
    assert.deepEqual(pushed.at(-1), { type: 'cancel', id: 'op-1' })
    assert.deepEqual(await request({ cancel: 'c1' }), { cancelled: false })
  })

  test('an undeclared action, another page, a closed page and bad requests', async () => {
    assert.deepEqual(await host(false).request(ASK), { error: { code: 'no_action', message: 'notes declares no action export' }, approved: false })
    const { operations, request, page } = host()
    const answer = request(ASK)
    operations.event({ push: () => undefined }, { type: 'result', id: 'op-1', result: { ok: true } })
    operations.gone(page)
    assert.equal(((await answer) as { error?: { code: string } }).error?.code, 'failed')
    await assert.rejects(Promise.resolve().then(() => request({ app: 'notes', action: 'export' })), /action takes/)
    await assert.rejects(Promise.resolve().then(() => request({ ...ASK, args: [1] })), /args is an object/)
  })

  test('a result is checked: ok with output, an error, or bad_result', () => {
    assert.deepEqual(resultOf({ ok: true }), { ok: true })
    assert.deepEqual(resultOf({ error: { code: 'x', message: 'y' } }), { error: { code: 'x', message: 'y' } })
    assert.equal((resultOf({ ok: 'yes' }) as { error: { code: string } }).error.code, 'bad_result')
  })
})
