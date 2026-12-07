switch (acde_sys.argv[0]) {
  case 'throw':
    throw new Error('synchronous entry failure')
  case 'reject':
    await Promise.reject(new Error('entry await rejected'))
    break
  case 'syntax':
    await import('./invalid-syntax.mjs')
    break
  case 'caught':
    await Promise.reject(new Error('handled')).catch(() => undefined)
    break
  case 'exit':
    acde_sys.exit(42)
    break
  case 'normal':
    await Promise.resolve('ok')
    break
}
