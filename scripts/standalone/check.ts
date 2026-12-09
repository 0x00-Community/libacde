import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm } from 'node:fs/promises'
import { createConnection, type Socket } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const artifacts = process.argv[2]
assert.ok(artifacts, 'Run this check through scripts/standalone/check.sh')
const runtime = process.env['ACDEV_RUNTIME']
assert.ok(runtime, 'ACDEV_RUNTIME is the acdev runtime binary to check (acdev-next builds it with this library)')
const run = resolve(artifacts)
const pkg = join(run, 'fixture')
const leveled = join(run, 'fixture-level2')
const unversioned = join(run, 'fixture-unversioned')
const home = join(run, 'home')
const runtimeDir = await mkdtemp(join(tmpdir(), 'acde-check-'))
const windows = process.platform === 'win32'
const backend = join(pkg, 'backend')
const web = join(pkg, 'web')
const navWeb = join(pkg, 'nav')
const navBackend = join(pkg, 'nav-backend')

await Promise.all([web, join(backend, 'workers'), navWeb, navBackend, leveled, unversioned, home].map((path) => mkdir(path, { recursive: true })))
await Promise.all([
  Bun.write(join(pkg, 'package.json'), JSON.stringify({
    name: 'standalone-smoke',
    acde: {
      apiLevel: 1,
      apps: [
        {
          id: 'smoke-app', label: 'Smoke App', icon: 'editor',
          entry: '/smoke/app.html', backend: { entry: '/app/smoke-app/backend/server.mjs' },
        },
        {
          id: 'terminal-app', label: 'Terminal App', icon: 'term',
          entry: '/smoke/app.html', capabilities: { terminal: true },
        },
        {
          id: 'nav-app', label: 'Nav App', icon: 'app',
          entry: '/nav/index.html', backend: { entry: '/app/nav-app/backend/server.mjs' },
        },
      ],
      assets: { '/smoke/': ['web'], '/app/smoke-app/backend/': ['backend'], '/nav/': ['nav'], '/app/nav-app/backend/': ['nav-backend'] },
    },
  })),
  Bun.write(join(leveled, 'package.json'), JSON.stringify({
    name: 'standalone-level2',
    acde: {
      apiLevel: 2,
      apps: [{ id: 'level2-app', label: 'Level 2 App', icon: 'app', entry: '/level2/app.html' }],
      assets: { '/level2/': ['.'] },
    },
  })),
  Bun.write(join(leveled, 'app.html'), '<!doctype html><title>Level 2</title>'),
  Bun.write(join(unversioned, 'package.json'), JSON.stringify({
    name: 'standalone-unversioned',
    acde: { apps: [{ id: 'old-app', label: 'Old App', icon: 'app', entry: '/old/app.html' }], assets: { '/old/': ['.'] } },
  })),
  Bun.write(join(unversioned, 'app.html'), '<!doctype html><title>Old</title>'),
  Bun.write(join(web, 'app.html'), `<!doctype html><title>Starting</title>
<script type="module">
const answer = await fetch('/title')
document.title = await answer.text()
</script>`),
  Bun.write(join(backend, 'server.mjs'), `import { info, spawnWorker } from 'acde:backend'
const name = info.os === 'win32' ? 'wait.exe' : 'wait'
const child = spawnWorker(new URL('./workers/' + name, import.meta.url), [], { stdout: () => {} })
console.log('[smoke-app#backend] smoke child ' + child.pid)
export default {
  fetch: () => new Response('Smoke App'),
  async shutdown() {
    await child.closeStdin()
    await child.exited
    console.log('[smoke-app#backend] smoke backend closed')
  }
}
`),
  Bun.write(join(navWeb, 'index.html'), '<!doctype html><title>Nav</title><a id="other" href="/nav/other.html">other</a>'),
  Bun.write(join(navWeb, 'other.html'), '<!doctype html><title>Nav other</title><a id="back" href="/nav/index.html">back</a>'),
  Bun.write(join(navBackend, 'server.mjs'), `const boot = Date.now() + '-' + Math.random().toString(36).slice(2)
export default {
  fetch(request) {
    const { pathname } = new URL(request.url)
    if (pathname === '/api/login') return Response.json({ ok: true }, { headers: { 'set-cookie': 'sid=hello; Path=/; HttpOnly' } })
    if (pathname === '/api/hello') return Response.json({ boot, cookie: request.headers.get('cookie') ?? '' })
    return new Response('not found', { status: 404 })
  }
}
`),
  Bun.write(join(run, 'worker.rs'), 'fn main() { std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap(); }'),
])
const worker = Bun.spawnSync([process.env['RUSTC'] || 'rustc', join(run, 'worker.rs'), '-o', join(backend, 'workers', windows ? 'wait.exe' : 'wait')])
assert.equal(worker.exitCode, 0, worker.stderr.toString())


interface Web {
  readonly name: string
  readonly app: string | null
  readonly window: number
  readonly title: string | null
}

interface Window {
  readonly ref: string
  readonly id: number
  readonly app: string | null
  readonly mode: string
  readonly rect: readonly [number, number, number, number]
}

interface Answer {
  readonly id: number
  readonly ok: boolean
  readonly result?: unknown
  readonly error?: string
}

class DevLink {
  readonly #socket: Socket
  readonly #waiting = new Map<number, (answer: Answer) => void>()
  #next = 0
  #buffered = ''

  private constructor(socket: Socket) {
    this.#socket = socket
    socket.setEncoding('utf8')
    socket.on('data', (chunk: string) => {
      this.#buffered += chunk
      for (let end = this.#buffered.indexOf('\n'); end >= 0; end = this.#buffered.indexOf('\n')) {
        const line = this.#buffered.slice(0, end)
        this.#buffered = this.#buffered.slice(end + 1)
        const message = JSON.parse(line) as Answer & { type: string }
        if (message.type === 'response') this.#waiting.get(message.id)?.(message)
      }
    })
    this.#send({ type: 'hello', role: 'dev' })
  }

  static async open(path: string, exited: () => number | null): Promise<DevLink> {
    const deadline = Date.now() + 20_000
    for (;;) {
      const socket = await new Promise<Socket | null>((done) => {
        const attempt = createConnection(path)
        attempt.once('connect', () => done(attempt))
        attempt.once('error', () => done(null))
      })
      if (socket) return new DevLink(socket)
      const code = exited()
      if (code !== null) throw new Error(`the runtime exited with ${code} before it listened on ${path}`)
      if (Date.now() > deadline) throw new Error(`the runtime did not listen on ${path} within 20 s`)
      await Bun.sleep(100)
    }
  }

  #send(message: object): void {
    this.#socket.write(`${JSON.stringify(message)}\n`)
  }

  post(op: string, args: Record<string, unknown> = {}): void {
    this.#send({ type: 'request', id: ++this.#next, op, ...args })
  }

  async request<T>(op: string, args: Record<string, unknown> = {}, ms = 20_000): Promise<T> {
    const id = ++this.#next
    const answered = new Promise<Answer>((done) => this.#waiting.set(id, done))
    this.#send({ type: 'request', id, op, ...args })
    const late = new Promise<'late'>((done) => setTimeout(done, ms, 'late').unref())
    const answer = await Promise.race([answered, late])
    this.#waiting.delete(id)
    if (answer === 'late') throw new Error(`${op}: no answer within ${ms} ms`)
    if (!answer.ok) throw new Error(`${op}: ${answer.error}`)
    return answer.result as T
  }

  close(): void {
    this.#socket.destroy()
  }
}

function devAddress(id: string): string {
  return windows ? `\\\\.\\pipe\\acde-standalone-check-${process.pid}-${id}` : join(run, `${id}.sock`)
}

function start(id: string, dev: string | null = null) {
  const env = { ...process.env }
  for (const name of ['ACDE_BACKEND', 'ACDE_DEV', 'ACDE_MANAGER_FD', 'ACDE_PLACES']) delete env[name]
  return Bun.spawn([runtime!, 'app', id], {
    env: {
      ...env,
      ...(dev && { ACDE_DEV: dev }),
      ACDE_PATH: [pkg, leveled, unversioned].join(windows ? ';' : ':'),
      ACDE_HEADLESS: '1',
      ACDE_SIZE: '800x600',
      ACDE_SCALE: '1',
      ACDE_STORAGE: '',
      HOME: home,
      USERPROFILE: home,
      XDG_CONFIG_HOME: home,
      XDG_DATA_HOME: home,
      XDG_STATE_HOME: home,
      XDG_CACHE_HOME: home,
      XDG_RUNTIME_DIR: runtimeDir,
      ...Object.fromEntries(['DESKTOP', 'DOCUMENTS', 'DOWNLOAD', 'MUSIC', 'PICTURES', 'VIDEOS'].map((n) => [`XDG_${n}_DIR`, join(home, 'places', n)])),
    },
    stdout: Bun.file(join(run, `${id}.stdout.log`)),
    stderr: Bun.file(join(run, `${id}.stderr.log`)),
  })
}

async function until<T>(label: string, read: () => Promise<T | undefined>, exited: () => number | null, ms = 20_000): Promise<T> {
  const deadline = Date.now() + ms
  let last: unknown = null
  for (;;) {
    const value = await read().catch((error: unknown) => {
      last = error
      return undefined
    })
    if (value !== undefined) return value
    const code = exited()
    if (code !== null) throw new Error(`the runtime exited with ${code} before ${label}`)
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${label}${last ? ` (last: ${String(last)})` : ''}`)
    await Bun.sleep(100)
  }
}

async function exitCode(handle: ReturnType<typeof start>, ms: number): Promise<number | 'running'> {
  const timeout = new Promise<'running'>((done) => setTimeout(done, ms, 'running').unref())
  return await Promise.race([handle.exited, timeout])
}

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

async function backendChildren(log: string): Promise<number[]> {
  const text = await Bun.file(log).text()
  return [...text.matchAll(/\[smoke-app#backend\] smoke child (\d+)/g)].map((match) => Number(match[1]))
}

async function smoke(): Promise<void> {
  const dev = devAddress('smoke-app')
  const child = start('smoke-app', dev)
  const exited = () => child.exitCode
  const log = join(run, 'smoke-app.stderr.log')
  let link: DevLink | null = null
  try {
    link = await DevLink.open(dev, exited)
    const page = await until('the smoke-app page', async () => {
      const { webs } = await link!.request<{ webs: Web[] }>('webs')
      return webs.find((web) => web.app === 'smoke-app')
    }, exited)
    assert.match(page.name, /^smoke-app#/)
    const title = (web: string) => link!.request<{ value: unknown }>('eval', { web, code: 'document.title' }).then((answer) => answer.value)
    await until('the title the backend gives', async () => ((await title(page.name)) === 'Smoke App' ? true : undefined), exited)
    const snapshot = await link.request<{ windows: Window[] }>('snapshot')
    assert.equal(snapshot.windows.length, 1, `one window: ${JSON.stringify(snapshot.windows)}`)
    const window = snapshot.windows[0]!
    assert.deepEqual([window.id, window.app, window.mode, window.rect], [page.window, 'smoke-app', 'fullscreen', [0, 0, 800, 600]])
    const [first] = await until('the backend child', async () => ((await backendChildren(log)).length === 1 ? backendChildren(log) : undefined), exited)
    assert.ok(alive(first!), 'the backend child runs while the app is open')
    console.log(`smoke-app runs in window ${page.window} at 800x600; its backend answered and its child ${first} runs`)

    await Bun.write(join(web, 'app.html'), '<!doctype html><title>Reloaded App</title>')
    await link.request('reload', { web: page.name })
    const again = await until('the reloaded page', async () => {
      const { webs } = await link!.request<{ webs: Web[] }>('webs')
      const web = webs.find((w) => w.app === 'smoke-app')
      return web && (await title(web.name)) === 'Reloaded App' ? web : undefined
    }, exited)
    assert.equal(again.window, page.window, 'the reloaded app keeps its window')
    const [, second] = await until('the restarted backend child', async () => ((await backendChildren(log)).length === 2 ? backendChildren(log) : undefined), exited)
    await until(`the first backend child ${first} to end`, async () => (alive(first!) ? undefined : true), exited, 5000)
    assert.ok(alive(second!), 'the restarted backend child runs')
    console.log(`reloaded the app in window ${again.window}; its backend restarted (child ${first} ended, ${second} runs)`)

    link.post('act', { ref: window.ref, action: 'close' })
    assert.equal(await exitCode(child, 8000), 0, 'smoke-app exits with 0 once its window is closed')
    const closed = (await Bun.file(log).text()).match(/\[smoke-app#backend\] smoke backend closed/g) ?? []
    assert.equal(closed.length, 2, 'the backend was stopped at the reload and at the close')
    await until(`the backend child ${second} to end`, async () => (alive(second!) ? undefined : true), () => null, 5000)
    console.log(`smoke-app exited with 0 once its window closed; its backend stopped and child ${second} ended`)
  } finally {
    link?.close()
    if (child.exitCode === null) child.kill()
    await child.exited
  }
}

async function refused(app: string, message: RegExp): Promise<void> {
  const child = start(app)
  try {
    const code = await exitCode(child, 8000)
    const log = await Bun.file(join(run, `${app}.stderr.log`)).text()
    assert.equal(code, 2, `${app} did not exit with 2: ${log}`)
    assert.match(log, message)
    console.log(`${app} exited with 2: ${log.match(message)![0]}`)
  } finally {
    if (child.exitCode === null) child.kill()
    await child.exited
  }
}

async function navigation(): Promise<void> {
  const dev = devAddress('nav-app')
  const child = start('nav-app', dev)
  const exited = () => child.exitCode
  let link: DevLink | null = null
  try {
    link = await DevLink.open(dev, exited)
    const web = await until('the nav-app page', async () => (await link!.request<{ webs: Web[] }>('webs')).webs.find((w) => w.app === 'nav-app'), exited)
    const evaluate = <T>(code: string) => link!.request<{ value: T }>('eval', { web: web.name, code }).then((answer) => answer.value)
    const at = (path: string) => until(`the page at ${path}`, async () => ((await evaluate('location.pathname + " " + document.readyState')) === `${path} complete` ? true : undefined), exited, 30_000)
    const hello = () => evaluate<{ boot: string; cookie: string }>("fetch('/api/hello').then((r) => r.json())")
    await at('/')
    assert.equal(await evaluate("fetch('/api/login').then((r) => r.status)"), 200)
    const before = await hello()
    assert.equal(before.cookie, 'sid=hello')
    await evaluate("setTimeout(() => document.getElementById('other').click()), 'later'")
    await at('/nav/other.html')
    assert.deepEqual(await hello(), before, 'a same-origin link keeps the backend and the session cookie')
    await evaluate("setTimeout(() => document.getElementById('back').click()), 'later'")
    await at('/nav/index.html')
    assert.deepEqual(await hello(), before)
    await evaluate("globalThis.before = true; setTimeout(() => location.reload()), 'later'")
    await until('the reloaded page', async () => ((await evaluate("globalThis.before ? 'not yet' : document.readyState")) === 'complete' ? true : undefined), exited, 30_000)
    const after = await until('the restarted backend', async () => {
      const answer = await hello()
      return answer.boot !== before.boot ? answer : undefined
    }, exited, 30_000)
    assert.equal(after.cookie, 'sid=hello', 'the session cookie outlives the reload')
    console.log('nav-app kept its backend and session cookie across links; a reload kept the cookie and started the backend again')
  } finally {
    link?.close()
    if (child.exitCode === null) child.kill()
    await child.exited
  }
}

try {
  await smoke()
  await navigation()
  await refused('missing-app', /acdev: no app missing-app in ACDE_PATH/)
  await refused('old-app', /acdev: old-app: no acde\.apiLevel: .*rebuild it with the current acde \(level 1\)/)
  await refused('level2-app', /acdev: level2-app: needs level 2, runtime is level 1/)
  if (windows) await refused('terminal-app', /Terminal App needs "terminal" \(unsupported on this platform\)/)
} finally {
  await rm(runtimeDir, { recursive: true, force: true })
}
