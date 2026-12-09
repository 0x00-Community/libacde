import { PageSource } from '../../../page/src/page'

export type Served = readonly (readonly [string, boolean])[]

const RESERVED = new Set([
  'http', 'https', 'ws', 'wss', 'ftp', 'file', 'data', 'blob', 'javascript', 'about', 'acde', 'filesystem', 'mailto', 'tel', 'chrome', 'devtools', 'view-source',
])

export class ServedSchemes {
  static added(served: Served, name: unknown, standard: unknown): Served | null {
    if (typeof name !== 'string' || !/^[a-z][a-z0-9+.-]*$/.test(name) || RESERVED.has(name)) return null
    const was = served.find(([n]) => n === name)
    return [...served.filter(([n]) => n !== name), [name, standard === true || (was?.[1] ?? false)]]
  }

  static pageUrl(served: Served, url: string): boolean {
    if (url.startsWith(`${PageSource.ORIGIN}/`)) return true
    const found = /^([a-z][a-z0-9+.-]*):\/\/([^/?#]+)/i.exec(url)
    const scheme = found?.[1]?.toLowerCase()
    return !!scheme && !RESERVED.has(scheme) && served.some(([n, standard]) => n === scheme && standard)
  }
}
