/**
 * A page's reload (location.reload, F5, the dev reload) starts a lifetime "window" backend again with the page; a
 * same-origin navigation (location.href = '/', a link) only loads another page of the same app, so the backend it
 * talks to stays. A loading page that navigates once its backend is ready would otherwise restart that backend, get
 * the loading page again, and loop.
 */
export function restartsBackend(navigation: boolean, keepsOnReload: boolean): boolean {
  return !navigation && !keepsOnReload
}

/** The page's second reload argument says a navigation ({navigation: true}); anything else is a reload. */
export function navigated(given: unknown): boolean {
  return typeof given === 'object' && given !== null && (given as { navigation?: unknown }).navigation === true
}
