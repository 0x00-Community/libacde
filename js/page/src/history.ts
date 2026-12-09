import type { SessionHandoff } from '@acde/dom'

type Handed = SessionHandoff['entries'][number]

const TYPES = new Set(['push', 'replace', 'reload', 'traverse'])

export class SessionHistory {
  static readonly MAX_ENTRIES = 50

  static kept(value: unknown): SessionHandoff | null {
    if (typeof value !== 'object' || value === null) return null
    const given = value as { entries?: unknown; index?: unknown; type?: unknown; from?: unknown }
    if (!Array.isArray(given.entries) || typeof given.index !== 'number' || !Number.isInteger(given.index) || !TYPES.has(String(given.type))) return null
    const entries = given.entries.map((e) => SessionHistory.#entry(e))
    if (entries.some((e) => e === null) || given.index < 0 || given.index >= entries.length) return null
    const from = given.from === null || given.from === undefined ? null : SessionHistory.#entry(given.from)
    const drop = Math.max(0, entries.length - SessionHistory.MAX_ENTRIES)
    const index = given.index - drop
    if (index < 0) return null
    return { entries: (entries as Handed[]).slice(drop), index, type: given.type as SessionHandoff['type'], from }
  }

  static #entry(value: unknown): Handed | null {
    if (typeof value !== 'object' || value === null) return null
    const e = value as Record<string, unknown>
    const text = (v: unknown) => typeof v === 'string'
    const bytes = (v: unknown) => v === null || v === undefined || typeof v === 'string'
    if (!text(e['url']) || !text(e['key']) || !text(e['id']) || !text(e['doc']) || !bytes(e['classic']) || !bytes(e['state'])) return null
    const resource = SessionHistory.#resource(e['resource'])
    if (resource === undefined) return null
    const scroll = Array.isArray(e['scroll']) && e['scroll'].length === 2 && e['scroll'].every((n) => typeof n === 'number' && Number.isFinite(n)) ? ([e['scroll'][0], e['scroll'][1]] as const) : null
    return {
      url: e['url'] as string,
      key: e['key'] as string,
      id: e['id'] as string,
      doc: e['doc'] as string,
      classic: (e['classic'] as string | null | undefined) ?? null,
      state: (e['state'] as string | null | undefined) ?? null,
      scroll,
      resource,
    }
  }

  static #resource(value: unknown): Handed['resource'] | undefined {
    if (value === null || value === undefined) return null
    if (typeof value !== 'object') return undefined
    const { body, type } = value as Record<string, unknown>
    return typeof body === 'string' && typeof type === 'string' ? { body, type } : undefined
  }
}
