switch (acde_sys.argv[0]) {
  case 'throw':
    throw new Error('synchronous entry failure')
  case 'reject':
    await Promise.reject(new Error('entry await rejected'))
    break
  case 'syntax':
    await import('./invalid-syntax.mjs')
    break
  case 'unhandled':
    void Promise.reject(new Error('independent rejection'))
    break
  case 'timer-throw':
    acde_host.setTimer(1, () => { throw new Error('timer failure') }, true)
    break
  case 'timer-reject':
    acde_host.setTimer(1, () => { void Promise.reject(new Error('timer rejection')) }, true)
    break
  case 'caught':
    await Promise.reject(new Error('handled')).catch(() => undefined)
    break
  case 'caught-microtask': {
    const promise = Promise.reject(new Error('handled in the same turn'))
    void Promise.resolve().then(() => promise.catch(() => undefined))
    break
  }
  case 'exit':
    acde_sys.exit(42)
    break
  case 'timer-exit':
    acde_host.setTimer(1, () => acde_sys.exit(42), true)
    break
  case 'normal':
    await Promise.resolve('ok')
    break
}
