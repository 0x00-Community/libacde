export function packageResources(dir: string, assets: unknown): { prefix: string; dirs: string[] }[] {
  const entries = Object.entries((assets ?? {}) as Record<string, unknown>)
  const listed = entries
    .filter(([prefix, dirs]) => prefix.startsWith('/') && prefix.endsWith('/') && Array.isArray(dirs))
    .map(([prefix, dirs]) => ({ prefix, dirs: (dirs as string[]).map((d) => `${dir}/${d}/`) }))
  return listed.some((r) => r.prefix === '/') ? listed : [...listed, { prefix: '/', dirs: [`${dir}/`] }]
}
