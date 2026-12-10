import { MESSAGE_BOX, Manifest, type AppManifest } from '@acde/api/manifest'
import type { FileFilter } from '../../../page/src/sys/natives'
import { sys } from '../../../page/src/sys/natives'
import type { BackendHost } from './backend'

type Fault = Error & { status?: number; code?: string }

const fault = (status: number, code: string, message: string): Fault => Object.assign(new Error(message), { status, code })

export const PATHS_REFUSED = 'acde:fs choose gives host paths: the app declares capabilities.fs.paths (only an app with a backend may)'

export function mayChoose(app: AppManifest | undefined): void {
  if (!app || !Manifest.paths(app)) throw fault(403, 'forbidden', PATHS_REFUSED)
}

export type ChooseKind = 'open' | 'save' | 'folder'

export interface Choice {
  readonly kind: ChooseKind
  readonly title: string
  readonly multiple: boolean
  readonly filters: readonly FileFilter[]
  readonly name: string
}

export interface MessageBox {
  readonly type: 'none' | 'info' | 'error' | 'question' | 'warning'
  readonly title: string
  readonly message: string
  readonly detail: string
  readonly buttons: readonly string[]
  readonly defaultId: number
  readonly cancelId: number
  readonly checkboxLabel: string
  readonly checkboxChecked: boolean
}

export interface WindowAsk {
  readonly request: Readonly<Record<string, unknown>> | null
  readonly options: Readonly<Record<string, unknown>>
}

export interface BackendCallsSide {
  app(): AppManifest | undefined
  choose(choice: Choice): Promise<unknown> | unknown
  messageBox?(box: MessageBox): Promise<unknown> | unknown
  open?(ask: WindowAsk): Promise<unknown> | unknown
  started?(): void
  ended?(): void
}

const text = (value: unknown, what: string, max = 4096): string => {
  if (value === undefined || value === null) return ''
  if (typeof value !== 'string' || value.length > max) throw fault(400, 'bad_request', `${what} is a string of at most ${max} characters`)
  return value
}

const strings = (value: unknown, what: string): string[] => {
  if (value === undefined) return []
  if (!Array.isArray(value) || value.length > 64) throw fault(400, 'bad_request', `${what} is a list of at most 64 strings`)
  return value.map((item, at) => text(item, `${what}[${at}]`, 256))
}

const label = (value: unknown, what: string, [min, max]: readonly [number, number]): string => {
  const length = typeof value === 'string' ? [...value].length : -1
  if (length < min || length > max) throw fault(400, 'bad_request', `${what} is a string of ${min} to ${max} characters`)
  return value as string
}

const bounded = (value: unknown, what: string): string => {
  const given = text(value, what, MESSAGE_BOX.TEXT_BYTES)
  const bytes = new globalThis.TextEncoder().encode(given).length
  if (bytes > MESSAGE_BOX.TEXT_BYTES) throw fault(400, 'bad_request', `${what} is over ${MESSAGE_BOX.TEXT_BYTES} bytes`)
  return given
}

const buttons = (value: unknown): string[] => {
  if (value === undefined) return ['OK']
  const [min, max] = MESSAGE_BOX.BUTTONS
  if (!Array.isArray(value) || value.length < min || value.length > max) {
    throw fault(400, 'bad_request', `messageBox: buttons is a list of ${min} to ${max} labels`)
  }
  return value.map((item, at) => label(item, `messageBox: buttons[${at}]`, MESSAGE_BOX.BUTTON_LABEL))
}

const record = (value: unknown, what: string): Record<string, unknown> | null => {
  if (value === undefined || value === null) return null
  if (typeof value !== 'object' || Array.isArray(value)) throw fault(400, 'bad_request', `${what} is an object`)
  return value as Record<string, unknown>
}

export const BackendCallArgs = {
  choice(args: Readonly<Record<string, unknown>>): Choice {
    const kind = args['kind']
    if (kind !== 'open' && kind !== 'save' && kind !== 'folder') throw fault(400, 'bad_request', 'choose: kind is open, save or folder')
    const filters = args['filters'] === undefined ? [] : args['filters']
    if (!Array.isArray(filters) || filters.length > 64) throw fault(400, 'bad_request', 'choose: filters is a list of at most 64 {name, globs, mimes}')
    return {
      kind,
      title: text(args['title'], 'choose: title', 1024),
      multiple: args['multiple'] === true,
      name: text(args['name'], 'choose: name', 1024),
      filters: filters.map((given, at) => {
        const filter = record(given, `choose: filters[${at}]`) ?? {}
        return { name: text(filter['name'], `choose: filters[${at}].name`, 256), globs: strings(filter['globs'], `choose: filters[${at}].globs`), mimes: strings(filter['mimes'], `choose: filters[${at}].mimes`) }
      }),
    }
  },

  messageBox(args: Readonly<Record<string, unknown>>): MessageBox {
    const types = ['none', 'info', 'error', 'question', 'warning'] as const
    const type = types.find((name) => name === args['type']) ?? 'none'
    const shown = buttons(args['buttons'])
    const given = args['checkboxLabel']
    const checkboxLabel = given === undefined || given === '' ? '' : label(given, 'messageBox: checkboxLabel', MESSAGE_BOX.CHECKBOX_LABEL)
    const index = (value: unknown, fallback: number) => (Number.isInteger(value) && (value as number) >= 0 && (value as number) < shown.length ? (value as number) : fallback)
    return {
      type,
      title: text(args['title'], 'messageBox: title'),
      message: bounded(args['message'], 'messageBox: message'),
      detail: bounded(args['detail'], 'messageBox: detail'),
      buttons: shown,
      defaultId: index(args['defaultId'], 0),
      cancelId: index(args['cancelId'], shown.length - 1),
      checkboxLabel,
      checkboxChecked: args['checkboxChecked'] === true,
    }
  },

  window(args: Readonly<Record<string, unknown>>): WindowAsk {
    return { request: record(args['request'], 'open: request'), options: record(args['options'], 'open: options') ?? {} }
  },
}

export class BackendCallsHost implements BackendHost {
  readonly #side: BackendCallsSide

  constructor(side: BackendCallsSide) {
    this.#side = side
  }

  call(name: string, args: Readonly<Record<string, unknown>>): unknown {
    const side = this.#side
    switch (name) {
      case 'choose':
        mayChoose(side.app())
        return side.choose(BackendCallArgs.choice(args))
      case 'messageBox':
        if (!side.messageBox) throw fault(501, 'unsupported', 'messageBox: this session shows no message boxes for a backend')
        return side.messageBox(BackendCallArgs.messageBox(args))
      case 'open':
        if (!side.open) throw fault(501, 'unsupported', 'open: this session opens no windows for a backend (a single-app session has one window)')
        return side.open(BackendCallArgs.window(args))
    }
    throw fault(501, 'unsupported', `${name}: not a call a backend makes`)
  }

  started(): void {
    this.#side.started?.()
  }

  ended(): void {
    this.#side.ended?.()
  }
}

export function hostChoose(choice: Choice): Promise<unknown> {
  const pick = sys().pickPaths
  if (!pick) return Promise.reject(fault(501, 'unsupported', 'choose: this session has no file chooser'))
  return pick(choice.kind, choice.title, choice.multiple, choice.filters, choice.name)
}

export async function hostMessageBox(box: MessageBox): Promise<unknown> {
  const answer = await sys().messageBox?.(box)
  if (!answer) throw fault(501, 'unsupported', 'messageBox: this host shows no message boxes')
  return answer
}

export interface DialogAsker {
  call(service: string, method: string, args: readonly unknown[]): Promise<unknown>
}

export function sessionMessageBox(session: DialogAsker): (box: MessageBox) => Promise<unknown> {
  return async (box) => {
    const asked = {
      kind: 'message',
      icon: box.type,
      message: box.message,
      ...(box.detail && { detail: box.detail }),
      buttons: box.buttons.map((label, at) => ({ id: `b${at}`, label })),
      defaultButton: `b${box.defaultId}`,
      cancelButton: `b${box.cancelId}`,
      ...(box.checkboxLabel && { checkboxes: [{ id: 'checkbox', label: box.checkboxLabel, checked: box.checkboxChecked }] }),
    }
    const answer = (await session.call('window', 'dialog', [asked])) as { button?: unknown; checked?: Readonly<Record<string, unknown>> } | null
    const at = typeof answer?.button === 'string' && /^b\d+$/.test(answer.button) ? Number(answer.button.slice(1)) : -1
    if (at < 0 || at >= box.buttons.length) throw fault(502, 'bad_answer', 'messageBox: the session answered with no button of this box')
    return { response: at, checkboxChecked: answer!.checked?.['checkbox'] === true }
  }
}
