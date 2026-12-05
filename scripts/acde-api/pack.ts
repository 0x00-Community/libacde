import { createHash } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'

export const ROOT = resolve(import.meta.dir, '../..')
export const API = join(ROOT, 'acde-api')
export const NAME = '@dopame/acde-api'
export const VENDOR = 'vendor'
export const LEVEL_FILES = ['api-level', 'min-api-level'] as const

export interface Levels {
  readonly apiLevel: number
  readonly minApiLevel: number
}

export interface Packed {
  readonly file: string
  readonly version: string
  readonly levels: Levels
  readonly integrity: string
  readonly shasum: string
  readonly entries: readonly string[]
  readonly manifest: Readonly<Record<string, unknown>>
}

interface Source {
  readonly name: string
  readonly version: string
  readonly description: string
  readonly license: string
  readonly repository: unknown
  readonly sideEffects: boolean
  readonly types: string
  readonly exports: Readonly<Record<string, string | { readonly types: string }>>
}

function fail(message: string): never {
  throw new Error(`acde-api pack: ${message}`)
}

export function tracked(dir: string): string[] {
  const run = Bun.spawnSync(['git', '-C', ROOT, 'ls-files', '-z', '--', relative(ROOT, dir)], { stdout: 'pipe', stderr: 'pipe' })
  if (run.exitCode !== 0) fail(`git ls-files ${dir}: ${run.stderr.toString().trim()}`)
  return run.stdout.toString().split('\0').filter(Boolean).map((path) => relative(relative(ROOT, dir), path)).sort()
}

export function workspaceVersion(): string {
  const text = readFileSync(join(ROOT, 'Cargo.toml'), 'utf8')
  const found = /^\[workspace\.package\]\n(?:[^[\n][^\n]*\n)*?version = "([^"]+)"$/m.exec(text)
  if (!found) fail('no [workspace.package] version in Cargo.toml')
  return found[1]!
}

export function levels(): Levels {
  const [apiLevel, minApiLevel] = LEVEL_FILES.map((file) => {
    const value = Number(readFileSync(join(API, file), 'utf8').trim())
    if (!Number.isInteger(value) || value < 1) fail(`acde-api/${file} holds no positive contract level`)
    return value
  }) as [number, number]
  if (minApiLevel > apiLevel) fail(`acde-api/min-api-level (${minApiLevel}) is above acde-api/api-level (${apiLevel})`)
  return { apiLevel, minApiLevel }
}

function source(): Source {
  const pkg = JSON.parse(readFileSync(join(API, 'package.json'), 'utf8')) as Source
  if (pkg.name !== '@acde/api') fail(`acde-api/package.json is ${pkg.name}, not @acde/api`)
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(pkg.version)) fail(`acde-api/package.json version ${pkg.version}: x.y.z`)
  const cargo = workspaceVersion()
  if (pkg.version !== cargo) fail(`acde-api/package.json is ${pkg.version} but Cargo.toml is ${cargo}: a release sets both`)
  return pkg
}

function typesVersions(exports: Source['exports']): Record<string, Record<string, string[]>> {
  const paths: Record<string, string[]> = {}
  for (const [key, target] of Object.entries(exports)) {
    if (key === '.' || typeof target === 'string') continue
    paths[key.replace(/^\.\//, '')] = [target.types]
  }
  return { '*': paths }
}

export function manifest(pkg: Source, found: Levels): Record<string, unknown> {
  return {
    name: NAME,
    version: pkg.version,
    description: pkg.description,
    license: pkg.license,
    repository: pkg.repository,
    sideEffects: pkg.sideEffects,
    types: pkg.types,
    typesVersions: typesVersions(pkg.exports),
    exports: pkg.exports,
    files: ['src', VENDOR, ...LEVEL_FILES],
    acde: found,
    publishConfig: { access: 'public' },
  }
}

async function declarations(stage: string): Promise<void> {
  const from = join(API, VENDOR)
  const sources = tracked(from).filter((path) => path.endsWith('.ts') && !path.endsWith('.d.ts')).map((path) => join(from, path))
  if (sources.length === 0) return
  const typescript = Bun.resolveSync('typescript', join(ROOT, 'js'))
  const ts = ((await import(typescript)) as { default: typeof import('typescript') }).default
  const program = ts.createProgram(sources, {
    declaration: true,
    emitDeclarationOnly: true,
    rootDir: from,
    outDir: join(stage, VENDOR),
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    lib: ['lib.es2023.d.ts', 'lib.dom.d.ts'],
    types: [],
    strict: true,
    newLine: ts.NewLineKind.LineFeed,
  })
  const emitted = program.emit()
  const problems = [...ts.getPreEmitDiagnostics(program), ...emitted.diagnostics]
  if (emitted.emitSkipped || problems.length > 0) {
    const host = { getCanonicalFileName: (name: string) => name, getCurrentDirectory: () => ROOT, getNewLine: () => '\n' }
    fail(`declarations for ${VENDOR}/ failed:\n${ts.formatDiagnostics(problems, host)}`)
  }
}

function stageFiles(stage: string, pkg: Source, found: Levels): void {
  for (const path of tracked(join(API, 'src'))) {
    if (!path.endsWith('.d.ts')) fail(`acde-api/src/${path} is not a declaration file; the SDK has declarations only`)
    const to = join(stage, 'src', path)
    mkdirSync(dirname(to), { recursive: true })
    copyFileSync(join(API, 'src', path), to)
  }
  for (const file of [...LEVEL_FILES, 'README.md']) copyFileSync(join(API, file), join(stage, file))
  copyFileSync(join(ROOT, 'LICENSE'), join(stage, 'LICENSE'))
  writeFileSync(join(stage, 'package.json'), `${JSON.stringify(manifest(pkg, found), null, 2)}\n`)
}

function modes(dir: string): void {
  chmodSync(dir, 0o755)
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) modes(path)
    else chmodSync(path, 0o644)
  }
}

export function tarballName(version: string): string {
  return `${NAME.slice(1).replace('/', '-')}-${version}.tgz`
}

export function entries(file: string): string[] {
  const run = Bun.spawnSync(['tar', '-tzf', file], { stdout: 'pipe', stderr: 'pipe' })
  if (run.exitCode !== 0) fail(`tar -tzf ${file}: ${run.stderr.toString().trim()}`)
  return run.stdout.toString().split('\n').filter((line) => line && !line.endsWith('/')).sort()
}

export async function pack(out: string): Promise<Packed> {
  const pkg = source()
  const found = levels()
  const stage = mkdtempSync(join(tmpdir(), 'acde-api-pack-'))
  try {
    stageFiles(stage, pkg, found)
    await declarations(stage)
    modes(stage)
    mkdirSync(out, { recursive: true })
    const name = tarballName(pkg.version)
    const file = join(out, name)
    rmSync(file, { force: true })
    const run = Bun.spawnSync(
      [process.execPath, 'pm', 'pack', '--ignore-scripts', '--quiet', '--filename', file],
      { cwd: stage, stdout: 'pipe', stderr: 'pipe' },
    )
    if (run.exitCode !== 0 || !existsSync(file)) fail(`bun pm pack: ${run.stderr.toString().trim() || `exit ${run.exitCode}`}`)
    const bytes = readFileSync(file)
    return {
      file,
      version: pkg.version,
      levels: found,
      integrity: `sha512-${createHash('sha512').update(bytes).digest('base64')}`,
      shasum: createHash('sha1').update(bytes).digest('hex'),
      entries: entries(file),
      manifest: manifest(pkg, found),
    }
  } finally {
    rmSync(stage, { recursive: true, force: true })
  }
}

if (import.meta.main) {
  const out = process.argv[2]
  if (!out || process.argv.length > 3) {
    console.error('usage: bun scripts/acde-api/pack.ts OUT_DIR')
    process.exit(2)
  }
  try {
    const packed = await pack(resolve(out))
    console.log(`${NAME} ${packed.version} (contract level ${packed.levels.apiLevel}, min level ${packed.levels.minApiLevel})`)
    console.log(packed.file)
    console.log(`integrity ${packed.integrity}`)
    console.log(`shasum ${packed.shasum}`)
    for (const entry of packed.entries) console.log(`  ${entry}`)
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error))
    process.exit(1)
  }
}
