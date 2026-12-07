switch (acde_sys.argv[0]) {
  case 'throw':
    throw new Error('entry throw')
  case 'reject':
    await Promise.reject(new Error('entry rejection'))
    break
  case 'floating':
    void Promise.reject(new Error('unhandled rejection'))
    break
  case 'timer-throw':
    acde_host.setTimer(5, () => { throw new Error('timer throw') }, true)
    break
  case 'timer-reject':
    acde_host.setTimer(5, () => { void Promise.reject(new Error('timer rejection')) }, true)
    break
  case 'missing-import':
    await import('./missing.mjs')
    break
  case 'caught':
    try { throw new Error('caught') } catch {}
    await Promise.reject(new Error('caught rejection')).catch(() => undefined)
    break
  case 'caught-microtask': {
    const promise = Promise.reject(new Error('caught in the same turn'))
    void Promise.resolve().then(() => promise.catch(() => undefined))
    break
  }
  case 'unref':
    acde_host.setTimer(30_000, () => { throw new Error('unrefed timer ran') }, false)
    break
  case 'explicit':
    acde_sys.exit(42)
    break
  case 'normal':
    await new Promise((resolve) => acde_host.setTimer(5, resolve, true))
    break
}
