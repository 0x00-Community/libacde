import type { StoragePlace } from '../../../page/src/contract'

export interface StorageNatives {
  holdStorage?(place: StoragePlace): number
  releaseStorage?(id: number): boolean
}

export class StorageHold {
  readonly #natives: () => StorageNatives
  #held: { readonly id: number; readonly place: StoragePlace } | null = null

  constructor(natives: () => StorageNatives) {
    this.#natives = natives
  }

  hold(place: StoragePlace | null | undefined): void {
    if (place && this.#held && StorageHold.same(place, this.#held.place)) return
    const natives = this.#natives()
    const id = place && natives.holdStorage ? natives.holdStorage(place) : null
    this.release()
    if (place && id !== null) this.#held = { id, place: { key: place.key, dir: place.dir, legacy: place.legacy } }
  }

  release(): void {
    const held = this.#held
    this.#held = null
    if (held) this.#natives().releaseStorage?.(held.id)
  }

  static same(a: StoragePlace, b: StoragePlace): boolean {
    return a.key === b.key && (a.dir ?? null) === (b.dir ?? null) && (a.legacy ?? null) === (b.legacy ?? null)
  }
}
