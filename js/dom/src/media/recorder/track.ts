export interface ColorSpace {
  primaries?: string | null
  transfer?: string | null
  matrix?: string | null
  fullRange?: boolean | null
}

export interface VideoTrackInfo {
  kind: 'video'
  codec: 'avc1' | 'vp8' | 'vp9'
  width: number
  height: number
  description: Uint8Array | null
  colorSpace: ColorSpace | null
}

export interface AudioTrackInfo {
  kind: 'audio'
  codec: 'mp4a' | 'opus'
  sampleRate: number
  channels: number
  description: Uint8Array
  priming: number
}

export type TrackInfo = VideoTrackInfo | AudioTrackInfo

export interface Sample {
  data: Uint8Array
  time: number
  duration: number
  key: boolean
}

export interface Run {
  track: number
  base: number
  samples: Sample[]
}

export interface Muxer {
  timescale(track: TrackInfo): number
  fragment(tracks: TrackInfo[], runs: Run[]): void
  take(final: boolean): Uint8Array[]
}

export type Part = Uint8Array | number[]

export function concat(parts: Part[]): Uint8Array {
  const size = parts.reduce((n, p) => n + p.length, 0)
  const out = new Uint8Array(size)
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}

export const text = (s: string): Uint8Array => Uint8Array.from(s, (c) => c.charCodeAt(0))
