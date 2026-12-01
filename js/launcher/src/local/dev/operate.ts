import type { ActionResult, Caller } from '@acde/api'
import type { ManagerEvent } from '../../manager/manager'
import { badRequest } from '../link'

export const HANDLER_WAIT_MS = 10_000

const TAKES = 'action takes {app, action, args?, call} or {cancel: call}'

export interface ActionPage {
  push(event: ManagerEvent): void
}

export interface OperateHost {
  declares(app: string, action: string): boolean
  page(app: string): ActionPage
}

export type ActionUpdate = { readonly kind: 'pending' } | { readonly kind: 'progress'; readonly done: number; readonly text?: string }

export type HostAnswer = ActionResult & { readonly approved: false }

interface Call {
  readonly tag: string
  readonly app: string
  readonly page: ActionPage
  readonly update: (update: ActionUpdate) => void
  readonly answer: (result: ActionResult) => void
  waiting: ReturnType<typeof setTimeout> | null
}

const failed = (code: string, message: string): ActionResult => ({ error: { code, message } })

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

export function resultOf(given: unknown): ActionResult {
  if (!isObject(given)) return failed('bad_result', 'the page answered neither {ok, output} nor {error: {code, message}}')
  if (given['ok'] === true) return given['output'] === undefined ? { ok: true } : { ok: true, output: given['output'] }
  const error = given['error']
  if (isObject(error) && typeof error['code'] === 'string' && typeof error['message'] === 'string') return failed(error['code'], error['message'])
  return failed('bad_result', 'the page answered neither {ok, output} nor {error: {code, message}}')
}

export class HostOperations {
  readonly #host: OperateHost
  readonly #waitMs: number
  readonly #calls = new Map<string, Call>()
  #next = 0

  constructor(host: OperateHost, waitMs = HANDLER_WAIT_MS) {
    this.#host = host
    this.#waitMs = waitMs
  }

  async request(given: Readonly<Record<string, unknown>>, update: (update: ActionUpdate) => void): Promise<unknown> {
    if (given['cancel'] !== undefined) return { cancelled: this.cancel(String(given['cancel'])) }
    const { app, action, args, call } = given
    const named = (value: unknown): value is string => typeof value === 'string' && value !== ''
    if (!named(app) || !named(action) || !named(call)) throw badRequest(TAKES)
    if (args !== undefined && args !== null && !isObject(args)) throw badRequest(`${TAKES}: args is an object`)
    if ([...this.#calls.values()].some((c) => c.tag === call)) throw badRequest(`action: call ${call} is already running`)
    if (!this.#host.declares(app, action)) return { ...failed('no_action', `${app} declares no action ${action}`), approved: false } satisfies HostAnswer
    const result = await this.#hand({ app, action, args: args ?? {}, tag: call }, update)
    return { ...result, approved: false } satisfies HostAnswer
  }

  #hand(asked: { app: string; action: string; args: Record<string, unknown>; tag: string }, update: Call['update']): Promise<ActionResult> {
    const { app, action, args, tag } = asked
    let page: ActionPage
    try {
      page = this.#host.page(app)
    } catch (error) {
      return Promise.resolve(failed('failed', `${app} did not start: ${(error as Error).message}`))
    }
    const id = `op-${++this.#next}`
    const caller: Caller = { id: 'acdev', session: 'host', run: tag }
    return new Promise((answer) => {
      const late = () => this.#end(id, failed('no_handler', `${app} registered no handler for ${action} within ${this.#waitMs / 1000} s`), true)
      this.#calls.set(id, { tag, app, page, update, answer, waiting: setTimeout(late, this.#waitMs) })
      page.push({ type: 'operate', id, name: action, args, caller })
    })
  }

  event(page: ActionPage, given: unknown): void {
    if (!isObject(given) || typeof given['id'] !== 'string') return
    const id = given['id']
    const call = this.#calls.get(id)
    if (!call || call.page !== page) return
    if (given['type'] === 'pending') {
      if (call.waiting) clearTimeout(call.waiting)
      call.waiting = null
      call.update({ kind: 'pending' })
    } else if (given['type'] === 'progress' && typeof given['done'] === 'number') {
      call.update({ kind: 'progress', done: given['done'], ...(typeof given['text'] === 'string' && { text: given['text'] }) })
    } else if (given['type'] === 'result') {
      this.#end(id, resultOf(given['result']), false)
    }
  }

  cancel(tag: string): boolean {
    const found = [...this.#calls].find(([, call]) => call.tag === tag)
    if (found) this.#end(found[0], failed('cancelled', 'the caller cancelled it'), true)
    return found !== undefined
  }

  gone(page: ActionPage): void {
    for (const [id, call] of [...this.#calls].filter(([, c]) => c.page === page)) {
      this.#end(id, failed('failed', `${call.app} closed before it answered`), false)
    }
  }

  #end(id: string, result: ActionResult, tellPage: boolean): void {
    const call = this.#calls.get(id)
    if (!call) return
    this.#calls.delete(id)
    if (call.waiting) clearTimeout(call.waiting)
    if (tellPage) call.page.push({ type: 'cancel', id })
    call.answer(result)
  }
}
