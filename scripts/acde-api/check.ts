import assert from 'node:assert/strict'
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { basename, join, resolve } from 'node:path'
import { API, LEVEL_FILES, NAME, ROOT, VENDOR, levels, pack, tarballName, tracked, workspaceVersion, type Packed } from './pack.ts'

type Resolution = 'bundler' | 'nodenext' | 'node10'

interface Expected {
  readonly code: number
  readonly text: string
}

interface Install {
  readonly name: string
  readonly esm: boolean
  readonly deps: (version: string) => Record<string, string>
  readonly resolutions: readonly Resolution[]
  readonly programs: readonly string[]
}

interface Diagnostic {
  readonly file: string
  readonly line: number
  readonly code: number
  readonly message: string
}

const artifacts = process.argv[2]
assert.ok(artifacts, 'Run this check through scripts/acde-api/check.sh')
const run = resolve(artifacts)
const SAMPLE = join(import.meta.dir, 'sample')
const TSC = (() => {
  try {
    return join(Bun.resolveSync('typescript/package.json', join(ROOT, 'js')), '..', 'bin', 'tsc')
  } catch {
    throw new Error('no TypeScript in js/node_modules: run bun install in js/ first')
  }
})()

const MODULE: Record<Resolution, string> = { bundler: 'ESNext', nodenext: 'NodeNext', node10: 'CommonJS' }

const MISUSE: readonly Expected[] = [
  { code: 2614, text: "from 'acde:windows'" },
  { code: 2322, text: "AppManifest['label'] = 42" },
  { code: 2554, text: "fs.readText('home')" },
]

const ALIASED = ['app', 'shell', 'everything', 'misuse']

const INSTALLS: readonly Install[] = [
  {
    name: 'alias-esm',
    esm: true,
    deps: (version) => ({ '@acde/api': `npm:${NAME}@^${version}` }),
    resolutions: ['bundler', 'nodenext'],
    programs: ALIASED,
  },
  {
    name: 'alias-cjs',
    esm: false,
    deps: (version) => ({ '@acde/api': `npm:${NAME}@^${version}` }),
    resolutions: ['nodenext', 'node10'],
    programs: ALIASED,
  },
  {
    name: 'direct-esm',
    esm: true,
    deps: (version) => ({ [NAME]: `^${version}` }),
    resolutions: ['bundler', 'nodenext'],
    programs: ['direct'],
  },
]

function expectedEntries(): string[] {
  const vendor = tracked(join(API, VENDOR))
    .filter((path) => path.endsWith('.ts') && !path.endsWith('.d.ts'))
    .map((path) => `${VENDOR}/${path.replace(/\.ts$/, '.d.ts')}`)
  const src = tracked(join(API, 'src')).map((path) => `src/${path}`)
  return ['package.json', 'README.md', 'LICENSE', ...LEVEL_FILES, ...src, ...vendor].map((path) => `package/${path}`).sort()
}

function checkPackage(packed: Packed): void {
  assert.deepEqual(packed.entries, expectedEntries(), 'the tarball holds exactly the declarations, levels, README, LICENSE')
  const inside = JSON.parse(Bun.spawnSync(['tar', '-xzOf', packed.file, 'package/package.json']).stdout.toString()) as Record<
    string,
    unknown
  >
  assert.deepEqual(inside, packed.manifest)
  assert.equal(inside['name'], NAME)
  assert.equal(inside['version'], workspaceVersion())
  assert.equal(inside['private'], undefined, 'the published manifest is not private')
  assert.equal(inside['type'], undefined, 'declarations are not ESM-only, so extensionless paths resolve under node16')
  assert.deepEqual(inside['acde'], levels())
  const readme = Bun.spawnSync(['tar', '-xzOf', packed.file, 'package/README.md']).stdout.toString()
  const major = String(inside['version']).split('.')[0]
  assert.ok(readme.includes(`"@acde/api": "npm:${NAME}@^${major}"`), `README.md shows the alias with the range ^${major}`)
  for (const [index, file] of LEVEL_FILES.entries()) {
    const text = Bun.spawnSync(['tar', '-xzOf', packed.file, `package/${file}`]).stdout.toString().trim()
    assert.equal(Number(text), Object.values(levels())[index], `package/${file}`)
  }
  const exports = inside['exports'] as Record<string, string | { types: string }>
  const subpaths = (inside['typesVersions'] as Record<string, Record<string, string[]>>)['*']!
  for (const [key, target] of Object.entries(exports)) {
    const path = typeof target === 'string' ? target : target.types
    assert.ok(packed.entries.includes(`package/${path.replace(/^\.\//, '')}`), `exports ${key} -> ${path} is in the tarball`)
    if (key !== '.' && typeof target !== 'string') assert.deepEqual(subpaths[key.slice(2)], [target.types], `typesVersions ${key}`)
  }
}

function registry(packed: Packed): { url: string; stray: string[]; stop: () => void } {
  const tarball = `/${NAME}/-/${basename(packed.file)}`
  const stray: string[] = []
  const server = Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    fetch(request) {
      const path = decodeURIComponent(new URL(request.url).pathname)
      if (path === `/${NAME}`) {
        const dist = { tarball: `${url}${tarball.slice(1)}`, integrity: packed.integrity, shasum: packed.shasum }
        const version = { ...packed.manifest, _id: `${NAME}@${packed.version}`, dist }
        return Response.json({ name: NAME, 'dist-tags': { latest: packed.version }, versions: { [packed.version]: version } })
      }
      if (path === tarball) return new Response(Bun.file(packed.file))
      stray.push(path)
      return new Response('not here', { status: 404 })
    },
  })
  const url = `http://127.0.0.1:${server.port}/`
  return { url, stray, stop: () => server.stop(true) }
}

async function install(at: string, spec: Install, version: string, url: string, cache: string): Promise<void> {
  mkdirSync(join(at, 'src'), { recursive: true })
  const kind = spec.esm ? { type: 'module' } : {}
  const pkg = { name: `acde-api-check-${spec.name}`, private: true, ...kind, devDependencies: spec.deps(version) }
  writeFileSync(join(at, 'package.json'), `${JSON.stringify(pkg, null, 2)}\n`)
  writeFileSync(join(at, 'bunfig.toml'), `[install]\nregistry = "${url}"\n\n[install.scopes]\n"@dopame" = "${url}"\n`)
  for (const program of spec.programs) copyFileSync(join(SAMPLE, `${program}.ts`), join(at, 'src', `${program}.ts`))
  const child = Bun.spawn([process.execPath, 'install'], {
    cwd: at,
    env: { ...process.env, BUN_INSTALL_CACHE_DIR: cache },
    stdout: 'pipe',
    stderr: 'pipe',
  })
  const [code, out, err] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()])
  assert.equal(code, 0, `bun install in ${spec.name}: ${out}${err}`)
}

function checkInstalled(at: string, spec: Install, packed: Packed): void {
  const key = Object.keys(spec.deps(packed.version))[0]!
  const installed = JSON.parse(readFileSync(join(at, 'node_modules', key, 'package.json'), 'utf8')) as Record<string, unknown>
  assert.equal(installed['name'], NAME, `node_modules/${key} is ${NAME}`)
  assert.equal(installed['version'], packed.version, `node_modules/${key} is ${packed.version}`)
  assert.ok(readFileSync(join(at, 'bun.lock'), 'utf8').includes(packed.integrity), `${spec.name}: bun.lock pins the packed tarball's integrity`)
}

async function typecheck(at: string, program: string, resolution: Resolution): Promise<Diagnostic[]> {
  const config = `tsconfig.${program}.${resolution}.json`
  const options = {
    target: 'ES2022',
    module: MODULE[resolution],
    moduleResolution: resolution,
    lib: ['ES2023', 'DOM', 'DOM.Iterable'],
    types: [],
    strict: true,
    noEmit: true,
    skipLibCheck: false,
  }
  writeFileSync(join(at, config), `${JSON.stringify({ compilerOptions: options, files: [`src/${program}.ts`] }, null, 2)}\n`)
  const child = Bun.spawn([process.execPath, TSC, '-p', config, '--pretty', 'false'], { cwd: at, stdout: 'pipe', stderr: 'pipe' })
  const [, out, err] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()])
  const diagnostics: Diagnostic[] = []
  for (const line of `${out}${err}`.split('\n')) {
    const found = /^(.+?)\((\d+),\d+\): error TS(\d+): (.*)$/.exec(line)
    if (found) diagnostics.push({ file: found[1]!, line: Number(found[2]), code: Number(found[3]), message: found[4]! })
    else if (line.trim()) diagnostics.push({ file: config, line: 0, code: 0, message: line })
  }
  return diagnostics
}

function expectedMisuse(at: string): Diagnostic[] {
  const lines = readFileSync(join(at, 'src', 'misuse.ts'), 'utf8').split('\n')
  return MISUSE.map(({ code, text }) => {
    const line = lines.findIndex((source) => source.includes(text)) + 1
    assert.ok(line > 0, `sample/misuse.ts has no line with ${text}`)
    return { file: 'src/misuse.ts', line, code, message: '' }
  })
}

const shown = (list: readonly Diagnostic[]) => list.map((d) => `${d.file}:${d.line} TS${d.code} ${d.message}`).join('\n') || 'none'

const first = await pack(join(run, 'pack-1'))
const umask = process.umask(process.umask() === 0o077 ? 0o022 : 0o077)
const second = await pack(join(run, 'pack-2')).finally(() => process.umask(umask))
assert.equal(basename(first.file), tarballName(first.version))
assert.ok(readFileSync(first.file).equals(readFileSync(second.file)), 'two packs from fresh stages under two umasks are byte for byte the same')
console.log(`packed ${NAME} ${first.version} twice under two umasks, same bytes: ${first.integrity}`)
checkPackage(first)
console.log(`tarball: ${first.entries.length} files, manifest and contract level ${first.levels.apiLevel} (min ${first.levels.minApiLevel}) as expected`)

const server = registry(first)
let failures = 0
try {
  const cache = join(run, 'bun-cache')
  for (const spec of INSTALLS) {
    const at = join(run, 'projects', spec.name)
    await install(at, spec, first.version, server.url, cache)
    checkInstalled(at, spec, first)
    for (const program of spec.programs) {
      for (const resolution of spec.resolutions) {
        const got = await typecheck(at, program, resolution)
        const want = program === 'misuse' ? expectedMisuse(at) : []
        const same = got.length === want.length && want.every((w) => got.some((g) => g.file === w.file && g.line === w.line && g.code === w.code))
        const cell = `${spec.name} ${program} moduleResolution=${resolution}`
        if (same) {
          console.log(`ok   ${cell}: ${want.length === 0 ? 'no errors' : `fails as it should (${want.map((w) => `TS${w.code}`).join(', ')})`}`)
        } else {
          failures++
          console.log(`FAIL ${cell}\n  expected:\n${shown(want)}\n  got:\n${shown(got)}`)
        }
      }
    }
  }
  assert.deepEqual(server.stray, [], 'the scratch installs asked the registry for nothing but the SDK')
} finally {
  server.stop()
}
if (failures > 0) {
  console.log(`acde-api check: ${failures} cell(s) failed; projects are in ${join(run, 'projects')}`)
  process.exit(1)
}
console.log(`acde-api check passed; tarball ${first.file}`)
