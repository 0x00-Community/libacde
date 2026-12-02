import type { FileFilter, Lent, LentFile } from '../../../page/src/sys/natives'
import { sys } from '../../../page/src/sys/natives'
import type { ManagerLink } from '../manager/manager'

export type LentEntry = Pick<Lent, 'name' | 'label' | 'kind' | 'writable'>
export type Adopted = { readonly folders: readonly string[]; readonly files: readonly string[] }
type Request = Record<string, unknown>
type Answer = { readonly fds?: unknown }
export type Staged = { readonly done: boolean; readonly code?: string; readonly message?: string }

export interface LendingHost {
  readonly manager: ManagerLink | null
  readonly local?: boolean
  app(): string | undefined
  post(message: object): void
}

export class Lending {
  readonly #host: LendingHost

  constructor(host: LendingHost) {
    this.#host = host
  }

  adopt(lent: unknown, fds: unknown): Adopted {
    const given = Array.isArray(fds) ? fds.filter((fd): fd is string => typeof fd === 'string') : []
    const none = { folders: [], files: [] }
    if (!given.length) return none
    return sys().adoptLent?.(this.#host.app() ?? '', Array.isArray(lent) ? lent : [], given) ?? none
  }

  lend(lent: unknown, fds: unknown): Adopted {
    const adopted = this.adopt(lent, fds)
    if (adopted.folders.length) this.#host.post({ type: 'fsroots', added: adopted.folders, removed: [] })
    return adopted
  }

  unlend(name: string): boolean {
    const app = this.#host.app()
    if (!app || !name || !sys().unlendRoot?.(app, name)) return false
    this.#host.post({ type: 'fsroots', removed: [name] })
    return true
  }

  async revoke(name: string): Promise<void> {
    const refused = () => Object.assign(new TypeError(`${name} is not a folder lent to this app`), { status: 400, code: 'EINVAL' })
    const manager = this.#manager
    if (!this.#host.app()) throw refused()
    if (manager) await manager.call('fs', 'unlend', [{ name }])
    if (!this.unlend(name) && !manager) throw refused()
  }

  get #manager(): ManagerLink | null {
    return this.#host.local ? null : this.#host.manager
  }

  async choose(
    kind: 'open' | 'save' | 'folder', title: string, multiple: boolean, filters: readonly FileFilter[], name: string,
  ): Promise<{ readonly paths: readonly string[] } | null> {
    const manager = this.#manager
    if (!manager) {
      const pick = sys().pickPaths
      if (!pick) throw Object.assign(new Error('acde:fs choose: this session has no file chooser'), { status: 501, code: 'unsupported' })
      return pick(kind, title, multiple, filters, name)
    }
    return (await manager.call('fs', 'choose', [{ kind, title, multiple, filters, name }])) as { paths: string[] } | null
  }

  async folder(title: string, writable: boolean): Promise<{ readonly name: string; readonly label: string } | null> {
    const app = this.#host.app()
    const manager = this.#manager
    if (!app) return null
    if (!manager) return (await sys().pickFolder?.(app, title, writable)) ?? null
    const lent = (await manager.call('fs', 'pick', [{ kind: 'folder', title, writable }])) as (Lent & Answer) | null
    if (!lent) return null
    const [name] = this.lend([lent], lent.fds).folders
    return name === undefined ? null : { name, label: lent.label || name }
  }

  async openFiles(title: string, multiple: boolean, filters: readonly FileFilter[], startIn = ''): Promise<readonly LentFile[] | null> {
    const app = this.#host.app()
    const manager = this.#manager
    if (!app) return null
    if (!manager) return (await sys().pickFiles?.(app, title, multiple, filters, startIn))?.files ?? null
    const picked = (await manager.call('fs', 'pick', [Lending.#start({ kind: 'open', title, multiple, filters }, startIn)])) as ({ files?: unknown } & Answer) | null
    const files = this.#files(picked?.files, picked?.fds)
    return files.length ? files : null
  }

  async saveFile(title: string, name: string, filters: readonly FileFilter[], startIn = ''): Promise<LentFile | null> {
    const app = this.#host.app()
    const manager = this.#manager
    if (!app) return null
    if (!manager) return (await sys().pickSave?.(app, title, name, filters, startIn)) ?? null
    const lent = (await manager.call('fs', 'pick', [Lending.#start({ kind: 'save', title, name, filters }, startIn)])) as (Lent & Answer) | null
    return lent ? (this.#files([lent], lent.fds)[0] ?? null) : null
  }

  async permit(title: string, message: string, name: string, buttons: readonly string[] = []): Promise<boolean> {
    const app = this.#host.app()
    const manager = this.#manager
    if (!app || !name) return false
    if (!manager) return (await sys().permitWrite?.(app, name, title, message, buttons)) === true
    const given = (await manager.call('fs', 'permit', [{ name }])) as (Lent & Answer & { readonly granted?: unknown }) | null
    if (given?.granted !== true || given.name !== name) return false
    return this.adopt([given], given.fds).files.includes(name)
  }

  async stage(name: string): Promise<Staged> {
    const manager = this.#manager
    if (!this.#host.app() || !name || !manager) return { done: false }
    try {
      const given = (await manager.call('fs', 'draft', [{ name }])) as (Lent & Answer) | null
      return { done: !!given && this.#again(given, name, 'draft') }
    } catch (error) {
      return Lending.#failed(error)
    }
  }

  async replace(name: string, keep: boolean): Promise<Staged> {
    const manager = this.#manager
    if (!this.#host.app() || !name || !manager) return { done: false }
    try {
      const given = (await manager.call('fs', 'replace', [{ name, discard: !keep }])) as (Lent & Answer) | null
      return { done: !!given && this.#again(given, name, 'reopened') }
    } catch (error) {
      return Lending.#failed(error)
    }
  }

  #again(given: Lent & Answer, name: string, kind: 'draft' | 'reopened'): boolean {
    const entry = { ...given, name, kind } as unknown as Lent
    return this.adopt([entry], given.fds).files.includes(name)
  }

  static #failed(error: unknown): Staged {
    const status = (error as { status?: unknown })?.status
    const code = status === 404 ? 'ENOENT' : status === 409 ? 'ECONFLICT' : status === 403 ? 'EACCES' : 'EIO'
    return { done: false, code, message: String((error as Error)?.message ?? error) }
  }

  static #start(ask: Request, startIn: string): Request {
    return startIn.startsWith('lent-file:') || startIn.startsWith('lent:') ? { ...ask, startIn } : ask
  }

  async dropped(uris: string): Promise<readonly LentEntry[] | null> {
    const manager = this.#host.manager
    if (!manager || !uris) return null
    const given = (await manager.call('fs', 'dropped', [{ uris }])) as ({ files?: unknown } & Answer) | null
    const entries = Lending.#entries(given?.files)
    const { folders, files } = this.lend(entries, given?.fds)
    const taken = entries.filter((entry) => folders.includes(entry.name) || files.includes(entry.name))
    return taken.length ? taken.map(({ name, label, kind, writable }) => ({ name, label: label || name, kind, writable })) : null
  }

  openPath(path: string): Request {
    const app = this.#host.app()
    const lend = sys().lendPaths
    if (!app || !lend) throw new Error('open: this session cannot lend a path to its app')
    const [entry] = lend(app, [path])
    if (!entry) throw new Error(`open: ${path} is neither a file nor a folder`)
    return { kind: 'open-file', file: entry.label, entry }
  }

  request(event: Readonly<Record<string, unknown>>): Request | null {
    const adopted = this.lend(event['lent'], event['fds'])
    const request = Lending.entered(event['request'] as Request | undefined, event['lent'], adopted)
    const [root] = adopted.folders
    return root === undefined ? request : { ...request, root }
  }

  static entered(request: Request | null | undefined, lent: unknown, adopted: Adopted): Request | null {
    if (!request) return null
    const { entry: _entry, lend: _lend, ...rest } = request
    const name = Lending.#named(request)
    if (name === null) return rest
    const taken = [...adopted.folders, ...adopted.files]
    const found = Lending.#entries(lent).find((given) => given.name === name && taken.includes(given.name))
    if (!found) return rest
    return { ...rest, entry: { name: found.name, kind: found.kind, label: found.label || found.name, writable: found.writable } }
  }

  static #named(request: Request): string | null {
    const entry = request['entry'] as { name?: unknown } | undefined
    if (typeof entry?.name === 'string') return entry.name
    const [handed] = Array.isArray(request['lend']) ? (request['lend'] as { name?: unknown }[]) : []
    return typeof handed?.name === 'string' ? handed.name : null
  }

  #files(lent: unknown, fds: unknown): LentFile[] {
    const entries = Lending.#entries(lent)
    const { files } = this.adopt(entries, fds)
    return entries.filter((entry) => files.includes(entry.name)).map(({ name, label, writable }) => ({ name, label: label || name, writable }))
  }

  static #entries(lent: unknown): Lent[] {
    return Array.isArray(lent) ? (lent as Lent[]) : []
  }
}
