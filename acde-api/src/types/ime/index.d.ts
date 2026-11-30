export type ImeEntryKind = 'word' | 'bigram' | 'phrase' | 'hotword'

export interface ImeCounts {
  readonly words: number
  readonly bigrams: number
  readonly phrases: number
  readonly hotwords: number
}

export type ImeLayout = 'horizontal' | 'vertical'

export type ImeChoice = 'acdes' | 'fcitx5' | 'none'

export type ImeMode = 'chinese' | 'english'

export interface ImeInputMethod {
  readonly kind: ImeChoice | 'custom'
  readonly running: boolean
  readonly available: readonly ImeChoice[]
  readonly mode?: ImeMode
}

export type ImeRerank = 'auto' | 'on' | 'off'

export interface ImeTier {
  readonly level: 'cpu' | 'weak' | 'missing'
  readonly cores: number
  readonly memoryMb: number
  readonly vectors: boolean
  readonly npu: string | null
  readonly model: string | null
}

export interface ImeState {
  readonly paused: boolean
  readonly layout: ImeLayout
  readonly inputMethod: ImeInputMethod
  readonly voiceKey: string | null
  readonly rerank: ImeRerank
  readonly tier: ImeTier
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
  readonly layout: ImeLayout
  readonly inputMethod: ImeInputMethod
  readonly voiceKey: string | null
  readonly rerank: ImeRerank
  readonly tier: ImeTier
}

export interface AcdeIme {
  state(): Promise<ImeState>
  inputMethod(): Promise<ImeInputMethod>
  list(options: ImeListOptions): Promise<ImeList>
  remove(ids: readonly string[]): Promise<{ removed: number }>
  clear(kinds?: readonly ImeEntryKind[]): Promise<{ removed: number }>
  setLearning(paused: boolean): Promise<{ paused: boolean }>
  setLayout(layout: ImeLayout): Promise<void>
  setVoiceKey(key: string | null): Promise<void>
  setInputMethod(kind: ImeChoice): Promise<void>
  setMode(mode: ImeMode): Promise<void>
  setRerank(mode: ImeRerank): Promise<{ layout: ImeLayout; voiceKey: string | null; rerank: ImeRerank; tier: ImeTier }>
  export(): Promise<ImeExport>
  importRime(options?: { readonly dir?: string }): Promise<{ words: number; skipped: number }>
  hotwords(): Promise<{ hotwords: ImeHotword[] }>
  setHotwords(list: readonly string[]): Promise<{ hotwords: ImeHotword[] }>
  on(type: 'changed', handler: (event: ImeChangedEvent) => void): () => boolean
}

export interface ImeLookShadow {
  readonly color?: string
  readonly blur?: number
  readonly y?: number
}

export interface ImeLook {
  readonly surface?: string
  readonly line?: string
  readonly divider?: string
  readonly shadow?: ImeLookShadow
  readonly blur?: number
  readonly text?: string
  readonly textMuted?: string
  readonly textDisabled?: string
  readonly accent?: string
  readonly onAccent?: string
  readonly hover?: string
  readonly danger?: string
  readonly gradient?: readonly [string, string]
  readonly radius?: { readonly panel?: number; readonly item?: number; readonly small?: number }
  readonly font?: { readonly candidate?: number; readonly body?: number; readonly small?: number }
  readonly rowHeight?: number
  readonly buttonHeight?: number
  readonly space?: number
  readonly fonts?: { readonly text?: string; readonly digits?: string }
}
