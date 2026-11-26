import type { CodecsNative } from '../../native'
import { AudioData } from './audio-data'
import { AudioDecoder } from './audio-decoder'
import { AudioEncoder } from './audio-encoder'
import { EncodedAudioChunk, EncodedVideoChunk } from './chunks'
import { setCodecsNative } from './codec'
import { VideoDecoder } from './video-decoder'
import { VideoEncoder } from './video-encoder'

export { AudioData } from './audio-data'
export { AudioDecoder } from './audio-decoder'
export { AudioEncoder } from './audio-encoder'
export { EncodedAudioChunk, EncodedVideoChunk } from './chunks'
export { VideoDecoder } from './video-decoder'
export { VideoEncoder } from './video-encoder'

export function installWebCodecs(codecs: CodecsNative): Record<string, unknown> {
  setCodecsNative(codecs)
  return { EncodedVideoChunk, EncodedAudioChunk, VideoDecoder, VideoEncoder, AudioData, AudioDecoder, AudioEncoder }
}
