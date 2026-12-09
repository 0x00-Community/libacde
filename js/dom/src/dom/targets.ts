import { host } from '../core/host'
import { transientActivation } from './activation'
import { env } from './env'
import { allows, namedFrame, navigateFrame, type HTMLIFrameElement } from './iframe/element'

export type Navigable =
  | { readonly kind: 'self' }
  | { readonly kind: 'ancestor'; readonly target: '_parent' | '_top' }
  | { readonly kind: 'frame'; readonly frame: HTMLIFrameElement }
  | { readonly kind: 'other'; readonly target: string }

export function chooseNavigable(target: string, url: string): Navigable | null {
  const where = target.trim().toLowerCase()
  if (!where || where === '_self') return { kind: 'self' }
  if (where === '_parent' || where === '_top') {
    if (env.parent === null) return { kind: 'self' }
    if (where === '_parent' && env.parent === 'frame' && env.sandbox !== null) {
      return blocked(`navigating the parent frame to ${url.slice(0, 120)}: a sandboxed frame may navigate only itself, its own frames and the top window`)
    }
    if ((where === '_top' || env.parent === 'top') && !topNavigationAllowed()) {
      return blocked(`navigating the top window to ${url.slice(0, 120)}: the frame is sandboxed without 'allow-top-navigation' (or 'allow-top-navigation-by-user-activation' and a user activation)`)
    }
    return { kind: 'ancestor', target: where }
  }
  const frame = where === '_blank' ? null : namedFrame(target)
  if (frame) return { kind: 'frame', frame }
  if (!allows(env.sandbox, 'allow-popups')) return blocked(`opening ${url.slice(0, 120)} in a new window: the frame is sandboxed without 'allow-popups'`)
  return { kind: 'other', target }
}

export function navigateChosen(chosen: Exclude<Navigable, { kind: 'self' }>, url: string): void {
  if (chosen.kind === 'frame') navigateFrame(chosen.frame, url)
  else env.navigate(url, chosen.target)
}

function topNavigationAllowed(): boolean {
  return allows(env.sandbox, 'allow-top-navigation') || (allows(env.sandbox, 'allow-top-navigation-by-user-activation') && transientActivation())
}

function blocked(what: string): null {
  host.print(1, `acde-dom: blocked ${what}`)
  return null
}
