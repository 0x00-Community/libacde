import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { AppBackend, BackendPlace, SharedBackend } from '../src/backend/backend.ts'
import { bindNatives } from '../../page/src/sys/natives.ts'
import { endGroup } from '../../page/src/sys/process.ts'

bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined } } as never)

describe('the debugger of an app backend', () => {
  test('only a dev session that names a port asks for one: 0 is any free port, anything else is refused', () => {
    assert.equal(BackendPlace.inspector({}), null)
    assert.equal(BackendPlace.inspector({ ACDE_INSPECT_BACKEND: '9229' }), null)
    assert.equal(BackendPlace.inspector({ ACDE_DEV: '/tmp/dev.sock' }), null)
    assert.equal(BackendPlace.inspector({ ACDE_DEV: '/tmp/dev.sock', ACDE_INSPECT_BACKEND: '9229' }), 9229)
    assert.equal(BackendPlace.inspector({ ACDE_DEV: '/tmp/dev.sock', ACDE_INSPECT_BACKEND: '0' }), 0)
    for (const bad of ['', '70000', '-1', '127.0.0.1:9229', 'yes']) {
      assert.match(String(BackendPlace.inspector({ ACDE_DEV: '1', ACDE_INSPECT_BACKEND: bad })), /is not a port \(0 to 65535\); no debugger$/)
    }
  })

  test('the inspector flag goes right after bun or node, on the loopback address only', () => {
    const bun = ['/usr/bin/bun', '--preload', '/a/acde-listen.js', '/a/server.js']
    assert.deepEqual(BackendPlace.inspected(bun, null), bun)
    assert.deepEqual(BackendPlace.inspected(bun, 0), ['/usr/bin/bun', '--inspect=127.0.0.1:0', '--preload', '/a/acde-listen.js', '/a/server.js'])
    const node = ['/usr/bin/node', '--import', 'file:///a/acde-listen.js', '/a/server.js']
    assert.deepEqual(BackendPlace.inspected(node, 9229), ['/usr/bin/node', '--inspect=127.0.0.1:9229', '--import', 'file:///a/acde-listen.js', '/a/server.js'])
    assert.equal(BackendPlace.mode(BackendPlace.inspected(node, 9229)), 'channel')
  })
})

describe('the environment of an app backend', () => {
  test('only the ENV keys of the launcher, and none that is empty', () => {
    const launcher: Record<string, string> = { HOME: '/home/a', PATH: '/bin', LANG: '', SECRET: 'x', LD_PRELOAD: '/evil.so' }
    assert.deepEqual(BackendPlace.passed((key) => launcher[key]), { HOME: '/home/a', PATH: '/bin' })
  })

  test("on NixOS, nix-ld's libraries are the backend's LD_LIBRARY_PATH", () => {
    const launcher: Record<string, string> = { PATH: '/bin', NIX_LD_LIBRARY_PATH: '/run/current-system/sw/share/nix-ld/lib', LD_LIBRARY_PATH: '/other' }
    assert.deepEqual(BackendPlace.passed((key) => launcher[key]), { PATH: '/bin', LD_LIBRARY_PATH: '/run/current-system/sw/share/nix-ld/lib' })
    assert.deepEqual(BackendPlace.passed((key) => ({ PATH: '/bin', NIX_LD_LIBRARY_PATH: '' })[key]), { PATH: '/bin' })
  })
})

function group(survivesTerm: boolean): { signals: string[] } {
  const seen = { signals: [] as string[] }
  let members = 2
  const kill = (pid: number, signal: string) => {
    assert.equal(pid, -42, 'the whole group is signalled')
    if (signal === '0') return members > 0
    seen.signals.push(signal)
    if (signal === 'SIGKILL' || !survivesTerm) members = 0
    else members = 1
    return true
  }
  bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined, kill } } as never)
  return seen
}

test('ending a backend group: SIGTERM, then SIGKILL for whatever in it outlives the grace period', async () => {
  const stubborn = group(true)
  await endGroup(42, 100)
  assert.deepEqual(stubborn.signals, ['SIGTERM', 'SIGKILL'], 'a child that ignores SIGTERM is killed even after the backend is gone')

  const polite = group(false)
  await endGroup(42, 100)
  assert.deepEqual(polite.signals, ['SIGTERM'])
})

describe('the lifetime of an app backend', () => {
  const found = (id: string, lifetime?: 'window' | 'app') =>
    ({ dir: '/pkg', resources: [], app: { id, backend: { entry: `/app/${id}/backend/server.js`, port: 3000, ...(lifetime && { lifetime }) } } }) as never

  test('window (the default): each window has its own backend, started again when the page reloads', () => {
    const one = AppBackend.of(found('notes'))
    const two = AppBackend.of(found('notes', 'window'))
    assert.equal(one.keepsOnReload, false)
    assert.notEqual(one, two)
    assert.equal(SharedBackend.users('notes'), 0)
  })

  test('app: the windows of an app share one backend, kept over reloads, stopped with the last window', async () => {
    bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, getuid: () => 1000, remove: () => undefined, env: () => ({ XDG_RUNTIME_DIR: '/nonexistent-acde-test' }), stderr: () => undefined } } as never)
    const first = AppBackend.of(found('editor', 'app'))
    const second = AppBackend.of(found('editor', 'app'))
    assert.equal(first.keepsOnReload, true)
    assert.equal(SharedBackend.users('editor'), 2)
    await first.close()
    await first.close()
    assert.equal(SharedBackend.users('editor'), 1)
    await second.close()
    assert.equal(SharedBackend.users('editor'), 0)
    const again = AppBackend.of(found('editor', 'app'))
    assert.equal(SharedBackend.users('editor'), 1)
    await again.close()
  })
})
