import assert from 'node:assert/strict'
import { test } from 'node:test'
import { CAPABILITY_MODULES, type CapabilityStatus } from '@acde/api/manifest'
import type { ServiceShape, WebInit } from '../src/contract.ts'
import { RemoteBridge, WindowList } from '../src/remote.ts'
import { Rpc } from '../src/rpc.ts'
import { WatchFeed, Watched } from '../src/watched.ts'
import { bindNatives } from '../src/sys/natives.ts'

type Services = { names(): string[]; on(type: string, handler: (event: unknown) => void): () => boolean }

const shape = (methods: string[]): ServiceShape => ({ methods, sync: {}, values: {}, callable: false })

const HOST = { platform: 'linux', mode: 'session' }
const TIER = { level: 1, shell: [], refused: {} }

const started = (services: Record<string, ServiceShape>) => {
  const rpc = new Rpc(() => {})
  const init = { kind: 'desktop', name: 'dopame', services, host: HOST, tier: TIER } as unknown as WebInit
  const bridge = new RemoteBridge(rpc, init, null, new WindowList(rpc))
  const defined: string[] = []
  const refused: string[] = []
  bridge.define({ defineModule: (url) => void defined.push(url), refuseModule: (url) => void refused.push(url) })
  return { bridge, defined, refused, services: bridge.value['services'] as Services }
}

test('a service that comes up after the page is defined as a module and announced', () => {
  const { bridge, defined, services } = started({})
  const seen: unknown[] = []
  services.on('changed', (event) => void seen.push(event))
  assert.deepEqual(services.names(), [])
  defined.length = 0
  bridge.replaceServices({ state: shape(['watch']), desks: shape(['add']) })
  assert.deepEqual(services.names(), ['state', 'desks'])
  assert.deepEqual(defined, ['acde:state', 'acde:desks'], 'importable before the handlers run')
  assert.deepEqual(seen, [{ names: ['state', 'desks'], added: ['state', 'desks'], removed: [] }])
})

test('the same list again says nothing; a stopped service is refused', () => {
  const { bridge, refused, services } = started({ state: shape(['watch']) })
  const seen: unknown[] = []
  services.on('changed', (event) => void seen.push(event))
  bridge.replaceServices({ state: shape(['watch']) })
  assert.deepEqual(seen, [])
  bridge.replaceServices({})
  assert.deepEqual(refused, ['acde:state'])
  assert.equal(bridge.value['state'], undefined)
  assert.deepEqual(seen, [{ names: [], added: [], removed: ['state'] }])
})

test('a service cannot take the services namespace, and other events are refused', () => {
  const { bridge, services } = started({ services: shape(['x']) })
  assert.deepEqual(services.names(), [])
  assert.equal(typeof (bridge.value['services'] as Services).names, 'function')
  assert.throws(() => services.on('ready', () => {}), /acde:services has no ready event/)
})

type Session = { own(): boolean; logout(): Promise<unknown>; setLanguage(tag: string): Promise<unknown> }
type Desktops = { list(): Promise<unknown>; choose(id: string, remember?: boolean): Promise<unknown> }

const bridged = (init: Partial<WebInit>) => {
  bindNatives({ host: { logEnabled: () => false }, sys: { platform: 'linux', argv: [], pid: 1 } } as never)
  const sent: unknown[] = []
  const rpc = new Rpc((message) => void sent.push(message))
  const full = { name: 'page', services: {}, host: HOST, tier: TIER, ...init } as unknown as WebInit
  return { bridge: new RemoteBridge(rpc, full, null, new WindowList(rpc)), sent }
}

test('a desktop page gets acde:session and acde:desktops; own comes from the init, calls go out over rpc', () => {
  const { bridge, sent } = bridged({ kind: 'desktop', session: { own: true } })
  const session = bridge.value['session'] as Session
  const desktops = bridge.value['desktops'] as Desktops
  assert.equal(session.own(), true)
  void session.logout()
  void session.setLanguage('zh-CN')
  void desktops.choose('dopame', true)
  const calls = sent.map((m) => { const c = m as { service: string; method: string; args: unknown[] }; return [c.service, c.method, c.args] })
  assert.deepEqual(calls, [['session', 'logout', []], ['session', 'setLanguage', ['zh-CN']], ['desktops', 'choose', ['dopame', true]]])
})

test('without session in the init own() is false', () => {
  const { bridge } = bridged({ kind: 'desktop' })
  assert.equal((bridge.value['session'] as Session).own(), false)
})

test('an app page gets them only when its tier lists them', () => {
  assert.equal('session' in bridged({ kind: 'window' }).bridge.value, false)
  const shell = { level: 1, shell: ['session', 'desktops'], refused: {} } as unknown as WebInit['tier']
  const { bridge } = bridged({ kind: 'window', tier: shell })
  assert.equal('session' in bridge.value && 'desktops' in bridge.value, true)
})

test('the lock page gets acde:lock and no shell modules; its calls go out over rpc', () => {
  const { bridge, sent } = bridged({ kind: 'desktop', lock: true })
  assert.deepEqual(Object.keys(bridge.value).sort(), ['lock', 'services'])
  type Lock = {
    user(): Promise<unknown>; unlock(password: string): Promise<unknown>; answer(reply: { allow: boolean }): Promise<unknown>
    recovery(step: object): Promise<unknown>
  }
  const lock = bridge.value['lock'] as Lock
  void lock.user()
  void lock.unlock('secret')
  void lock.answer({ allow: true })
  void lock.recovery({ password: 'secret' })
  const calls = sent.map((m) => { const c = m as { service: string; method: string; args: unknown[] }; return [c.service, c.method, c.args] })
  assert.deepEqual(calls, [
    ['lock', 'user', []], ['lock', 'unlock', ['secret']], ['lock', 'answer', [{ allow: true }]], ['lock', 'recovery', [{ password: 'secret' }]],
  ])
})

test('session.lock goes out over rpc like the other session calls', () => {
  const { bridge, sent } = bridged({ kind: 'desktop' })
  void (bridge.value['session'] as { lock(): Promise<unknown> }).lock()
  assert.deepEqual((sent[0] as { service: string; method: string }).method, 'lock')
  assert.equal('lock' in bridge.value, false)
})

test('a power event the manager pushes reaches acde:power listeners as a native one does', () => {
  const native: ((event: unknown) => void)[] = []
  const feed = new WatchFeed()
  const power = Watched.typed('power', feed.feed({ watch: (callback) => void native.push(callback) }), ['changed', 'prompt', 'critical']) as {
    on(type: string, handler: (value: unknown) => void): () => boolean
  }
  const seen: unknown[] = []
  power.on('prompt', (value) => void seen.push(value))
  power.on('critical', (value) => void seen.push(value))
  feed.push({ type: 'prompt' })
  feed.push({ type: 'critical', action: 'shutdown', seconds: 60 })
  native[0]?.({ type: 'prompt' })
  assert.deepEqual(seen, [{ type: 'prompt' }, { type: 'critical', action: 'shutdown', seconds: 60 }, { type: 'prompt' }])
  assert.equal(native.length, 1, 'the native watch is still asked once')
})

type Capabilities = { platform: string; mode: string; get(name: string): CapabilityStatus; list(): CapabilityStatus[] }

const notes = { id: 'notes', label: 'Notes', capabilities: { terminal: true, network: true, camera: true }, optional: [], services: ['sync'] }

const installedIn = (init: Partial<WebInit>, installed: readonly string[]) => {
  const rpc = new Rpc(() => {})
  const full = {
    kind: 'window', name: 'notes#1', services: {}, app: notes, host: { platform: 'linux', mode: 'session' },
    tier: { level: 1, shell: [], refused: {}, approvals: { camera: 'not-asked' } }, ...init,
  } as unknown as WebInit
  const bridge = new RemoteBridge(rpc, full, null, new WindowList(rpc))
  for (const name of installed) bridge.value[name] = {}
  const defined: string[] = []
  bridge.define({ defineModule: (url) => void defined.push(url), refuseModule: () => {} })
  return { bridge, defined, capabilities: bridge.value['capabilities'] as Capabilities }
}

test('without a snapshot in the welcome the page answers acde:capabilities from the modules it installed', () => {
  const { defined, capabilities } = installedIn({}, ['terminal'])
  assert.ok(defined.includes('acde:capabilities'), 'importable in every mode')
  assert.deepEqual([capabilities.platform, capabilities.mode], ['linux', 'session'])
  const state = (name: string) => capabilities.get(name).state
  assert.equal(state('terminal'), 'available', 'declared and installed: importable')
  assert.equal(state('network'), 'unsupported', 'declared but this page has no acde:network: not available')
  assert.equal(state('audio'), 'not-declared')
  assert.equal(state('camera'), 'not-asked', 'the approvals of the welcome count')
  assert.equal(state('sync'), 'service-not-running')
  const modules: readonly string[] = CAPABILITY_MODULES
  for (const status of capabilities.list().filter((s) => s.state === 'available' && modules.includes(s.name))) {
    assert.ok(defined.includes(`acde:${status.name}`), `${status.name} is available, so it is importable`)
  }
})

test('an approval the page gets later changes the computed status', () => {
  const { bridge, capabilities } = installedIn({}, [])
  bridge.permit('camera', 'granted', null)
  assert.equal(capabilities.get('camera').state, 'available')
  bridge.permit('camera', 'denied', null)
  assert.equal(capabilities.get('camera').state, 'denied')
})

test('a revoked denial (permit not-asked) makes the status not-asked again and the next capture request asks', async () => {
  const { bridge, capabilities } = installedIn({}, [])
  const asked: string[] = []
  const access = {
    supported: () => true,
    request: async (name: string): Promise<CapabilityStatus> => {
      asked.push(name)
      return { name, kind: 'system', state: 'available', reason: '', optional: false }
    },
  }
  const request = bridge.permits.capture({} as never, access).request!
  bridge.permit('camera', 'denied', null)
  assert.equal(await request('camera'), false)
  assert.deepEqual(asked, [], 'a denial is not asked again')
  bridge.permit('camera', 'not-asked', null)
  assert.equal(capabilities.get('camera').state, 'not-asked')
  assert.equal(await request('camera'), true)
  assert.deepEqual(asked, ['camera'])
})

test('a snapshot in the welcome is used as it is', () => {
  const status: CapabilityStatus = { name: 'terminal', kind: 'system', state: 'denied', reason: 'denied by the user', optional: false }
  const snapshot = { level: 1, platform: 'darwin', mode: 'desktop', window: { backdrop: 'full' }, statuses: [status] }
  const { capabilities } = installedIn({ tier: { level: 1, shell: [], refused: {}, capabilities: snapshot } as unknown as WebInit['tier'] }, ['terminal'])
  assert.deepEqual([capabilities.platform, capabilities.mode, capabilities.get('terminal').state], ['darwin', 'desktop', 'denied'])
})
