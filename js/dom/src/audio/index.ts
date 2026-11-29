import type { AudioNative } from '../native'
import { AudioBuffer } from './buffer'
import { AudioContext, BaseAudioContext, OfflineAudioCompletionEvent, OfflineAudioContext, sourceEnded } from './context'
import {
  AnalyserNode,
  AudioBufferSourceNode,
  AudioDestinationNode,
  AudioNode,
  AudioScheduledSourceNode,
  BiquadFilterNode,
  ConstantSourceNode,
  ConvolverNode,
  DelayNode,
  DynamicsCompressorNode,
  GainNode,
  MediaStreamAudioDestinationNode,
  MediaStreamAudioSourceNode,
  OscillatorNode,
  PeriodicWave,
  StereoPannerNode,
  WaveShaperNode,
} from './nodes'
import { AudioParam } from './param'
import { mediaEvents, setNative } from './shared'
import { AudioListener, PannerNode } from './spatial'

export { audioNative, mediaEvents } from './shared'
export { AudioBuffer } from './buffer'
export { AudioContext, BaseAudioContext, OfflineAudioCompletionEvent, OfflineAudioContext } from './context'
export { AudioBufferSourceNode, MediaStreamAudioDestinationNode, MediaStreamAudioSourceNode } from './nodes'
export { AudioListener, PannerNode } from './spatial'

export function installAudio(audio: AudioNative): Record<string, unknown> {
  setNative(audio)
  audio.onEvent((kind, id) => {
    if (kind === 0) {
      sourceEnded(id)
    } else if (kind === 1) {
      mediaEvents.ended(id)
    }
  })
  return {
    AudioContext, BaseAudioContext, OfflineAudioContext, OfflineAudioCompletionEvent, AudioNode, AudioParam, AudioDestinationNode, AudioScheduledSourceNode,
    OscillatorNode, GainNode, AudioBufferSourceNode, StereoPannerNode, ConstantSourceNode, AudioBuffer, PeriodicWave,
    BiquadFilterNode, DynamicsCompressorNode, DelayNode, WaveShaperNode, ConvolverNode, AnalyserNode, MediaStreamAudioSourceNode, MediaStreamAudioDestinationNode,
    PannerNode, AudioListener,
  }
}
