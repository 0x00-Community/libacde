import { PageSource } from '../../../page/src/page'

export type Served = readonly (readonly [string, boolean])[]

export class ServedSchemes {
  static added(served: Served, name: unknown, standard: unknown): Served | null {
    if (typeof name !== 'string' || !/^[a-z][a-z0-9+.-]*$/.test(name)) return null
    const was = served.find(([n]) => n === name)
    return [...served.filter(([n]) => n !== name), [name, standard === true || (was?.[1] ?? false)]]
  }

  static pageUrl(served: Served, url: string): boolean {
    if (url.startsWith(`${PageSource.ORIGIN}/`)) return true
    const found = /^([a-z][a-z0-9+.-]*):\/\/([^/?#]+)/i.exec(url)
    const scheme = found?.[1]?.toLowerCase()
    return !!scheme && served.some(([n, standard]) => n === scheme && standard)
  }
}
