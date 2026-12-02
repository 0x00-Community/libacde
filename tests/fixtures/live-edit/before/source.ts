type Sample = { count: number };
export function entry(sample: Sample): number {
  const output: number = sample.count + 1;
  return output;
}
Object.assign(globalThis, { liveEntry: entry });
