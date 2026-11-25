import { host } from '../../core/host'

export class CommandWriter {
  #buf = new Uint8Array(1024)
  #view = new DataView(this.#buf.buffer)
  len = 0

  u8(v: number): this {
    this.#reserve(1)
    this.#buf[this.len++] = v
    return this
  }
  u32(v: number): this {
    this.#reserve(4)
    this.#view.setUint32(this.len, v, true)
    this.len += 4
    return this
  }
  f(v: number): this {
    this.#reserve(4)
    this.#view.setFloat32(this.len, v, true)
    this.len += 4
    return this
  }
  f32(...vs: number[]): this {
    this.#reserve(4 * vs.length)
    for (const v of vs) {
      this.#view.setFloat32(this.len, v, true)
      this.len += 4
    }
    return this
  }
  str(s: string): this {
    const bytes = host.encodeUtf8(s)
    this.#reserve(4 + bytes.length)
    this.#view.setUint32(this.len, bytes.length, true)
    this.#buf.set(bytes, this.len + 4)
    this.len += 4 + bytes.length
    return this
  }
  bytes(b: Uint8Array): this {
    this.#reserve(b.length)
    this.#buf.set(b, this.len)
    this.len += b.length
    return this
  }
  take(): Uint8Array {
    const out = this.#buf.slice(0, this.len)
    this.len = 0
    return out
  }
  #reserve(n: number): void {
    if (this.len + n <= this.#buf.length) return
    const grown = new Uint8Array(Math.max(this.#buf.length * 2, this.len + n))
    grown.set(this.#buf.subarray(0, this.len))
    this.#buf = grown
    this.#view = new DataView(grown.buffer)
  }
}
