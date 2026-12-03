declare module 'acde:backend' {
  export const info: Readonly<{
    id: string
    entry: string
    port: number
    os: string
    arch: string
    pid: number
    packageRoot: string
    dataDir: string
    env: Readonly<Record<string, string>>
  }>
  export const signal: AbortSignal
  export const data: Readonly<{
    readFile(path: string): Promise<Uint8Array>
    writeFile(path: string, bytes: Uint8Array): Promise<void>
    mkdir(path: string): Promise<void>
    list(path?: string): Promise<string[]>
  }>
  export function exit(code?: number): void
  export interface WorkerExit {
    readonly code: number | null
    readonly signal: number | null
  }
  export interface Worker {
    readonly pid: number
    readonly exited: Promise<WorkerExit>
    write(bytes: Uint8Array): Promise<void>
    closeStdin(): Promise<void>
    terminate(): void
  }
  export interface WorkerEvents {
    readonly stdout: (bytes: Uint8Array) => void
    readonly stderr?: (bytes: Uint8Array) => void
    readonly error?: (error: Error) => void
  }
  export function spawnWorker(url: URL | string, args: readonly string[], events: WorkerEvents): Worker
  export function call(name: string, args?: Readonly<Record<string, unknown>>): Promise<unknown>
}
