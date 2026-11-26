#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Opus,
    Mp3,
    Flac,
    Vorbis,
}

impl Codec {
    pub fn is_video(self) -> bool {
        matches!(self, Codec::H264 | Codec::Hevc | Codec::Vp8 | Codec::Vp9 | Codec::Av1)
    }
}

pub fn codec(name: &str) -> Option<Codec> {
    let name = name.trim();
    let (head, rest) = name.split_once('.').unwrap_or((name, ""));
    let parts = || rest.split('.').collect::<Vec<_>>();
    match head {
        "avc1" | "avc3" => (rest.len() == 6 && rest.chars().all(|c| c.is_ascii_hexdigit())).then_some(Codec::H264),
        "hvc1" | "hev1" => (parts().len() >= 3).then_some(Codec::Hevc),
        "vp8" if rest.is_empty() => Some(Codec::Vp8),
        "vp09" => {
            let p = parts();
            (p.len() >= 3 && p.iter().all(|s| s.len() == 2 && s.chars().all(|c| c.is_ascii_digit()))).then_some(Codec::Vp9)
        }
        "av01" => (parts().len() >= 3).then_some(Codec::Av1),
        "mp4a" => match rest {
            "40.2" | "40.02" | "40.5" | "40.05" | "40.29" | "67" => Some(Codec::Aac),
            "69" | "6B" | "40.34" => Some(Codec::Mp3),
            _ => None,
        },
        "opus" if rest.is_empty() => Some(Codec::Opus),
        "mp3" if rest.is_empty() => Some(Codec::Mp3),
        "flac" if rest.is_empty() => Some(Codec::Flac),
        "vorbis" if rest.is_empty() => Some(Codec::Vorbis),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vp9Profile {
    pub profile: u8,
    pub level: u8,
    pub bit_depth: u8,
    pub chroma: u8,
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    pub full_range: bool,
}

pub fn vp9_profile(name: &str) -> Option<Vp9Profile> {
    let rest = name.strip_prefix("vp09.")?;
    let n: Vec<u8> = rest.split('.').map(|s| s.parse().ok()).collect::<Option<_>>()?;
    let at = |i: usize, default: u8| n.get(i).copied().unwrap_or(default);
    Some(Vp9Profile {
        profile: at(0, 0),
        level: at(1, 10),
        bit_depth: at(2, 8),
        chroma: at(3, 1),
        primaries: at(4, 1),
        transfer: at(5, 1),
        matrix: at(6, 1),
        full_range: at(7, 0) == 1,
    })
}

pub fn vpcc(p: Vp9Profile) -> Vec<u8> {
    const VERSION_1_NO_FLAGS: [u8; 4] = [1, 0, 0, 0];
    const NO_CODEC_INITIALIZATION_DATA: [u8; 2] = [0, 0];
    let mut record = VERSION_1_NO_FLAGS.to_vec();
    record.extend([p.profile, p.level, (p.bit_depth << 4) | (p.chroma << 1) | u8::from(p.full_range), p.primaries, p.transfer, p.matrix]);
    record.extend(NO_CODEC_INITIALIZATION_DATA);
    record
}

pub fn avcc_parameter_sets(record: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    if record.len() < 7 || record[0] != 1 {
        return None;
    }
    let length_size = usize::from(record[4] & 3) + 1;
    let mut sets = Vec::new();
    let mut at = 5;
    let sps = usize::from(*record.get(at)? & 0x1f);
    at += 1;
    for _ in 0..sps {
        let len = usize::from(u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]));
        sets.push(record.get(at + 2..at + 2 + len)?);
        at += 2 + len;
    }
    let pps = usize::from(*record.get(at)?);
    at += 1;
    for _ in 0..pps {
        let len = usize::from(u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]));
        sets.push(record.get(at + 2..at + 2 + len)?);
        at += 2 + len;
    }
    (!sets.is_empty()).then_some((sets, length_size))
}

pub fn hvcc_parameter_sets(record: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    if record.len() < 23 || record[0] != 1 {
        return None;
    }
    let length_size = usize::from(record[21] & 3) + 1;
    let arrays = usize::from(record[22]);
    let mut sets = Vec::new();
    let mut at = 23;
    for _ in 0..arrays {
        let count = usize::from(u16::from_be_bytes([*record.get(at + 1)?, *record.get(at + 2)?]));
        at += 3;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]));
            sets.push(record.get(at + 2..at + 2 + len)?);
            at += 2 + len;
        }
    }
    (!sets.is_empty()).then_some((sets, length_size))
}

pub fn annexb_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::new();
    for (n, &(_, body)) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(data.len(), |&(code, _)| code);
        let mut end = end;
        while end > body && data[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > body {
            units.push(&data[body..end]);
        }
    }
    units
}

pub fn is_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

pub fn length_prefixed(units: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.iter().map(|u| u.len() + 4).sum());
    for unit in units {
        out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
        out.extend_from_slice(unit);
    }
    out
}

pub fn prefixed_units(data: &[u8], size: usize) -> Option<Vec<&[u8]>> {
    let mut units = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let len = data.get(at..at + size)?.iter().fold(0usize, |n, b| (n << 8) | usize::from(*b));
        units.push(data.get(at + size..at + size + len)?);
        at += size + len;
    }
    Some(units)
}

pub fn annexb(units: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.iter().map(|u| u.len() + 4).sum());
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

pub fn h264_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| b & 0x1f)
}

pub fn hevc_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| (b >> 1) & 0x3f)
}

pub fn vp9_key_frame_size(frame: &[u8]) -> Option<(u32, u32)> {
    let mut bits = Bits::new(frame);
    const FRAME_MARKER: u32 = 2;
    const SYNC_CODE: u32 = 0x49_83_42;
    if bits.read(2)? != FRAME_MARKER {
        return None;
    }
    let profile = bits.read(1)? | (bits.read(1)? << 1);
    if profile == 3 {
        bits.read(1)?;
    }
    let show_existing_frame = bits.read(1)? == 1;
    if show_existing_frame {
        return None;
    }
    let key_frame = bits.read(1)? == 0;
    if !key_frame {
        return None;
    }
    let _show_frame = bits.read(1)?;
    let _error_resilient_mode = bits.read(1)?;
    if bits.read(24)? != SYNC_CODE {
        return None;
    }
    if profile >= 2 {
        let _ten_or_twelve_bit = bits.read(1)?;
    }
    let color_space = bits.read(3)?;
    if color_space != 7 {
        let _color_range = bits.read(1)?;
        if profile == 1 || profile == 3 {
            let _subsampling_x_y_and_reserved = bits.read(3)?;
        }
    } else if profile == 1 || profile == 3 {
        bits.read(1)?;
    }
    let width = bits.read(16)? + 1;
    let height = bits.read(16)? + 1;
    Some((width, height))
}

pub const MAX_REORDER: usize = 16;

fn rbsp(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &b in unit {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

pub fn h264_reorder_depth(sps: &[u8]) -> Option<usize> {
    let data = rbsp(sps);
    let mut b = Bits::new(data.get(1..)?);
    let profile = b.read(8)?;
    let constraints = b.read(8)?;
    let level = b.read(8)?;
    let _seq_parameter_set_id = b.ue()?;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma = b.ue()?;
        if chroma == 3 {
            let _separate_colour_plane_flag = b.read(1)?;
        }
        let _bit_depth_luma_minus8 = b.ue()?;
        let _bit_depth_chroma_minus8 = b.ue()?;
        let _qpprime_y_zero_transform_bypass_flag = b.read(1)?;
        if b.read(1)? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.read(1)? == 1 {
                    let size = if i < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + b.se()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    let _log2_max_frame_num_minus4 = b.ue()?;
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.read(1)?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()? {
                b.se()?;
            }
        }
        _ => {}
    }
    let _max_num_ref_frames = b.ue()?;
    let _gaps_in_frame_num_value_allowed_flag = b.read(1)?;
    let width_mbs = b.ue()? + 1;
    let height_units = b.ue()? + 1;
    let frame_mbs_only = b.read(1)?;
    if frame_mbs_only == 0 {
        b.read(1)?;
    }
    let _direct_8x8_inference_flag = b.read(1)?;
    if b.read(1)? == 1 {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    let height_mbs = height_units * (2 - frame_mbs_only);
    let intra_only = (constraints & 0x10 != 0) && matches!(profile, 44 | 86 | 100 | 110 | 122 | 244);
    let dpb = || {
        let max_dpb_mbs = match level {
            9 | 10 => 396,
            11 if constraints & 0x10 != 0 && profile == 66 => 396,
            11 => 900,
            12 | 13 | 20 => 2376,
            21 => 4752,
            22 | 30 => 8100,
            31 => 18000,
            32 => 20480,
            40 | 41 => 32768,
            42 => 34816,
            50 => 110_400,
            51 | 52 => 184_320,
            _ => 696_320,
        };
        (max_dpb_mbs / (width_mbs * height_mbs).max(1)).min(16) as usize
    };
    let fallback = if profile == 66 || intra_only { 0 } else { dpb() };
    if b.read(1)? == 0 {
        return Some(fallback);
    }
    if b.read(1)? == 1 && b.read(8)? == 255 {
        b.read(16)?;
        b.read(16)?;
    }
    if b.read(1)? == 1 {
        b.read(1)?;
    }
    if b.read(1)? == 1 {
        b.read(3)?;
        b.read(1)?;
        if b.read(1)? == 1 {
            b.read(24)?;
        }
    }
    if b.read(1)? == 1 {
        b.ue()?;
        b.ue()?;
    }
    if b.read(1)? == 1 {
        b.read(32)?;
        b.read(32)?;
        b.read(1)?;
    }
    let mut hrd = false;
    for _ in 0..2 {
        if b.read(1)? == 1 {
            hrd = true;
            let count = b.ue()? + 1;
            b.read(8)?;
            for _ in 0..count {
                b.ue()?;
                b.ue()?;
                b.read(1)?;
            }
            b.read(20)?;
        }
    }
    if hrd {
        b.read(1)?;
    }
    let _pic_struct_present_flag = b.read(1)?;
    if b.read(1)? == 0 {
        return Some(fallback);
    }
    b.read(1)?;
    for _ in 0..4 {
        b.ue()?;
    }
    Some((b.ue()? as usize).min(MAX_REORDER))
}

pub fn hevc_reorder_depth(sps: &[u8]) -> Option<usize> {
    let data = rbsp(sps);
    let mut b = Bits::new(data.get(2..)?);
    let _sps_video_parameter_set_id = b.read(4)?;
    let sub_layers = b.read(3)?;
    b.read(1)?;
    b.read(32)?;
    b.read(32)?;
    b.read(24)?;
    let _general_level_idc = b.read(8)?;
    let mut present = Vec::new();
    for _ in 0..sub_layers {
        present.push((b.read(1)?, b.read(1)?));
    }
    if sub_layers > 0 {
        for _ in sub_layers..8 {
            b.read(2)?;
        }
    }
    for (profile, level) in present {
        if profile == 1 {
            b.read(32)?;
            b.read(32)?;
            b.read(24)?;
        }
        if level == 1 {
            b.read(8)?;
        }
    }
    let _sps_seq_parameter_set_id = b.ue()?;
    if b.ue()? == 3 {
        b.read(1)?;
    }
    b.ue()?;
    b.ue()?;
    if b.read(1)? == 1 {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    b.ue()?;
    b.ue()?;
    let _log2_max_pic_order_cnt_lsb_minus4 = b.ue()?;
    let all = b.read(1)? == 1;
    let mut depth = 0;
    for _ in (if all { 0 } else { sub_layers })..=sub_layers {
        b.ue()?;
        depth = b.ue()?;
        b.ue()?;
    }
    Some((depth as usize).min(MAX_REORDER))
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn read(&mut self, n: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.at / 8)?;
            let bit = (byte >> (7 - self.at % 8)) & 1;
            value = (value << 1) | u32::from(bit);
            self.at += 1;
        }
        Some(value)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.read(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.read(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let k = self.ue()?;
        Some(if k % 2 == 1 { k.div_ceil(2) as i32 } else { -((k / 2) as i32) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_strings_follow_the_registry() {
        assert_eq!(codec("avc1.42001e"), Some(Codec::H264));
        assert_eq!(codec("avc1.64001F"), Some(Codec::H264));
        assert_eq!(codec("avc1"), None, "a bare avc1 is not a codec string");
        assert_eq!(codec("hvc1.1.6.L93.B0"), Some(Codec::Hevc));
        assert_eq!(codec("vp8"), Some(Codec::Vp8));
        assert_eq!(codec("vp09.00.10.08"), Some(Codec::Vp9));
        assert_eq!(codec("vp9"), None);
        assert_eq!(codec("av01.0.04M.08"), Some(Codec::Av1));
        assert_eq!(codec("mp4a.40.2"), Some(Codec::Aac));
        assert_eq!(codec("aac"), None);
        assert_eq!(codec("opus"), Some(Codec::Opus));
        assert_eq!(codec("mp3"), Some(Codec::Mp3));
        assert_eq!(codec("flac"), Some(Codec::Flac));
    }

    #[test]
    fn vp9_strings_give_a_vpcc() {
        let p = vp9_profile("vp09.00.10.08").unwrap();
        assert_eq!((p.profile, p.level, p.bit_depth, p.chroma, p.full_range), (0, 10, 8, 1, false));
        assert_eq!(vpcc(p), vec![1, 0, 0, 0, 0, 10, 0x82, 1, 1, 1, 0, 0]);
        let q = vp9_profile("vp09.02.10.10.01.09.16.09.01").unwrap();
        assert_eq!((q.profile, q.bit_depth, q.primaries, q.transfer, q.matrix, q.full_range), (2, 10, 9, 16, 9, true));
    }

    #[test]
    fn annexb_and_length_prefixed_round_trip() {
        let stream = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 5, 6];
        let units = annexb_units(&stream);
        assert_eq!(units, vec![&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 4, 5, 6][..]]);
        let prefixed = length_prefixed(&units);
        assert_eq!(prefixed_units(&prefixed, 4).unwrap(), units);
        assert_eq!(annexb_units(&annexb(&units)), units);
        assert_eq!(units.iter().map(|u| h264_type(u)).collect::<Vec<_>>(), vec![7, 8, 5]);
        assert!(prefixed_units(&[0, 0, 0, 9, 1], 4).is_none(), "a length past the end");
    }

    #[test]
    fn avcc_gives_its_parameter_sets() {
        let record = [1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 3, 0x67, 0xaa, 0xbb, 1, 0, 2, 0x68, 0xcc];
        let (sets, length) = avcc_parameter_sets(&record).unwrap();
        assert_eq!(length, 4);
        assert_eq!(sets, vec![&[0x67, 0xaa, 0xbb][..], &[0x68, 0xcc][..]]);
        assert!(avcc_parameter_sets(&record[..8]).is_none(), "cut short");
    }

    #[test]
    fn an_sps_gives_the_reorder_window() {
        let sps =
            [0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x44, 0x7b, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x01, 0x40, 0xf1, 0x22, 0x59, 0x60];
        assert_eq!(h264_reorder_depth(&sps), Some(2));
        let baseline =
            [0x67, 0x42, 0xc0, 0x0a, 0xd9, 0x02, 0x84, 0x7e, 0x5c, 0x04, 0x40, 0x00, 0x00, 0x03, 0x00, 0x40, 0x00, 0x00, 0x05, 0x03, 0xc4, 0x89, 0x92];
        assert_eq!(h264_reorder_depth(&baseline), Some(0));
        let no_vui = [0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x44, 0x79];
        assert_eq!(h264_reorder_depth(&no_vui), Some(16));
        assert_eq!(h264_reorder_depth(&sps_with_reorder(5)), Some(5), "the made-up SPS reads back");
        let huge = sps_with_reorder(1000);
        assert_eq!(h264_reorder_depth(&huge), Some(MAX_REORDER));
    }

    fn sps_with_reorder(reorder: u32) -> Vec<u8> {
        let ue = |v: u32| {
            let n = 32 - (v + 1).leading_zeros();
            format!("{}{:0width$b}", "0".repeat(n as usize - 1), v + 1, width = n as usize)
        };
        let sps = [0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x44, 0x7b, 0x01, 0x10, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x01, 0x40, 0xf1, 0x22, 0x59, 0x60];
        let bits: String = sps.iter().map(|b| format!("{b:08b}")).collect();
        let mut out = bits[..162].to_string();
        out += &ue(reorder);
        let max_dec_frame_buffering = ue(4);
        out += &max_dec_frame_buffering;
        out += "1";
        while out.len() % 8 != 0 {
            out.push('0');
        }
        let bytes: Vec<u8> = (0..out.len()).step_by(8).map(|i| u8::from_str_radix(&out[i..i + 8], 2).unwrap()).collect();
        let mut nal = Vec::new();
        let mut zeros = 0;
        for b in bytes {
            if zeros >= 2 && b <= 3 {
                nal.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            nal.push(b);
        }
        nal
    }

    #[test]
    fn a_vp9_key_frame_tells_its_size() {
        let mut bits: Vec<u8> = Vec::new();
        let mut push = |value: u32, n: u32| {
            for i in (0..n).rev() {
                bits.push(((value >> i) & 1) as u8);
            }
        };
        push(2, 2);
        push(0, 2);
        push(0, 1);
        push(0, 1);
        push(1, 1);
        push(0, 1);
        push(0x49_83_42, 24);
        push(1, 3);
        push(0, 1);
        push(63, 16);
        push(47, 16);
        let bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |b, (i, bit)| b | (bit << (7 - i)))).collect();
        assert_eq!(vp9_key_frame_size(&bytes), Some((64, 48)));
        let mut inter = bytes.clone();
        let frame_type_inter = 0b0000_0100;
        inter[0] |= frame_type_inter;
        assert_eq!(vp9_key_frame_size(&inter), None);
    }
}
