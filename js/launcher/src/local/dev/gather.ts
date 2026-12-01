import { process } from '../../../../page/src/sys/process'

const WEBS_MS = 1500

export interface GatheredPage {
  readonly web: string
  readonly window: number
  readonly peer: { readonly id: number }
  readonly app: { readonly app: { readonly id: string } } | null
  readonly launcher: { devAnswer(request: Record<string, unknown>): Promise<unknown> }
}

export async function gatherWebs(pages: readonly GatheredPage[]): Promise<unknown> {
  const answers = await Promise.all(pages.map(async (r) => {
    const late = new Promise<null>((done) => setTimeout(() => done(null), WEBS_MS))
    const answer = (await Promise.race([r.launcher.devAnswer({ op: 'webs' }).catch(() => null), late])) as { webs?: object[] } | null
    if (answer?.webs) return answer.webs
    return [{ name: r.web, app: r.app?.app.id ?? null, kind: r.app ? 'app' : 'desktop', window: r.window, title: null, stalled: true }]
  }))
  return { webs: answers.flat() }
}

export async function gatherPages(pages: readonly GatheredPage[], request: Record<string, unknown>): Promise<unknown> {
  const { pages: _pages, since, ...rest } = request
  const answered = await Promise.all(pages.map(async (r) => {
    const key = `${r.app?.app.id ?? 'desktop'}:${process.pid}#${r.peer.id}`
    const mark = since && typeof since === 'object' ? (since as Record<string, unknown>)[key] : undefined
    try {
      const answer = (await r.launcher.devAnswer({ ...rest, ...(typeof mark === 'number' && { since: mark }) })) as Record<string, unknown>
      return { key, app: r.app?.app.id ?? null, pid: process.pid, ...answer }
    } catch (error) {
      return { key, app: r.app?.app.id ?? null, pid: process.pid, error: (error as Error).message }
    }
  }))
  return { pages: answered }
}
