export function acceptLanguage(languages: readonly string[]): string {
  const base = (tag: string) => tag.split('-')[0]!.toLowerCase()
  const tags = languages.flatMap((tag, i) => {
    const own = base(tag)
    const lastOfItsLanguage = languages.findLastIndex((t) => base(t) === own) === i
    const listed = languages.some((t) => t.toLowerCase() === own)
    return lastOfItsLanguage && !listed ? [tag, own] : [tag]
  })
  return tags.map((tag, i) => (i ? `${tag};q=${Math.max(0.1, 1 - i * 0.1).toFixed(1)}` : tag)).join(',')
}
