export type ImeEntryKind = 'word' | 'bigram' | 'phrase' | 'hotword'

export interface ImeCounts {
  readonly words: number
  readonly bigrams: number
  readonly phrases: number
  readonly hotwords: number
}

export interface ImeState {
  readonly paused: boolean
  readonly counts: ImeCounts
  readonly bytes: number
  readonly importedAt: number | null
  readonly version: number
}

export interface ImeListOptions {
  readonly kind: ImeEntryKind
  readonly query?: string
  readonly sort?: 'count' | 'recent' | 'text'
  readonly cursor?: string
  readonly limit?: number
}

export interface ImeEntry {
  readonly id: string
  readonly kind: ImeEntryKind
  readonly text: string
  readonly code?: string
  readonly prev?: string
  readonly count: number
  readonly lastUsed: number
  readonly source: 'learned' | 'imported' | 'user' | 'lexicon'
}

export interface ImeList {
  readonly items: ImeEntry[]
  readonly next: string | null
  readonly total: number
}

export interface ImeHotword {
  readonly text: string
  readonly source: 'user' | 'lexicon'
}

export interface ImeExport {
  readonly format: 'dopame-ime-export'
  readonly version: 1
  readonly exportedAt: number
  readonly words: unknown[]
  readonly bigrams: unknown[]
  readonly phrases: unknown[]
  readonly hotwords: unknown[]
}

export interface ImeChangedEvent {
  readonly type: 'imechanged'
  readonly counts: ImeCounts
  readonly paused: boolean
}

export interface AcdeIme {
  state(): Promise<ImeState>
  list(options: ImeListOptions): Promise<ImeList>
  remove(ids: readonly string[]): Promise<{ removed: number }>
  clear(kinds?: readonly ImeEntryKind[]): Promise<{ removed: number }>
  setLearning(paused: boolean): Promise<{ paused: boolean }>
  export(): Promise<ImeExport>
  importRime(options?: { readonly dir?: string }): Promise<{ words: number; skipped: number }>
  hotwords(): Promise<{ hotwords: ImeHotword[] }>
  setHotwords(list: readonly string[]): Promise<{ hotwords: ImeHotword[] }>
  on(type: 'changed', handler: (event: ImeChangedEvent) => void): () => boolean
}
