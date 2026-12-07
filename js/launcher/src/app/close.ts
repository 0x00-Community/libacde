export class BeforeClose {
  #pending: { result: Promise<boolean>; finish: (allow: boolean) => void } | null = null

  wait(ask: () => Promise<unknown>, timeoutMs: number): Promise<boolean> {
    if (this.#pending) return this.#pending.result

    let settle!: (allow: boolean) => void
    const result = new Promise<boolean>((resolve) => { settle = resolve })
    const finish = (allow: boolean) => {
      if (this.#pending?.finish !== finish) return
      clearTimeout(timer)
      this.#pending = null
      settle(allow)
    }
    const timer = setTimeout(() => finish(true), timeoutMs)
    this.#pending = { result, finish }
    void Promise.resolve().then(ask).then((answer) => finish(answer !== false), () => finish(true))
    return result
  }

  cancel(): void {
    this.#pending?.finish(false)
  }
}
