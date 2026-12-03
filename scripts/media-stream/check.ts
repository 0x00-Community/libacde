import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm } from 'node:fs/promises'
import { createConnection, type Socket } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const artifacts = process.argv[2]
assert.ok(artifacts, 'Run this check through scripts/media-stream/check.sh')
const runtime = process.env['ACDEV_RUNTIME']
assert.ok(runtime, 'ACDEV_RUNTIME is the acdev runtime binary to check (built with this library)')
const media = process.env['ACDE_MEDIA_FILE']
assert.ok(media, 'ACDE_MEDIA_FILE is the MP4 the backend serves (a large one shows the difference)')
const ranges = process.env['ACDE_MEDIA_RANGES'] !== '0'
const seekBack = Number(process.env['ACDE_MEDIA_SEEK_BACK'] ?? 60)
const asset = process.env['ACDE_MEDIA_SOURCE'] === 'asset'
const playSeconds = Number(process.env['ACDE_MEDIA_PLAY'] ?? 2)
const rssLimitMb = Number(process.env['ACDE_MEDIA_RSS_LIMIT'] ?? 4096)
const windowed = process.env['ACDE_MEDIA_WINDOW'] === '1'
const sound = process.env['ACDE_MEDIA_KIND'] === 'audio'
const lengthless = process.env['ACDE_MEDIA_LENGTH'] === '0'
const run = resolve(artifacts)
const pkg = join(run, 'package')
const home = join(run, 'home')
const runtimeDir = await mkdtemp(join(tmpdir(), 'acde-media-'))

await Promise.all([pkg, home].map((path) => mkdir(path, { recursive: true })))
if (asset) Bun.spawnSync(['ln', media, join(pkg, 'video.mp4')])
await Promise.all([
  Bun.write(join(pkg, 'package.json'), JSON.stringify({
    name: 'media-stream-check',
    acde: {
      apiLevel: 1,
      apps: [{ id: 'media-check', label: 'Media Check', icon: 'video', entry: '/media-check/app.html', backend: { entry: '/media-check/server.js' } }],
      assets: { '/media-check/': ['.'] },
    },
  })),
  Bun.write(join(pkg, 'app.html'), '<!doctype html><title>Media check</title><body style="margin:0"></body>'),
  Bun.write(join(pkg, 'server.js'), `import { createServer } from 'node:http'
import { createReadStream, statSync } from 'node:fs'
const path = ${JSON.stringify(media)}
const size = statSync(path).size
const ranges = ${ranges}
let sent = 0
const requests = []
createServer((request, response) => {
  const url = new URL(request.url, 'http://localhost')
  if (url.pathname === '/stats') {
    response.writeHead(200, { 'content-type': 'application/json' })
    return response.end(JSON.stringify({ sent, requests }))
  }
  if (url.pathname !== '/video.mp4') {
    response.writeHead(404)
    return response.end()
  }
  const range = /^bytes=(\\d+)-/.exec(request.headers.range ?? '')
  requests.push(request.headers.range ?? null)
  const from = ranges && range && Number(range[1]) < size ? Number(range[1]) : 0
  const headers = { 'content-type': 'video/mp4' }
  if (!url.searchParams.has('chunked')) headers['content-length'] = String(size - from)
  if (ranges) headers['accept-ranges'] = 'bytes'
  if (from > 0 || (ranges && range)) headers['content-range'] = \`bytes \${from}-\${size - 1}/\${size}\`
  response.writeHead(ranges && range ? 206 : 200, headers)
  const stream = createReadStream(path, { start: from, highWaterMark: 256 << 10 })
  stream.on('data', (chunk) => (sent += chunk.length))
  stream.pipe(response)
  response.on('close', () => stream.destroy())
}).listen(process.env.ACDE_APP_SOCKETS + '/' + process.env.PORT + '.sock')
`),
  Bun.write(join(pkg, 'acde-listen.js'), ''),
])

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
    this.#socket.write(`${JSON.stringify({ type: 'hello', role: 'dev' })}\n`)
  }

  static async open(path: string, exited: () => number | null): Promise<DevLink> {
    const deadline = Date.now() + 30_000
    for (;;) {
      const socket = await new Promise<Socket | null>((done) => {
        const attempt = createConnection(path)
        attempt.once('connect', () => done(attempt))
        attempt.once('error', () => done(null))
      })
      if (socket) return new DevLink(socket)
      const code = exited()
      if (code !== null) throw new Error(`the runtime exited with ${code} before it listened on ${path}`)
      if (Date.now() > deadline) throw new Error(`the runtime did not listen on ${path} within 30 s`)
      await Bun.sleep(100)
    }
  }

  async request<T>(op: string, args: Record<string, unknown> = {}, ms = 120_000): Promise<T> {
    const id = ++this.#next
    const answered = new Promise<Answer>((done) => this.#waiting.set(id, done))
    this.#socket.write(`${JSON.stringify({ type: 'request', id, op, ...args })}\n`)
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

function centre(file: string, crop: string, seconds?: number): number[] | null {
  const ran = Bun.spawnSync(['ffmpeg', '-hide_banner', '-loglevel', 'error', ...(seconds === undefined ? [] : ['-ss', String(seconds)]), '-i', file, '-frames:v', '1',
    '-vf', `${crop},scale=1:1:flags=area`, '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'])
  return ran.success && ran.stdout.length === 3 ? [...ran.stdout] : null
}

function rssKb(pid: number): number {
  const out = Bun.spawnSync(['ps', '-o', 'rss=', '-p', String(pid)]).stdout.toString().trim()
  return Number(out) || 0
}

const dev = join(run, 'dev.sock')
const env = { ...process.env }
for (const name of ['ACDE_BACKEND', 'ACDE_DEV', 'ACDE_MANAGER_FD', 'ACDE_PLACES']) delete env[name]
const child = Bun.spawn([
  runtime, 'serve', '--app', 'media-check', '--package-dir', pkg,
  ...(windowed ? [] : ['--headless']), '--size', '1280x720', '--scale', '1', '--memory-storage', '--dev', dev,
], {
  env: {
    ...env,
    HOME: home,
    XDG_CONFIG_HOME: home,
    XDG_DATA_HOME: home,
    XDG_STATE_HOME: home,
    XDG_CACHE_HOME: home,
    XDG_RUNTIME_DIR: runtimeDir,
  },
  stdout: Bun.file(join(run, 'runtime.stdout.log')),
  stderr: Bun.file(join(run, 'runtime.stderr.log')),
})
const exited = () => child.exitCode
let peak = 0
const sampler = setInterval(() => (peak = Math.max(peak, rssKb(child.pid))), 50)

async function until<T>(label: string, read: () => Promise<T | undefined>, ms = 120_000): Promise<T> {
  const deadline = Date.now() + ms
  for (;;) {
    const value = await read()
    if (value !== undefined) return value
    if (exited() !== null) throw new Error(`the runtime exited with ${exited()} before ${label}`)
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${label}`)
    await Bun.sleep(20)
  }
}

let link: DevLink | null = null
try {
  link = await DevLink.open(dev, exited)
  const web = await until('the page', async () => {
    const { webs } = await link!.request<{ webs: { name: string; app: string | null }[] }>('webs')
    return webs.find((w) => w.app === 'media-check')?.name
  })
  const page = <T>(code: string) => link!.request<{ value: T }>('eval', { web, code }).then((answer) => answer.value)
  await page(`(() => {
    const v = globalThis.v = document.createElement(${JSON.stringify(sound ? 'audio' : 'video')})
    v.muted = true
    v.style.cssText = 'width:640px;height:360px'
    const log = globalThis.log = []
    const t0 = performance.now()
    for (const type of ['loadstart', 'progress', 'suspend', 'stalled', 'loadedmetadata', 'loadeddata', 'canplay', 'waiting', 'playing', 'seeking', 'seeked', 'error']) {
      v.addEventListener(type, () => log.push([type, Math.round(performance.now() - t0)]))
    }
    document.body.append(v)
    globalThis.t0 = t0
    v.src = ${JSON.stringify(asset ? '/media-check/video.mp4' : lengthless ? '/video.mp4?chunked' : '/video.mp4')}
  })()`)
  const loaded = await until('the first frame', async () => {
    const state = await page<{ at: number | null; error: string | null }>(`({ at: log.find(([t]) => t === 'loadeddata')?.[1] ?? null, error: v.error && v.error.code + ' ' + v.error.message })`)
    if (state.error) throw new Error(`the video failed: ${state.error}`)
    return state.at ?? undefined
  }, 600_000)
  const rssFirst = rssKb(child.pid)
  const rss: Record<string, number> = { firstFrame: Math.round(rssFirst / 1024) }
  const opened = await page<{ duration: number; width: number; height: number; ready: number; network: number }>('({ duration: v.duration, width: v.videoWidth, height: v.videoHeight, ready: v.readyState, network: v.networkState })')
  await page('v.play()')
  const timeline: [number, number][] = []
  let stoppedAt: number | null = null
  for (let second = 0; second < playSeconds; second++) {
    if (rssKb(child.pid) / 1024 > rssLimitMb) {
      stoppedAt = second
      await page('v.pause()')
      break
    }
    await Bun.sleep(1000)
    timeline.push([Math.round(await page<number>('v.currentTime')), Math.round(rssKb(child.pid) / 1024)])
  }
  const frames = sound ? '0' : 'v.getVideoPlaybackQuality().totalVideoFrames'
  const played = await page<{ time: number; frames: number }>(`({ time: v.currentTime, frames: ${frames} })`)
  rss['played2s'] = Math.round(rssKb(child.pid) / 1024)
  rss['peakSoFar'] = Math.round(peak / 1024)
  const before = await page<{ sent: number }>(asset ? '({ sent: 0 })' : "fetch('/stats').then((r) => r.json())")
  const target = Math.max(0, opened.duration - seekBack)
  const seekStart = Date.now()
  await page(`(() => { globalThis.framesBefore = ${frames}; globalThis.seekedAt = null; v.addEventListener('seeked', () => (seekedAt ??= performance.now()), { once: true }); globalThis.seekFrom = performance.now(); v.currentTime = ${target} })()`)
  const seekMs = await until('the seek to settle', async () => {
    const shown = await page<boolean>(sound ? `seekedAt !== null && v.currentTime >= ${target}` : `${frames} > framesBefore && v.currentTime >= ${target}`)
    return shown ? Date.now() - seekStart : undefined
  }, 120_000)
  const seekedMs = await until('seeked', async () => (await page<number | null>('seekedAt === null ? null : Math.round(seekedAt - seekFrom)')) ?? undefined, 120_000)
  let pictureMs: number | null = null
  let onScreen: number[] | null = null
  let expected: number[] | null = null
  let picture: object | null = null
  if (!sound) {
    expected = centre(media!, 'crop=64:64:(iw-64)/2:(ih-64)/2', target)
    pictureMs = await until(`the picture of ${target} s on screen (ffmpeg ${JSON.stringify(expected)})`, async () => {
      const { png } = await link!.request<{ png: string }>('shot', { web })
      await Bun.write(join(run, 'seek.png'), Buffer.from(png, 'base64'))
      onScreen = centre(join(run, 'seek.png'), 'crop=32:32:304:196')
      const close = !expected || (onScreen?.length === 3 && expected.every((value, c) => Math.abs(value - onScreen![c]!) <= 24))
      return close ? Date.now() - seekStart : undefined
    }, 20_000).catch(() => null)
    const drawn = await page<number[]>(`(() => {
      const c = document.createElement('canvas')
      c.width = c.height = 64
      const ctx = c.getContext('2d')
      ctx.drawImage(v, v.videoWidth / 2 - 32, v.videoHeight / 2 - 32, 64, 64, 0, 0, 64, 64)
      const d = ctx.getImageData(0, 0, 64, 64).data
      const rgb = [0, 0, 0]
      for (let i = 0; i < d.length; i += 4) for (let c = 0; c < 3; c++) rgb[c] += d[i + c]
      return rgb.map((n) => Math.round(n / 4096))
    })()`)
    const shot = await link!.request<{ png: string }>('shot', { web }).catch(() => ({ png: '' }))
    await Bun.write(join(run, 'shot.png'), Buffer.from(shot.png, 'base64'))
    picture = {
      time: await page<number>('v.currentTime'),
      drawImage: drawn,
      shot: centre(join(run, 'shot.png'), 'crop=32:32:304:196'),
      ffmpeg: centre(media!, 'crop=64:64:(iw-64)/2:(ih-64)/2', await page<number>('v.currentTime')),
    }
  }
  const after = await page<{ sent: number; requests: (string | null)[] }>(asset ? '({ sent: 0, requests: [] })' : "fetch('/stats').then((r) => r.json())")
  rss['seeked'] = Math.round(rssKb(child.pid) / 1024)
  await Bun.sleep(1500)
  rss['later'] = Math.round(rssKb(child.pid) / 1024)
  const later = await page<{ time: number; buffered: number[][]; seekable: number[][]; network: number; ready: number; log: [string, number][] }>(`({
    time: v.currentTime,
    buffered: Array.from({ length: v.buffered.length }, (_, i) => [+v.buffered.start(i).toFixed(1), +v.buffered.end(i).toFixed(1)]),
    seekable: Array.from({ length: v.seekable.length }, (_, i) => [v.seekable.start(i), v.seekable.end(i)]),
    network: v.networkState,
    ready: v.readyState,
    log: log.filter(([t]) => t !== 'progress').slice(0, 40),
  })`)
  const progress = await page<number>("log.filter(([t]) => t === 'progress').length")
  const report = {
    file: media,
    bytes: Bun.file(media).size,
    source: asset ? 'asset' : 'backend',
    ranges,
    firstFrameMs: loaded,
    rss,
    playing: timeline,
    stoppedOverRssLimitAt: stoppedAt,
    picture,
    rssAtFirstFrameMb: Math.round(rssFirst / 1024),
    opened,
    played,
    seek: { target, ms: seekMs, seekedMs, pictureMs, onScreen, ffmpeg: expected, bytesUntilFrame: after.sent - before.sent, requests: after.requests.length, lastRanges: after.requests.slice(-4) },
    later,
    progressEvents: progress,
    peakRssMb: Math.round(Math.max(peak, rssKb(child.pid)) / 1024),
  }
  console.log(JSON.stringify(report, null, 1))
  await Bun.write(join(run, 'report.json'), JSON.stringify(report, null, 1))
} finally {
  clearInterval(sampler)
  link?.close()
  if (child.exitCode === null) child.kill()
  await child.exited
  await rm(runtimeDir, { recursive: true, force: true })
}
