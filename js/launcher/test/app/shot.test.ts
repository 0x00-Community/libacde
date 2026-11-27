import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, test } from 'node:test'
import { bindNatives } from '../../../page/src/sys/natives.ts'
import { shotData, wantsData } from '../../src/app/calls.ts'

bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: {
    platform: 'linux',
    argv: [],
    pid: 1,
    readFile: (path: string) => new Uint8Array(readFileSync(path)),
    exists: (path: string) => existsSync(path),
    mkdir: (path: string, recursive: boolean) => mkdirSync(path, { recursive }),
    chmod: () => {},
    remove: (path: string, recursive: boolean) => rmSync(path, { recursive, force: true }),
  },
} as never)

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47])

describe('windows.screenshot with data: true', () => {
  test('only an options object with data: true asks for the bytes', () => {
    assert.equal(wantsData({ data: true, max: 320 }), true)
    assert.equal(wantsData({ data: 1 }), false)
    assert.equal(wantsData({ path: '/tmp/a.png' }), false)
    assert.equal(wantsData(undefined), false)
    assert.equal(wantsData('/tmp/a.png'), false)
  })

  test('the picture is shot into a scratch file, read back and the file removed', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'acde-shot-'))
    const asked: Record<string, unknown>[] = []
    const shot = await shotData({ data: true, window: 'acompositor-4', max: 320 }, async (options) => {
      asked.push(options)
      writeFileSync(String(options['path']), PNG)
      return { width: 320, height: 200 }
    }, dir)
    assert.deepEqual(shot, { data: PNG, contentType: 'image/png', width: 320, height: 200 })
    assert.equal(asked.length, 1)
    const { path, ...rest } = asked[0]!
    assert.deepEqual(rest, { window: 'acompositor-4', max: 320 }, 'the other options go on unchanged, without data')
    assert.ok(String(path).startsWith(`${dir}/`) && String(path).endsWith('.png'))
    assert.deepEqual(readdirSync(dir), [], 'nothing is left on disk')
    rmSync(dir, { recursive: true, force: true })
  })

  test('a failed shot leaves nothing and passes its error on; a path is refused', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'acde-shot-'))
    const failing = shotData({ data: true }, async (options) => {
      writeFileSync(String(options['path']), PNG)
      throw Object.assign(new Error('no window'), { status: 404 })
    }, dir)
    await assert.rejects(failing, { message: 'no window', status: 404 })
    assert.deepEqual(readdirSync(dir), [])
    await assert.rejects(shotData({ data: true, path: '/tmp/a.png' }, async () => ({ width: 1, height: 1 }), dir), { status: 400 })
    rmSync(dir, { recursive: true, force: true })
  })
})
