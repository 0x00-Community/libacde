import { sys } from './natives'

export type Env = Record<string, string | undefined>

let env: Env | null = null

export const process = {
  get env(): Env {
    return (env ??= sys().env())
  },
  get argv(): readonly string[] {
    return sys().argv
  },
  get platform(): string {
    return sys().platform
  },
  get pid(): number {
    return sys().pid
  },
  getuid(): number {
    return sys().getuid()
  },
  stdout: { write: (text: string): boolean => (sys().stdout(text), true) },
  stderr: { write: (text: string): boolean => (sys().stderr(text), true) },
}
