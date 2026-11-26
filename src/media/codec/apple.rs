use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFDictionary, CFRetained};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, CMVideoFormatDescription, CMVideoFormatDescriptionCreate,
    CMVideoFormatDescriptionCreateFromH264ParameterSets, CMVideoFormatDescriptionCreateFromHEVCParameterSets, kCMBlockBufferAssureMemoryNowFlag,
    kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms, kCMTimeInvalid, kCMVideoCodecType_AV1, kCMVideoCodecType_VP9,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSData, NSDictionary, NSString};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord, VTDecompressionSession, VTIsHardwareDecodeSupported,
    VTRegisterSupplementalVideoDecoderIfAvailable,
};

use super::bitstream::{self, Codec};
use super::{Config, Input, Output, Picture, Session};
use crate::media::apple::{BGRA, number, settings};

const MICROS: i32 = 1_000_000;

fn time(micros: i64) -> CMTime {
    unsafe { CMTime::new(micros, MICROS) }
}

fn micros(t: CMTime) -> Option<i64> {
    (t.flags.0 & 1 != 0 && t.timescale > 0).then(|| (i128::from(t.value) * i128::from(MICROS) / i128::from(t.timescale)) as i64)
}

pub(super) fn supported(codec: Codec, config: &Config) -> bool {
    match config {
        Config::VideoDecoder { codec: name, description, coded } => video_decodes(codec) && fits(codec, name, description, *coded),
        _ => false,
    }
}

fn video_decodes(codec: Codec) -> bool {
    match codec {
        Codec::H264 | Codec::Hevc => true,
        Codec::Vp9 => {
            unsafe { VTRegisterSupplementalVideoDecoderIfAvailable(kCMVideoCodecType_VP9) };
            unsafe { VTIsHardwareDecodeSupported(kCMVideoCodecType_VP9) }
        }
        Codec::Av1 => unsafe { VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1) },
        _ => false,
    }
}

fn fits(codec: Codec, name: &str, description: &Option<Vec<u8>>, coded: Option<(u32, u32)>) -> bool {
    if !matches!(codec, Codec::Vp9 | Codec::Av1) || coded.is_none() || (codec == Codec::Av1 && description.is_none()) {
        return true;
    }
    let mut trial = VideoDecoder::new(codec, name, description.clone(), coded);
    trial.format_for(&[]).and_then(|format| trial.session_for(&format)).is_ok()
}

pub(super) fn open(config: &Config) -> Result<Box<dyn Session>, String> {
    let codec = bitstream::codec(config.codec()).ok_or_else(|| format!("{} is not a codec this system knows", config.codec()))?;
    if !super::supported(config) {
        return Err(format!("{} is not supported on this Mac", config.codec()));
    }
    match config {
        Config::VideoDecoder { codec: name, description, coded } => Ok(Box::new(VideoDecoder::new(codec, name, description.clone(), *coded))),
        _ => Err(format!("{} is not supported on this Mac", config.codec())),
    }
}

fn as_cf(dict: &NSDictionary<NSString, AnyObject>) -> &CFDictionary {
    unsafe { &*(dict as *const NSDictionary<NSString, AnyObject>).cast::<CFDictionary>() }
}

fn data(bytes: &[u8]) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(NSData::with_bytes(bytes)))
}

struct Decoded {
    pictures: Vec<Picture>,
    error: Option<String>,
    durations: std::collections::HashMap<usize, Option<i64>>,
}

struct VideoDecoder {
    codec: Codec,
    name: String,
    description: Option<Vec<u8>>,
    coded: Option<(u32, u32)>,
    format: Option<CFRetained<CMFormatDescription>>,
    session: Option<CFRetained<VTDecompressionSession>>,
    nal_length: Option<usize>,
    decoded: Box<Mutex<Decoded>>,
    held: Vec<Picture>,
    reorder: usize,
    frames: usize,
}

unsafe extern "C-unwind" fn decompressed(
    refcon: *mut c_void,
    frame: *mut c_void,
    status: i32,
    _: VTDecodeInfoFlags,
    image: *mut CVImageBuffer,
    pts: CMTime,
    _: CMTime,
) {
    let decoded = unsafe { &*refcon.cast::<Mutex<Decoded>>() };
    let mut decoded = decoded.lock().unwrap_or_else(|e| e.into_inner());
    let duration = decoded.durations.remove(&(frame as usize)).flatten();
    if status != 0 {
        decoded.error.get_or_insert_with(|| format!("the video decoder failed ({status})"));
        return;
    }
    let (Some(image), Some(timestamp)) = (NonNull::new(image), micros(pts)) else { return };
    if let Some(mut picture) = rgba(unsafe { image.as_ref() }) {
        picture.timestamp = timestamp;
        picture.duration = duration;
        decoded.pictures.push(picture);
    }
}

fn rgba(pixels: &CVPixelBuffer) -> Option<Picture> {
    unsafe { CVPixelBufferLockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly) };
    let (w, h, stride) = (CVPixelBufferGetWidth(pixels), CVPixelBufferGetHeight(pixels), CVPixelBufferGetBytesPerRow(pixels));
    let base = CVPixelBufferGetBaseAddress(pixels) as *const u8;
    let picture = (!base.is_null() && w > 0 && h > 0).then(|| {
        let source = unsafe { std::slice::from_raw_parts(base, stride * h) };
        let mut out = vec![0u8; w * h * 4];
        for (row, dest) in source.chunks_exact(stride).zip(out.chunks_exact_mut(w * 4)) {
            for (px, d) in row[..w * 4].chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                d.copy_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        Picture { width: w as u32, height: h as u32, rgba: out, timestamp: 0, duration: None, key: false }
    });
    unsafe { CVPixelBufferUnlockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly) };
    picture
}

impl VideoDecoder {
    fn new(codec: Codec, name: &str, description: Option<Vec<u8>>, coded: Option<(u32, u32)>) -> Self {
        Self {
            codec,
            name: name.to_owned(),
            description,
            coded,
            format: None,
            session: None,
            nal_length: None,
            decoded: Box::new(Mutex::new(Decoded { pictures: Vec::new(), error: None, durations: std::collections::HashMap::new() })),
            frames: 0,
            held: Vec::new(),
            reorder: 0,
        }
    }

    fn format_for(&mut self, key: &[u8]) -> Result<CFRetained<CMFormatDescription>, String> {
        let mut out: *const CMFormatDescription = null();
        let status = match self.codec {
            Codec::H264 | Codec::Hevc => {
                let (sets, length) = match &self.description {
                    Some(record) => {
                        let parsed = if self.codec == Codec::H264 { bitstream::avcc_parameter_sets(record) } else { bitstream::hvcc_parameter_sets(record) };
                        let (sets, length) = parsed.ok_or_else(|| format!("{}: the description is not a decoder configuration record", self.name))?;
                        (sets.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(), Some(length))
                    }
                    None => {
                        let units = bitstream::annexb_units(key);
                        let wanted: &[u8] = if self.codec == Codec::H264 { &[7, 8] } else { &[32, 33, 34] };
                        let kind = |u: &&[u8]| if self.codec == Codec::H264 { bitstream::h264_type(u) } else { bitstream::hevc_type(u) };
                        let sets: Vec<Vec<u8>> = units.iter().filter(|u| wanted.contains(&kind(u))).map(|u| u.to_vec()).collect();
                        (sets, None)
                    }
                };
                if sets.is_empty() {
                    return Err(format!("{}: the first key frame has no parameter sets", self.name));
                }
                self.reorder = if self.codec == Codec::H264 {
                    sets.iter().find(|s| bitstream::h264_type(s) == 7).and_then(|sps| bitstream::h264_reorder_depth(sps))
                } else {
                    sets.iter().find(|s| bitstream::hevc_type(s) == 33).and_then(|sps| bitstream::hevc_reorder_depth(sps))
                }
                .unwrap_or(bitstream::MAX_REORDER)
                .min(bitstream::MAX_REORDER);
                self.nal_length = length;
                let pointers: Vec<NonNull<u8>> = sets.iter().map(|s| NonNull::new(s.as_ptr().cast_mut()).expect("a vector's pointer")).collect();
                let sizes: Vec<usize> = sets.iter().map(Vec::len).collect();
                let out_ptr = NonNull::from(&mut out);
                unsafe {
                    if self.codec == Codec::H264 {
                        CMVideoFormatDescriptionCreateFromH264ParameterSets(
                            None,
                            sets.len(),
                            NonNull::new(pointers.as_ptr().cast_mut()).expect("pointers"),
                            NonNull::new(sizes.as_ptr().cast_mut()).expect("sizes"),
                            4,
                            out_ptr,
                        )
                    } else {
                        CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                            None,
                            sets.len(),
                            NonNull::new(pointers.as_ptr().cast_mut()).expect("pointers"),
                            NonNull::new(sizes.as_ptr().cast_mut()).expect("sizes"),
                            4,
                            None,
                            out_ptr,
                        )
                    }
                }
            }
            Codec::Vp9 | Codec::Av1 => {
                let (atom, record, kind) = if self.codec == Codec::Vp9 {
                    let profile = bitstream::vp9_profile(&self.name).ok_or_else(|| format!("{}: not a vp09 codec string", self.name))?;
                    ("vpcC", self.description.clone().unwrap_or_else(|| bitstream::vpcc(profile)), kCMVideoCodecType_VP9)
                } else {
                    let record = self.description.clone().ok_or_else(|| format!("{}: AV1 needs the av1C description", self.name))?;
                    ("av1C", record, kCMVideoCodecType_AV1)
                };
                let (w, h) = match self.coded {
                    Some(size) => size,
                    None if self.codec == Codec::Vp9 => {
                        bitstream::vp9_key_frame_size(key).ok_or_else(|| format!("{}: the first chunk is not a key frame", self.name))?
                    }
                    None => return Err(format!("{}: AV1 needs codedWidth and codedHeight", self.name)),
                };
                let atoms = settings(&[(atom, data(&record))]);
                let key = unsafe { kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms };
                let extensions = settings(&[(&key.to_string(), Retained::into_super(Retained::into_super(atoms)))]);
                unsafe { CMVideoFormatDescriptionCreate(None, kind, w as i32, h as i32, Some(as_cf(&extensions)), NonNull::from(&mut out).cast()) }
            }
            _ => return Err(format!("{} is not a video codec", self.name)),
        };
        if status != 0 || out.is_null() {
            return Err(format!("{}: the system decoder does not take this stream ({status})", self.name));
        }
        Ok(unsafe { CFRetained::from_raw(NonNull::new(out.cast_mut()).expect("a format description")) })
    }

    fn session_for(&mut self, format: &CMFormatDescription) -> Result<CFRetained<VTDecompressionSession>, String> {
        let attributes = settings(&[("PixelFormatType", number(BGRA))]);
        let record = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(decompressed),
            decompressionOutputRefCon: (&*self.decoded as *const Mutex<Decoded>).cast_mut().cast(),
        };
        let mut out: *mut VTDecompressionSession = null_mut();
        let video: &CMVideoFormatDescription = format;
        let status = unsafe { VTDecompressionSession::create(None, video, None, Some(as_cf(&attributes)), &record, NonNull::from(&mut out)) };
        if status != 0 || out.is_null() {
            return Err(format!("{}: the system decoder could not start ({status})", self.name));
        }
        Ok(unsafe { CFRetained::from_raw(NonNull::new(out).expect("a session")) })
    }

    fn sample_data(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        if !matches!(self.codec, Codec::H264 | Codec::Hevc) {
            return Ok(data.to_vec());
        }
        match self.nal_length {
            Some(4) => Ok(data.to_vec()),
            Some(size) => {
                let units = bitstream::prefixed_units(data, size).ok_or_else(|| format!("{}: a chunk's NAL lengths run past its end", self.name))?;
                Ok(bitstream::length_prefixed(&units))
            }
            None => Ok(bitstream::length_prefixed(&bitstream::annexb_units(data))),
        }
    }

    fn take(&mut self, out: &mut dyn FnMut(Output) -> bool, all: bool) -> Result<(), String> {
        let (pictures, error) = {
            let mut d = self.decoded.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut d.pictures), d.error.take())
        };
        if let Some(error) = error {
            return Err(error);
        }
        self.held.extend(pictures);
        self.held.sort_by_key(|p| p.timestamp);
        let keep = if all { 0 } else { self.reorder };
        while self.held.len() > keep {
            if !out(Output::Picture(self.held.remove(0))) {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for VideoDecoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Chunk(chunk) = input else { return Err("a video decoder takes encoded chunks".into()) };
        if self.session.is_none() {
            if !chunk.key {
                return Err(format!("{}: the first chunk after configure or flush must be a key frame", self.name));
            }
            let format = self.format_for(&chunk.data)?;
            self.session = Some(self.session_for(&format)?);
            self.format = Some(format);
        }
        let bytes = self.sample_data(&chunk.data)?;
        let (session, format) = (self.session.as_ref().expect("a session"), self.format.as_ref().expect("a format"));
        let mut block: *mut CMBlockBuffer = null_mut();
        let status = unsafe {
            CMBlockBuffer::create_with_memory_block(
                None,
                null_mut(),
                bytes.len(),
                None,
                null(),
                0,
                bytes.len(),
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            )
        };
        if status != 0 || block.is_null() {
            return Err(format!("{}: no memory for a chunk ({status})", self.name));
        }
        let block = unsafe { CFRetained::from_raw(NonNull::new(block).expect("a block buffer")) };
        let status = unsafe { CMBlockBuffer::replace_data_bytes(NonNull::new(bytes.as_ptr().cast_mut()).expect("bytes").cast(), &block, 0, bytes.len()) };
        if status != 0 {
            return Err(format!("{}: a chunk could not be copied ({status})", self.name));
        }
        let timing = CMSampleTimingInfo {
            duration: chunk.duration.map_or(unsafe { kCMTimeInvalid }, time),
            presentationTimeStamp: time(chunk.timestamp),
            decodeTimeStamp: unsafe { kCMTimeInvalid },
        };
        let size = bytes.len();
        let mut sample: *mut CMSampleBuffer = null_mut();
        let status = unsafe { CMSampleBuffer::create_ready(None, Some(&block), Some(format), 1, 1, &timing, 1, &size, NonNull::from(&mut sample)) };
        if status != 0 || sample.is_null() {
            return Err(format!("{}: a chunk could not become a sample ({status})", self.name));
        }
        let sample = unsafe { CFRetained::from_raw(NonNull::new(sample).expect("a sample buffer")) };
        self.frames = self.frames.wrapping_add(1).max(1);
        let frame = self.frames;
        self.decoded.lock().unwrap_or_else(|e| e.into_inner()).durations.insert(frame, chunk.duration);
        let status = unsafe { session.decode_frame(&sample, VTDecodeFrameFlags::Frame_EnableTemporalProcessing, frame as *mut c_void, null_mut()) };
        if status != 0 {
            self.decoded.lock().unwrap_or_else(|e| e.into_inner()).durations.remove(&frame);
            return Err(format!("{}: the system decoder refused a chunk ({status})", self.name));
        }
        self.take(out, false)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        if let Some(session) = &self.session {
            unsafe {
                session.finish_delayed_frames();
                session.wait_for_asynchronous_frames();
            }
        }
        self.take(out, true)?;
        if let Some(session) = self.session.take() {
            unsafe { session.invalidate() };
        }
        Ok(())
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            unsafe {
                session.wait_for_asynchronous_frames();
                session.invalidate();
            }
        }
    }
}
