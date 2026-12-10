import type { ManagerLink } from '../manager/manager'
import { rect } from '../panels'
import type { LauncherShell } from '../shell'
import { asked, refused, shotData, unsupported, wantsData, type ShotSize } from './calls'

type WindowState = 'normal' | 'minimized' | 'filled' | 'fullscreen'
const STATES: readonly string[] = ['normal', 'minimized', 'filled', 'fullscreen'] satisfies WindowState[]

export interface WindowCallsHost {
  readonly shell: LauncherShell
  readonly manager: ManagerLink | null
  readonly shortcuts: Map<string, [string, string]>
  screenshotTo(options: unknown): Promise<unknown>
  setWallpaper(given: unknown): unknown
}

export function windowsCall(host: WindowCallsHost, method: string, args: unknown[]): unknown {
  const id = Number(args[0])
  const shell = host.shell
  switch (method) {
    case 'close':
      shell.close(id)
      return true
    case 'kill':
      if (shell.kill) shell.kill(id)
      else shell.close(id)
      return true
    case 'focus':
      return shell.focus(id)
    case 'hide':
    case 'show':
      return shell.hide(id, method === 'hide')
    case 'setAside':
      return asked('setAside', shell.setAside?.(id, args[1] === true), 'set_aside (acompositor_window_v1 before version 9')
    case 'setTopmost':
      return asked('setTopmost', shell.setTopmost?.(id, args[1] === true), 'set_topmost (acompositor_window_v1 before version 10')
    case 'requestState':
      if (!STATES.includes(String(args[1]))) throw refused(`no window state ${String(args[1])} (${STATES.join(', ')})`)
      if (!shell.setState) throw unsupported('windows', method)
      return shell.setState(id, String(args[1]) as WindowState)
    case 'screenshot':
      if (typeof args[0] === 'string') return shell.screenshot(args[0])
      if (wantsData(args[0])) return shotData(args[0], (options) => host.screenshotTo(options) as Promise<ShotSize>)
      return host.screenshotTo(args[0])
    case 'animate':
      return shell.animate?.(id, (args[1] ?? {}) as object)
    case 'stats':
      return shell.stats?.() ?? {}
    case 'shortcut':
    case 'unshortcut': {
      const call = method === 'shortcut' ? shell.shortcut : shell.unshortcut
      if (!call) throw unsupported('windows', method)
      const combo = String(args[0])
      const scope = String(args[1] ?? 'desktop')
      const done = call.call(shell, combo, scope, 0)
      if (method === 'shortcut') host.shortcuts.set(`${scope} ${combo}`, [combo, scope])
      else host.shortcuts.delete(`${scope} ${combo}`)
      return done
    }
    case 'place': {
      const [x, y, width, height] = rect(args[1])
      return shell.place(id, x, y, width, height)
    }
    case 'addDesk':
    case 'showDesk':
    case 'removeDesk':
    case 'moveToDesk': {
      const call = shell[method]
      if (!call) throw unsupported('windows', method)
      return (call as (...numbers: number[]) => unknown).call(shell, ...args.map(Number))
    }
    case 'setWallpaper':
      return host.setWallpaper(args[0])
    case 'launch':
      if (host.manager) return host.manager.call('launch', 'start', args)
      break
    case 'invokeMenu':
    case 'answerDialog':
      if (host.manager) return host.manager.call('windows', method, args)
  }
  throw unsupported('windows', method)
}
