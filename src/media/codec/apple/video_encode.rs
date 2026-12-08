use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CFString, CFType, kCFBooleanFalse, kCFBooleanTrue};
use objc2_core_media::{
    CMSampleBuffer, CMVideoCodecType, kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms, kCMTimeInvalid, kCMVideoCodecType_H264,
    kCMVideoCodecType_HEVC,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferPool, CVPixelBufferUnlockBaseAddress, kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_sRGB, kCVImageBufferTransferFunctionKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrixKey,
};
use objc2_foundation::{NSData, NSDictionary, NSString};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty, kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ColorPrimaries, kVTCompressionPropertyKey_ConstantBitRate, kVTCompressionPropertyKey_ExpectedFrameRate,
    kVTCompressionPropertyKey_MaxKeyFrameInterval, kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, kVTCompressionPropertyKey_ProfileLevel,
    kVTCompressionPropertyKey_RealTime, kVTCompressionPropertyKey_TransferFunction, kVTCompressionPropertyKey_YCbCrMatrix,
    kVTEncodeFrameOptionKey_ForceKeyFrame, kVTProfileLevel_H264_Baseline_AutoLevel, kVTProfileLevel_H264_High_AutoLevel, kVTProfileLevel_H264_Main_AutoLevel,
    kVTProfileLevel_HEVC_Main_AutoLevel,
};

use super::super::bitstream::{self, Codec};
use super::super::{Chunk, Config, Encoded, Input, Output, Picture, Session, Waker};
use super::{as_cf, micros, time};
use crate::media::apple::{BGRA, number, settings};

const H264_BASELINE: u8 = 0x42;
const H264_MAIN: u8 = 0x4d;
const H264_HIGH: u8 = 0x64;
const HEVC_MAIN: u8 = 1;
const KEY_FRAME_INTERVAL_FRAMES: f64 = 7200.0;
const KEY_FRAME_INTERVAL_SECONDS: f64 = 240.0;
const MAX_SIDE: u32 = 8192;

struct Setup {
    kind: CMVideoCodecType,
    profile: &'static CFString,
    width: u32,
    height: u32,
    bitrate: Option<u64>,
    constant: bool,
    framerate: Option<f64>,
    realtime: bool,
    annexb: bool,
}

fn setup(codec: Codec, config: &Config) -> Option<Setup> {
    let Config::VideoEncoder { codec: name, width, height, bitrate, constant, framerate, realtime, annexb } = config else { return None };
    let (width, height) = (*width, *height);
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let (kind, profile) = match codec {
        Codec::H264 => {
            let (profile, level) = bitstream::avc_profile_level(name)?;
            if !bitstream::h264_level_fits(level, width, height) {
                return None;
            }
            let profile = match profile {
                H264_BASELINE => unsafe { kVTProfileLevel_H264_Baseline_AutoLevel },
                H264_MAIN => unsafe { kVTProfileLevel_H264_Main_AutoLevel },
                H264_HIGH => unsafe { kVTProfileLevel_H264_High_AutoLevel },
                _ => return None,
            };
            (kCMVideoCodecType_H264, profile)
        }
        Codec::Hevc if bitstream::hevc_profile(name) == Some(HEVC_MAIN) => (kCMVideoCodecType_HEVC, unsafe { kVTProfileLevel_HEVC_Main_AutoLevel }),
        _ => return None,
    };
    Some(Setup { kind, profile, width, height, bitrate: *bitrate, constant: *constant, framerate: *framerate, realtime: *realtime, annexb: *annexb })
}

pub(super) fn encodes(codec: Codec, config: &Config) -> bool {
    let Some(setup) = setup(codec, config) else { return false };
    let mut trial = VideoEncoder::new(codec, config.codec(), setup);
    trial.start().is_ok()
}

pub(super) fn encoder(codec: Codec, config: &Config, waker: Waker) -> Option<Box<dyn Session>> {
    let setup = setup(codec, config)?;
    let encoder = VideoEncoder::new(codec, config.codec(), setup);
    encoder.compressed.lock().unwrap_or_else(|e| e.into_inner()).waker = Some(waker);
    Some(Box::new(encoder))
}

struct Compressed {
    chunks: Vec<(Chunk, Option<Vec<u8>>)>,
    error: Option<String>,
    durations: HashMap<usize, Option<i64>>,
    atom: &'static str,
    waker: Option<Waker>,
}

impl Compressed {
    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }
}

struct VideoEncoder {
    codec: Codec,
    name: String,
    setup: Setup,
    session: Option<CFRetained<VTCompressionSession>>,
    compressed: Box<Mutex<Compressed>>,
    description: Option<Vec<u8>>,
    frames: usize,
}

fn cf<T: ?Sized>(value: &T) -> &CFType {
    unsafe { &*(value as *const T).cast::<CFType>() }
}

fn object(value: &AnyObject) -> &CFType {
    unsafe { &*(value as *const AnyObject).cast::<CFType>() }
}

unsafe extern "C-unwind" fn compressed(refcon: *mut c_void, frame: *mut c_void, status: i32, _: VTEncodeInfoFlags, sample: *mut CMSampleBuffer) {
    let compressed = unsafe { &*refcon.cast::<Mutex<Compressed>>() };
    let mut compressed = compressed.lock().unwrap_or_else(|e| e.into_inner());
    let duration = compressed.durations.remove(&(frame as usize)).flatten();
    if status != 0 {
        compressed.error.get_or_insert_with(|| format!("the video encoder failed ({status})"));
        compressed.wake();
        return;
    }
    let Some(sample) = (unsafe { sample.as_ref() }) else { return };
    let Some(timestamp) = micros(unsafe { sample.presentation_time_stamp() }) else { return };
    let Some(block) = (unsafe { sample.data_buffer() }) else { return };
    let length = unsafe { block.data_length() };
    let mut data = vec![0u8; length];
    let Some(into) = NonNull::new(data.as_mut_ptr()) else { return };
    if unsafe { block.copy_data_bytes(0, length, into.cast()) } != 0 {
        compressed.error.get_or_insert_with(|| "the video encoder's output could not be read".into());
        compressed.wake();
        return;
    }
    let description = unsafe { sample.format_description() }.and_then(|format| {
        let atoms = unsafe { format.extension(kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms) }?;
        let atoms = unsafe { &*(&*atoms as *const CFType).cast::<NSDictionary<NSString, AnyObject>>() };
        let record = atoms.objectForKey(&NSString::from_str(compressed.atom))?;
        record.downcast_ref::<NSData>().map(NSData::to_vec)
    });
    compressed.chunks.push((Chunk { data, timestamp, duration, key: false }, description));
    compressed.wake();
}

impl VideoEncoder {
    fn new(codec: Codec, name: &str, setup: Setup) -> Self {
        let atom = if codec == Codec::H264 { "avcC" } else { "hvcC" };
        Self {
            codec,
            name: name.to_owned(),
            setup,
            session: None,
            compressed: Box::new(Mutex::new(Compressed { chunks: Vec::new(), error: None, durations: HashMap::new(), atom, waker: None })),
            description: None,
            frames: 0,
        }
    }

    fn set(&self, session: &VTCompressionSession, key: &CFString, value: &CFType) -> Result<(), String> {
        let status = unsafe { VTSessionSetProperty(cf(session), key, Some(value)) };
        if status == 0 { Ok(()) } else { Err(format!("{}: the system encoder refused {key} ({status})", self.name)) }
    }

    fn start(&mut self) -> Result<(), String> {
        let s = &self.setup;
        let empty = settings(&[]);
        let attributes = settings(&[
            ("PixelFormatType", number(BGRA)),
            ("Width", number(s.width)),
            ("Height", number(s.height)),
            ("IOSurfaceProperties", Retained::into_super(Retained::into_super(empty))),
        ]);
        let mut out: *mut VTCompressionSession = null_mut();
        let refcon = (&*self.compressed as *const Mutex<Compressed>).cast_mut().cast();
        let status = unsafe {
            VTCompressionSession::create(
                None,
                s.width as i32,
                s.height as i32,
                s.kind,
                None,
                Some(as_cf(&attributes)),
                None,
                Some(compressed),
                refcon,
                NonNull::from(&mut out),
            )
        };
        if status != 0 || out.is_null() {
            return Err(format!("{}: the system encoder could not start ({status})", self.name));
        }
        let session = unsafe { CFRetained::from_raw(NonNull::new(out).expect("a session")) };
        let yes = unsafe { kCFBooleanTrue }.ok_or("no kCFBooleanTrue")?;
        let no = unsafe { kCFBooleanFalse }.ok_or("no kCFBooleanFalse")?;
        unsafe {
            self.set(&session, kVTCompressionPropertyKey_ProfileLevel, cf(s.profile))?;
            self.set(&session, kVTCompressionPropertyKey_RealTime, cf(if s.realtime { yes } else { no }))?;
            self.set(&session, kVTCompressionPropertyKey_AllowFrameReordering, cf(no))?;
            self.set(&session, kVTCompressionPropertyKey_MaxKeyFrameInterval, object(&number(KEY_FRAME_INTERVAL_FRAMES)))?;
            self.set(&session, kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, object(&number(KEY_FRAME_INTERVAL_SECONDS)))?;
            self.set(&session, kVTCompressionPropertyKey_ColorPrimaries, cf(kCVImageBufferColorPrimaries_ITU_R_709_2))?;
            self.set(&session, kVTCompressionPropertyKey_TransferFunction, cf(kCVImageBufferTransferFunction_sRGB))?;
            self.set(&session, kVTCompressionPropertyKey_YCbCrMatrix, cf(kCVImageBufferYCbCrMatrix_ITU_R_709_2))?;
            match (s.bitrate, s.constant) {
                (Some(bitrate), true) => self.set(&session, kVTCompressionPropertyKey_ConstantBitRate, object(&number(bitrate as f64)))?,
                (Some(bitrate), false) => self.set(&session, kVTCompressionPropertyKey_AverageBitRate, object(&number(bitrate as f64)))?,
                (None, true) => return Err(format!("{}: a constant bitrate needs a bitrate", self.name)),
                (None, false) => {}
            }
            if let Some(framerate) = s.framerate {
                self.set(&session, kVTCompressionPropertyKey_ExpectedFrameRate, object(&number(framerate)))?;
            }
            session.prepare_to_encode_frames();
        }
        self.session = Some(session);
        Ok(())
    }

    fn pixels(&self, session: &VTCompressionSession, picture: &Picture) -> Result<CFRetained<CVPixelBuffer>, String> {
        let pool = unsafe { session.pixel_buffer_pool() }.ok_or_else(|| format!("{}: the system encoder has no pixel buffers", self.name))?;
        let mut out: *mut CVPixelBuffer = null_mut();
        let status = unsafe { CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut out)) };
        if status != 0 || out.is_null() {
            return Err(format!("{}: no pixel buffer for a frame ({status})", self.name));
        }
        let pixels = unsafe { CFRetained::from_raw(NonNull::new(out).expect("a pixel buffer")) };
        unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::empty()) };
        let base = CVPixelBufferGetBaseAddress(&pixels) as *mut u8;
        let stride = CVPixelBufferGetBytesPerRow(&pixels);
        let width = picture.width as usize;
        if !base.is_null() && stride >= width * 4 {
            let rows = unsafe { std::slice::from_raw_parts_mut(base, stride * picture.height as usize) };
            for (row, source) in rows.chunks_exact_mut(stride).zip(picture.rgba.chunks_exact(width * 4)) {
                for (d, px) in row[..width * 4].as_chunks_mut::<4>().0.iter_mut().zip(source.as_chunks::<4>().0) {
                    d.copy_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
        }
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::empty()) };
        if base.is_null() || stride < width * 4 {
            return Err(format!("{}: a pixel buffer could not be filled", self.name));
        }
        unsafe {
            pixels.set_attachment(kCVImageBufferColorPrimariesKey, cf(kCVImageBufferColorPrimaries_ITU_R_709_2), CVAttachmentMode::ShouldPropagate);
            pixels.set_attachment(kCVImageBufferTransferFunctionKey, cf(kCVImageBufferTransferFunction_sRGB), CVAttachmentMode::ShouldPropagate);
            pixels.set_attachment(kCVImageBufferYCbCrMatrixKey, cf(kCVImageBufferYCbCrMatrix_ITU_R_709_2), CVAttachmentMode::ShouldPropagate);
        }
        Ok(pixels)
    }

    fn take(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let (chunks, error) = {
            let mut c = self.compressed.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut c.chunks), c.error.take())
        };
        if let Some(error) = error {
            return Err(error);
        }
        for (mut chunk, description) in chunks {
            chunk.key = bitstream::is_key_frame(self.codec, &chunk.data);
            let changed = description.is_some() && description != self.description;
            if changed {
                self.description = description;
            }
            if self.setup.annexb {
                let units = bitstream::prefixed_units(&chunk.data, 4).ok_or_else(|| format!("{}: the encoder wrote a malformed chunk", self.name))?;
                let mut all: Vec<&[u8]> = Vec::new();
                let sets = match (&self.description, chunk.key) {
                    (Some(record), true) if self.codec == Codec::H264 => bitstream::avcc_parameter_sets(record).map(|(s, _)| s),
                    (Some(record), true) => bitstream::hvcc_parameter_sets(record).map(|(s, _)| s),
                    _ => None,
                };
                all.extend(sets.unwrap_or_default());
                all.extend(units);
                chunk.data = bitstream::annexb(&all);
            }
            let encoded = Encoded {
                chunk,
                description: if changed && !self.setup.annexb { self.description.clone() } else { None },
                coded: changed.then_some((self.setup.width, self.setup.height)),
                priming: None,
            };
            if !out(Output::Encoded(encoded)) {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for VideoEncoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Picture(picture) = input else { return Err("a video encoder takes frames".into()) };
        if (picture.width, picture.height) != (self.setup.width, self.setup.height)
            || picture.rgba.len() != picture.width as usize * picture.height as usize * 4
        {
            return Err(format!("{}: a {}x{} frame for a {}x{} encoder", self.name, picture.width, picture.height, self.setup.width, self.setup.height));
        }
        if self.session.is_none() {
            self.start()?;
        }
        let session = self.session.clone().expect("a session");
        let pixels = self.pixels(&session, &picture)?;
        let options = picture.key.then(|| {
            let key = unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }.to_string();
            settings(&[(&key, number(1))])
        });
        self.frames = self.frames.wrapping_add(1).max(1);
        let frame = self.frames;
        self.compressed.lock().unwrap_or_else(|e| e.into_inner()).durations.insert(frame, picture.duration);
        let duration = picture.duration.map_or(unsafe { kCMTimeInvalid }, time);
        let status =
            unsafe { session.encode_frame(&pixels, time(picture.timestamp), duration, options.as_deref().map(as_cf), frame as *mut c_void, null_mut()) };
        if status != 0 {
            self.compressed.lock().unwrap_or_else(|e| e.into_inner()).durations.remove(&frame);
            return Err(format!("{}: the system encoder refused a frame ({status})", self.name));
        }
        self.take(out)
    }

    fn poll(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.take(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        if let Some(session) = &self.session {
            let status = unsafe { session.complete_frames(kCMTimeInvalid) };
            if status != 0 {
                return Err(format!("{}: the system encoder could not finish ({status})", self.name));
            }
        }
        self.take(out)
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            unsafe {
                session.complete_frames(kCMTimeInvalid);
                session.invalidate();
            }
        }
    }
}
