import type { CodecsNative } from '../../native'
import { EncodedAudioChunk, EncodedVideoChunk } from './chunks'
import { setCodecsNative } from './codec'
import { VideoDecoder } from './video-decoder'

export { EncodedAudioChunk, EncodedVideoChunk } from './chunks'
export { VideoDecoder } from './video-decoder'

export function installWebCodecs(codecs: CodecsNative): Record<string, unknown> {
  setCodecsNative(codecs)
  return { EncodedVideoChunk, EncodedAudioChunk, VideoDecoder }
}
