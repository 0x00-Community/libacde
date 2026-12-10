import { onceSignal } from '../../../page/src/sys/process'
import type { Found } from '../app/app'
import { AppBackend, BackendReload } from '../backend/backend'
import { BackendCallsHost, sessionMessageBox } from '../backend/calls'
import type { ManagerLink, Welcome } from './manager'
import { holdTheLoop, type Hold } from './service'

export class BackendKeeper {
  static readonly SIGNALS = ['SIGTERM', 'SIGINT', 'SIGHUP'] as const

  readonly #manager: ManagerLink
  readonly #backend: AppBackend
  readonly #hold: Hold
  #end: (code: number) => void = () => undefined

  constructor(manager: ManagerLink, hold: Hold = holdTheLoop) {
    const found = BackendKeeper.found(manager.welcome)
    const id = found.app.id
    const host = new BackendCallsHost({
      app: () => found.app,
      choose: (choice) => manager.call('fs', 'choose', [choice]),
      messageBox: sessionMessageBox(manager),
      open: (ask) => manager.call('apps', 'open', [id, ask.request, { ...ask.options, newWindow: true }]),
    })
    this.#manager = manager
    this.#hold = hold
    this.#backend = new AppBackend(found, host, () => 'restart', () => undefined, () => this.#end(1))
  }

  static found(welcome: Welcome): Found {
    if (welcome.kind !== 'backend') throw new Error(`the session manager started this process as ${welcome.kind}, not backend`)
    if (!welcome.app?.backend) throw new Error('the session manager sent no app with a backend in its welcome')
    return { dir: welcome.dir, app: welcome.app, resources: welcome.resources }
  }

  async run(): Promise<number> {
    const release = this.#hold()
    const ended = new Promise<number>((done) => {
      this.#end = done
    })
    for (const signal of BackendKeeper.SIGNALS) onceSignal(signal, () => this.#end(0))
    this.#manager.onEvents(() => this.#events())
    this.#backend.start()
    try {
      const code = await ended
      await this.#backend.close()
      return code
    } finally {
      release()
    }
  }

  #events(): void {
    for (const event of this.#manager.pump()) {
      if (event.type === 'managerclosed') this.#end(0)
      else if (event.type === 'devreload' && event['title'] !== 'hot') BackendReload.apply(this.#backend, BackendReload.ofDev(event['data']))
    }
  }
}
