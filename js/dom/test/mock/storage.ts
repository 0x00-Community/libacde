import type { CookieNative, StorageAreaNative, StorageNative } from '../../src/native.ts'

type Listener = (key: string | null, oldValue: string | null, newValue: string | null, url: string) => void

export class MockStorage implements StorageNative {
  readonly items: Map<string, string>
  readonly writes: [string, string | null, string][] = []
  quota = Infinity
  #listener: Listener | null = null

  constructor(initial: Record<string, string> = {}) {
    this.items = new Map(Object.entries(initial))
  }

  readonly local: StorageAreaNative = {
    length: () => this.items.size,
    key: (index) => [...this.items.keys()][index] ?? null,
    get: (key) => this.items.get(key) ?? null,
    set: (key, value, url) => {
      if (key.length + value.length > this.quota) return false
      this.items.set(key, value)
      this.writes.push([key, value, url])
      return true
    },
    remove: (key, url) => {
      if (this.items.delete(key)) this.writes.push([key, null, url])
    },
    clear: (url) => {
      this.items.clear()
      this.writes.push(['', null, url])
    },
    keys: () => [...this.items.keys()],
  }

  readonly jar = new Map<string, string>()

  readonly cookies: CookieNative = {
    set: (line) => {
      const [pair = '', ...attributes] = line.split(';')
      const eq = pair.indexOf('=')
      const name = pair.slice(0, eq).trim()
      const expired = (attribute: string): boolean => {
        const [key = '', value = ''] = attribute.split('=').map((part) => part.trim())
        return (/^max-age$/i.test(key) && Number(value) <= 0) || (/^expires$/i.test(key) && Date.parse(value) <= Date.now())
      }
      if (attributes.some(expired)) this.jar.delete(name)
      else this.jar.set(name, pair.slice(eq + 1).trim())
    },
    get: () => [...this.jar].map(([name, value]) => `${name}=${value}`).join('; '),
  }

  onChange(callback: Listener): void {
    this.#listener = callback
  }

  fromElsewhere(key: string | null, newValue: string | null, url = 'http://acde.local/other'): void {
    const oldValue = key === null ? null : (this.items.get(key) ?? null)
    if (key === null) this.items.clear()
    else if (newValue === null) this.items.delete(key)
    else this.items.set(key, newValue)
    this.#listener?.(key, oldValue, newValue, url)
  }
}
