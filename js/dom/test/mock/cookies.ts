import type { CookieNative } from '../../src/native.ts'

interface Stored {
  readonly value: string
  readonly httpOnly: boolean
}

export class RuntimeJar {
  readonly stored = new Map<string, Stored>()

  #store(line: string, script: boolean): void {
    const [pair = '', ...attributes] = line.split(';')
    const eq = pair.indexOf('=')
    const name = pair.slice(0, eq).trim()
    const parsed = attributes.map((attribute) => attribute.split('=').map((part) => part.trim()))
    const httpOnly = parsed.some(([key = '']) => /^httponly$/i.test(key))
    if (script && (httpOnly || this.stored.get(name)?.httpOnly)) return
    if (parsed.some(([key = '', value = '']) => /^max-age$/i.test(key) && Number(value) <= 0)) return void this.stored.delete(name)
    this.stored.set(name, { value: pair.slice(eq + 1).trim(), httpOnly })
  }

  #header(script: boolean): string {
    return [...this.stored].filter(([, cookie]) => !(script && cookie.httpOnly)).map(([name, cookie]) => `${name}=${cookie.value}`).join('; ')
  }

  readonly cookies: CookieNative = { set: (line) => this.#store(line, true), get: () => this.#header(true) }
  readonly runtime = { store: (line: string) => this.#store(line, false), header: () => this.#header(false) }
}
