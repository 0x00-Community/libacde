import type { FileFilter, LentFile } from '../../../page/src/sys/natives'
import type { LentEntry, Staged } from './lending'
import { HostStrings } from '../../../page/src/language'

export interface PageCallsHost {
  readonly label: string
  readonly title: () => string
  readonly language: () => string | undefined
  openFiles(title: string, multiple: boolean, filters: readonly FileFilter[], startIn: string): Promise<readonly LentFile[] | null>
  saveFile(title: string, name: string, filters: readonly FileFilter[], startIn: string): Promise<LentFile | null>
  permit(title: string, message: string, name: string, buttons: readonly string[]): Promise<boolean>
  stage?(name: string): Promise<Staged>
  replace?(name: string, keep: boolean): Promise<Staged>
  folder(title: string, writable: boolean): Promise<{ readonly name: string; readonly label: string } | null>
  choose(kind: 'open' | 'save' | 'folder', title: string, multiple: boolean, filters: readonly FileFilter[], name: string): Promise<{ readonly paths: readonly string[] } | null>
  unlend(name: string): Promise<void>
  dropped(uris: string): Promise<readonly LentEntry[] | null>
  notify?(title: string, body: string, subtitle: string): void
}

export class PageCalls {
  static readonly METHODS: ReadonlySet<string> = new Set(['open', 'save', 'permit', 'stage', 'replace', 'folder', 'choose', 'unlend', 'dropped', 'notify'])
  readonly #host: PageCallsHost

  constructor(host: PageCallsHost) {
    this.#host = host
  }

  async call(method: string, args: readonly unknown[]): Promise<unknown> {
    const options = (args[0] ?? {}) as Record<string, unknown>
    if (method === 'notify') return this.#notify(options)
    if (method === 'unlend') return this.#host.unlend(PageCalls.#text(args[0], 200))
    if (method === 'dropped') return this.#host.dropped(PageCalls.#text(options['uris'], 256 * 1024))
    if (method === 'stage') return this.#host.stage?.(PageCalls.#text(options['name'], 200)) ?? { done: false }
    if (method === 'replace') return this.#host.replace?.(PageCalls.#text(options['name'], 200), options['keep'] === true) ?? { done: false }
    if (method === 'folder') return this.#host.folder(PageCalls.#text(options['title'], 300), options['writable'] === true)
    const strings = HostStrings.of(this.#host.language())
    if (method === 'permit') {
      const file = PageCalls.#text(options['file'], 255)
      const fill = (text: string) => text.replaceAll('{file}', file).replaceAll('{app}', this.#host.label)
      const buttons = [strings.allow, strings.deny]
      return this.#host.permit(fill(strings.writeFile), fill(strings.writeFileDetail), PageCalls.#text(options['name'], 200), buttons)
    }
    const filters = PageCalls.#filters(options['filters'])
    if (method === 'choose') return this.#choose(options, filters, strings)
    const startIn = PageCalls.#text(options['startIn'], 300)
    if (method === 'open') return this.#host.openFiles(`${this.#host.title()}: ${strings.open}`, options['multiple'] === true, filters, startIn)
    return this.#host.saveFile(`${this.#host.title()}: ${strings.save}`, PageCalls.#text(options['name'], 255), filters, startIn)
  }

  #choose(options: Record<string, unknown>, filters: FileFilter[], strings: ReturnType<typeof HostStrings.of>): Promise<unknown> {
    const kind = options['kind'] ?? 'open'
    if (kind !== 'open' && kind !== 'save' && kind !== 'folder') throw new TypeError(`acde:fs choose: kind is open, save or folder, not ${String(kind)}`)
    const given = PageCalls.#text(options['title'], 300)
    const title = given || `${this.#host.title()}: ${kind === 'save' ? strings.save : strings.open}`
    return this.#host.choose(kind, title, options['multiple'] === true, filters, PageCalls.#text(options['name'], 255))
  }

  #notify(options: Record<string, unknown>): boolean {
    if (!this.#host.notify) throw Object.assign(new Error('notifications are unsupported here'), { status: 501, code: 'unsupported' })
    this.#host.notify(PageCalls.#text(options['title'], 200), PageCalls.#text(options['body'], 2000), this.#host.label)
    return true
  }

  static #text(value: unknown, max: number): string {
    return (typeof value === 'string' ? value : value === undefined || value === null ? '' : String(value)).slice(0, max)
  }

  static #filters(value: unknown): FileFilter[] {
    const list = Array.isArray(value) ? value.slice(0, 32) : []
    return list.map((f: { name?: unknown; globs?: unknown; mimes?: unknown }) => ({
      name: PageCalls.#text(f?.name, 200),
      globs: (Array.isArray(f?.globs) ? f.globs : []).map((g: unknown) => PageCalls.#text(g, 100)).filter(Boolean),
      mimes: (Array.isArray(f?.mimes) ? f.mimes : []).map((m: unknown) => PageCalls.#text(m, 100)).filter(Boolean),
    })).filter((f) => f.globs.length > 0 || f.mimes.length > 0)
  }
}
