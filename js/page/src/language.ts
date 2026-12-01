import type { Env } from './sys/process'

export interface Languages {
  readonly language?: string
  readonly languages?: string[]
}

export class SessionLanguage {
  static of(env: Env, system: readonly string[] = []): Languages {
    const tag = (locale: string) => {
      const base = locale.split(/[.@]/)[0]!.trim()
      if (!base) return null
      if (base === 'C' || base === 'POSIX') return 'en-US'
      return base.replace(/_/g, '-')
    }
    const locales = env['LANGUAGE'] ? env['LANGUAGE'].split(':') : [env['LC_ALL'] || env['LC_MESSAGES'] || env['LANG'] || '']
    const own = locales.map(tag).filter((t): t is string => !!t)
    const list = own.length ? own : system.map((t) => t.trim().replace(/^([a-z]{2,3})-[A-Z][a-z]{3}-([A-Z]{2}|\d{3})$/, '$1-$2')).filter(Boolean)
    const languages = [...new Set(list)]
    return languages.length ? { language: languages[0]!, languages } : { language: 'en-US', languages: ['en-US'] }
  }
}

export interface Strings {
  readonly desktop: string
  readonly open: string
  readonly save: string
  readonly readFolder: string
  readonly writeFolder: string
  readonly noApp: string
  readonly writeFile: string
  readonly writeFileDetail: string
  readonly allow: string
  readonly deny: string
  readonly places: Readonly<Record<string, string>>
}

interface RootLike {
  readonly source?: unknown
  readonly place?: unknown
  readonly label?: unknown
}

export class HostStrings {
  static readonly #EN: Strings = {
    desktop: 'Desktop',
    open: 'Open',
    save: 'Save',
    readFolder: 'Choose a folder to read',
    writeFolder: 'Choose a folder to read and change',
    noApp: 'No app here opens {name}',
    writeFile: 'Let {app} save changes to “{file}”?',
    writeFileDetail: '{app} opened “{file}” to read it. If you allow, it can replace the file with its changes until it closes.',
    allow: 'Allow',
    deny: 'Don’t Allow',
    places: { private: 'App data', desktop: 'Desktop', documents: 'Documents', downloads: 'Downloads', music: 'Music', pictures: 'Pictures', videos: 'Videos' },
  }

  static readonly #ZH: Strings = {
    desktop: '桌面',
    open: '打开',
    save: '保存',
    readFolder: '选择要读取的文件夹',
    writeFolder: '选择要授权读写的文件夹',
    noApp: '这里没有能打开「{name}」的应用',
    writeFile: '允许 {app} 把修改存进“{file}”吗？',
    writeFileDetail: '{app} 打开“{file}”时只能读。允许后，在它关闭前可以用修改后的内容替换这个文件。',
    allow: '允许',
    deny: '不允许',
    places: { private: '应用数据', desktop: '桌面', documents: '文档', downloads: '下载', music: '音乐', pictures: '图片', videos: '视频' },
  }

  static of(language: string | null | undefined): Strings {
    return /^zh(?:-|$)/i.test(language ?? '') ? HostStrings.#ZH : HostStrings.#EN
  }

  static rootLabel(root: RootLike, language: string | null | undefined): string | null {
    const places = HostStrings.of(language).places
    const own = root.source === 'private' || root.source === 'desktop' || root.source === 'downloads'
    const key = root.source === 'place' ? root.place : own ? root.source : null
    return typeof key === 'string' ? (places[key] ?? null) : null
  }

  static roots<T>(roots: T, language: string | null | undefined): T {
    if (!Array.isArray(roots)) return roots
    return roots.map((root: RootLike) => {
      const label = root && typeof root === 'object' ? HostStrings.rootLabel(root, language) : null
      return label ? { ...root, label } : root
    }) as T
  }
}
