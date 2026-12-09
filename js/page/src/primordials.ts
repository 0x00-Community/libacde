const { apply, setPrototypeOf } = Reflect

export function callOn<A extends unknown[], R>(target: object, method: (...args: A) => R, ...args: A): R {
  return apply(method, target, args) as R
}

export function bare<T extends object>(object: T): T {
  setPrototypeOf(object, null)
  return object
}
