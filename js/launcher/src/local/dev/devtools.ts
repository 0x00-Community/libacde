import type { NativeDevTools, NativeDevToolsTarget } from '../../dev/devtools'

export class SessionDevTools {
  readonly #native: NativeDevTools | undefined
  readonly #targets = new Map<number, readonly NativeDevToolsTarget[]>()

  constructor(native: NativeDevTools | undefined) {
    this.#native = native
  }

  for(peer: number): NativeDevTools | undefined {
    const native = this.#native
    if (!native) return undefined
    return {
      open: () => native.open(),
      targets: (targets) => {
        if (targets.length) this.#targets.set(peer, targets)
        else this.#targets.delete(peer)
        this.#publish()
      },
      ...(native.reloading && { reloading: (web: string) => native.reloading!(web) }),
    }
  }

  forget(peer: number): void {
    if (this.#targets.delete(peer)) this.#publish()
  }

  #publish(): void {
    this.#native?.targets([...this.#targets.values()].flat())
  }
}
