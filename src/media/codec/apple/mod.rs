use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::CFDictionary;
use objc2_core_media::CMTime;
use objc2_foundation::{NSData, NSDictionary, NSString};

use super::bitstream::{self, Codec};
use super::{Config, Session, Waker};

mod audio;
mod audio_encode;
mod video;
mod video_encode;

const MICROS: i32 = 1_000_000;

fn time(micros: i64) -> CMTime {
    unsafe { CMTime::new(micros, MICROS) }
}

fn micros(t: CMTime) -> Option<i64> {
    (t.flags.0 & 1 != 0 && t.timescale > 0).then(|| (i128::from(t.value) * i128::from(MICROS) / i128::from(t.timescale)) as i64)
}

fn as_cf(dict: &NSDictionary<NSString, AnyObject>) -> &CFDictionary {
    unsafe { &*(dict as *const NSDictionary<NSString, AnyObject>).cast::<CFDictionary>() }
}

fn data(bytes: &[u8]) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(NSData::with_bytes(bytes)))
}

pub(super) fn supported(codec: Codec, config: &Config) -> bool {
    match config {
        Config::VideoDecoder { .. } => video::decodes(codec, config),
        Config::AudioDecoder { .. } => audio::decodes(codec, config),
        Config::VideoEncoder { .. } => video_encode::encodes(codec, config),
        Config::AudioEncoder { .. } => audio_encode::encodes(codec, config),
    }
}

pub(super) fn open(config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    let unsupported = || format!("{} is not supported on this Mac", config.codec());
    let codec = bitstream::codec(config.codec()).ok_or_else(|| format!("{} is not a codec this system knows", config.codec()))?;
    if !super::supported(config) {
        return Err(unsupported());
    }
    let session = match config {
        Config::VideoDecoder { .. } => video::decoder(codec, config, waker),
        Config::AudioDecoder { .. } => audio::decoder(codec, config),
        Config::VideoEncoder { .. } => video_encode::encoder(codec, config, waker),
        Config::AudioEncoder { .. } => return audio_encode::encoder(codec, config),
    };
    session.ok_or_else(unsupported)
}
