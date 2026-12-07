const { setTimer, clearTimer } = globalThis.acde_host
const { exit } = globalThis.acde_sys
const cancelled = setTimer(50, () => exit(91), true)
clearTimer(cancelled)
setTimer(500, () => exit(92), false)
async function settle() {
  for (let i = 0; i < 2; i++) {
    await new Promise((resolve) => setTimer(40, resolve, true))
    await Promise.resolve(i)
  }
}
async function run() {
  for (const test of [() => settle()]) await test()
}
await run()
exit(42)
