import { host } from './host'

export const HOME_ORIGIN = 'http://acde.local'

const WEB = new Set(['http', 'https', 'ws', 'wss', 'blob', 'data', 'about', 'file', 'javascript', 'acde'])

function lookup(protocol: string): boolean | undefined {
  const name = protocol.replace(/:$/, '').toLowerCase()
  if (WEB.has(name)) return undefined
  return host.appSchemes?.().find(([known]) => known === name)?.[1]
}

/** The schemes the app's backend serves in this thread (the runtime's registry, shared by the page and its isolated worlds). */
export const appSchemes = {
  add(name: string, standard: boolean): void {
    if (!host.addAppScheme) throw new TypeError('this runtime serves no app schemes')
    host.addAppScheme(String(name), !!standard)
  },
  load(list: readonly (readonly [string, boolean])[]): void {
    for (const [name, standard] of list) {
      try {
        appSchemes.add(name, standard)
      } catch (error) {
        host.log(2, 'schemes', String((error as Error | null)?.message ?? error))
      }
    }
  },
  list(): [string, boolean][] {
    return host.appSchemes?.() ?? []
  },
  has(protocol: string): boolean {
    return lookup(protocol) !== undefined
  },
  standard(protocol: string): boolean {
    return lookup(protocol) === true
  },
  ownsOrigin(origin: string): boolean {
    if (origin === HOME_ORIGIN) return true
    const at = origin.indexOf('://')
    return at > 0 && appSchemes.standard(origin.slice(0, at))
  },
  /** whether a document can live at `href`: a URL of a standard app scheme with a host, which has an origin of its own */
  documentUrl(href: string): boolean {
    let parsed: { protocol: string; host: string; origin: string } | null
    try {
      parsed = host.parseUrl(href, null)
    } catch {
      return false
    }
    return !!parsed && parsed.host !== '' && appSchemes.standard(parsed.protocol) && parsed.origin !== 'null'
  },
  url(href: string): boolean {
    const at = href.indexOf(':')
    return at > 0 && appSchemes.has(href.slice(0, at))
  },
}
