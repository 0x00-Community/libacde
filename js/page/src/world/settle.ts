const ERRORS: ReadonlyMap<string, ErrorConstructor> = new Map([
  ['TypeError', TypeError], ['RangeError', RangeError], ['SyntaxError', SyntaxError],
  ['ReferenceError', ReferenceError], ['EvalError', EvalError], ['URIError', URIError],
])

export function worldFailure(error: unknown): Error {
  let message = 'the isolated world failed'
  let stack: string | undefined
  let name = 'Error'
  if (typeof error === 'string') message = error
  else if (error !== null && typeof error === 'object') {
    try {
      const given = error as { message?: unknown; stack?: unknown; name?: unknown }
      if (typeof given.message === 'string') message = given.message
      if (typeof given.stack === 'string') stack = given.stack
      if (typeof given.name === 'string') name = given.name
    } catch {}
  }
  const Made = ERRORS.get(name) ?? Error
  const made = new Made(message)
  if (stack) made.stack = stack
  return made
}

export function settle<T, R>(given: PromiseLike<T>, keep: (value: T) => R): Promise<R> {
  return new Promise<R>((resolve, reject) => {
    given.then(
      (value) => resolve(keep(value)),
      (error) => reject(worldFailure(error)),
    )
  })
}
