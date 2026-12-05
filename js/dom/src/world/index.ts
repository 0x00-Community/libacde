import type { HostNative } from '../native'
import { installCore } from '../core'
import { installBackendTransport, type BackendTransport } from '../core/backend'
import { setReport } from '../core/host'
import { globalMembers, globals } from '../core/host'
import { fetch, moduleBytes, moduleSource, net, Request, Response } from '../core/net'
import { EventSource } from '../core/net/eventsource'
import { Headers } from '../core/net/headers'
import { WebSocket } from '../core/net/websocket'
import { XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload } from '../core/net/xhr'
import {
  CompressionStream,
  DecompressionStream,
  ReadableStream,
  ReadableStreamDefaultController,
  ReadableStreamDefaultReader,
  TextDecoderStream,
  TextEncoderStream,
  TransformStream,
  TransformStreamDefaultController,
  WritableStream,
  WritableStreamDefaultController,
  WritableStreamDefaultWriter,
} from '../core/streams'
import { objectUrlOrigin } from '../core/url'

export interface WorldScopeOptions {
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly backendPort: number | null
  readonly url: () => string
  readonly origin: string
  readonly report: (error: unknown) => void
}

export const WORLD_OWN = [
  'console', 'performance', 'crypto', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'queueMicrotask', 'structuredClone',
  'reportError', 'atob', 'btoa', 'URL', 'URLSearchParams', 'TextEncoder', 'TextDecoder', 'Crypto', 'SubtleCrypto', 'AbortController', 'AbortSignal',
  'DOMException', 'Blob', 'File', 'FileReader', 'MessageChannel', 'MessagePort', 'BroadcastChannel',
  'fetch', 'Headers', 'Request', 'Response', 'XMLHttpRequest', 'XMLHttpRequestEventTarget', 'XMLHttpRequestUpload', 'WebSocket', 'EventSource',
  'ReadableStream', 'ReadableStreamDefaultReader', 'ReadableStreamDefaultController', 'WritableStream', 'WritableStreamDefaultWriter',
  'WritableStreamDefaultController', 'TransformStream', 'TransformStreamDefaultController', 'TextDecoderStream', 'TextEncoderStream',
  'CompressionStream', 'DecompressionStream',
] as const

export function installWorldScope(global: typeof globalThis, hostNative: HostNative, options: WorldScopeOptions): void {
  installCore(global, hostNative)
  globalMembers(global, { fetch })
  globals(global, {
    Headers, Request, Response, XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload, WebSocket, EventSource,
    ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter,
    WritableStreamDefaultController, TransformStream, TransformStreamDefaultController, TextDecoderStream, TextEncoderStream,
    CompressionStream, DecompressionStream,
  })
  objectUrlOrigin.value = options.origin
  net.url = options.url
  net.base = options.url
  if (options.backend) installBackendTransport({ ...options.backend, port: options.backendPort })
  hostNative.setModuleSource?.(moduleSource)
  hostNative.setModuleBytes?.(moduleBytes)
  setReport((error) => options.report(error))
  hostNative.setReporter?.((error) => options.report(error))
}
