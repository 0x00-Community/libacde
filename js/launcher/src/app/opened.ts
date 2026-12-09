import { badRequest, notFound } from '../local/link'

export interface OpenedWindow {
  readonly window: number
  readonly opener: number | null
  readonly launcher: {
    close(force: boolean): Promise<boolean>
    tell(event: Record<string, unknown> & { type: string }): void
  }
}

export interface OpenedHost {
  find(window: number): OpenedWindow | null
  focus(window: number): void
}

export function openedCall(host: OpenedHost, caller: number, args: readonly unknown[]): unknown {
  const [window, op] = args
  const target = typeof window === 'number' ? host.find(window) : null
  if (!target || target.opener !== caller) throw notFound(`window.opened: window ${String(window)} is not one this page opened`)
  switch (op) {
    case 'close':
      void target.launcher.close(false)
      return true
    case 'focus':
      host.focus(target.window)
      return true
    case 'navigate': {
      const url = args[2]
      if (typeof url !== 'string' || !url) throw badRequest('window.opened navigate: the URL is a string')
      target.launcher.tell({ type: 'navigate', url, replace: args[3] === true })
      return true
    }
  }
  throw badRequest(`window.opened: no operation ${String(op)} (close, focus, navigate)`)
}

export function openedGone(gone: OpenedWindow, opener: OpenedWindow | null): void {
  if (opener && gone.window !== 0) opener.launcher.tell({ type: 'openedclosed', window: gone.window })
}
