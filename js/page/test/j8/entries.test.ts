import assert from 'node:assert/strict'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, test } from 'node:test'
import { build } from 'esbuild'

const ROOT = fileURLToPath(new URL('../../..', import.meta.url))

async function inputs(entry: string): Promise<string[]> {
  const result = await build({
    entryPoints: [join(ROOT, entry)],
    absWorkingDir: ROOT,
    bundle: true,
    write: false,
    metafile: true,
    format: 'esm',
    platform: 'browser',
    conditions: ['source'],
    define: { ACDEV_API_LEVEL: '1', ACDEV_MIN_API_LEVEL: '1', ACDEV_RUNTIME_VERSION: '"0.0.0-test"' },
    logLevel: 'silent',
  })
  return Object.keys(result.metafile.inputs)
}

describe('page-side bundles', () => {
  for (const entry of ['page/src/j8/index.ts', 'page/src/j8/webworker.ts', 'page/src/j8/application-backend.ts']) {
    test(`${entry} takes nothing from the launcher`, async () => {
      const found = await inputs(entry)
      assert.ok(found.some((path) => path.startsWith('page/src/')), 'the bundle was built from page sources')
      assert.deepEqual(found.filter((path) => path.startsWith('launcher/')), [])
    })
  }

  test('the launcher bundle still has the launcher-only system shims', async () => {
    const found = await inputs('launcher/src/j8.ts')
    for (const shim of ['launcher/src/sys/fs.ts', 'launcher/src/sys/process.ts']) assert.ok(found.includes(shim), shim)
  })
})
