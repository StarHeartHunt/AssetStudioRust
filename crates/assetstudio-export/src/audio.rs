use assetstudio_core::classes::{AudioClip, AudioCompressionFormat, FMODSoundType};
use assetstudio_core::io::EndianType;
use assetstudio_core::{AssetStudioError, Result};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub length_sec: f32,
    pub compression_format: String,
    pub sound_type: String,
    pub extension: String,
    pub can_convert_wav: bool,
    pub loop_start_ms: Option<u32>,
    pub loop_end_ms: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub extension: String,
    pub info: AudioInfo,
}

/// Inspects an `AudioClip` and returns metadata without forcing a full transcode.
pub fn probe_audio_clip(clip: &AudioClip) -> AudioInfo {
    let raw = clip.audio_data.get_data().unwrap_or_default();
    let ext = detect_audio_extension(clip, &raw);
    let comp = if clip.version.ge_major(5) {
        format!("{:?}", clip.compression_format)
    } else {
        format!("{:?}", clip.sound_type)
    };

    let mut sample_rate = clip.frequency.max(0) as u32;
    let mut channels = clip.channels.max(0) as u16;
    let mut bits_per_sample = clip.bits_per_sample.max(0) as u16;
    let mut length_sec = clip.length;
    let mut loop_start_ms = None;
    let mut loop_end_ms = None;
    let mut sound_type = format!("{:?}", clip.sound_type);
    let mut can_convert_wav = clip.is_legacy_raw_wav();

    if raw.len() >= 4 && &raw[0..4] == b"FSB5" {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(bank) = fsbex::Bank::new(raw.as_slice()) {
            let fmt = bank.format();
            sound_type = format!("FSB5 ({fmt:?})");
            if let Some(stream) = bank.into_iter().next() {
                sample_rate = stream.sample_rate().get();
                channels = stream.channels().get() as u16;
                let samples = stream.sample_count().get();
                if sample_rate > 0 && length_sec <= 0.0 {
                    length_sec = samples as f32 / sample_rate as f32;
                }
                if let Some(lp) = stream.loop_info() {
                    if sample_rate > 0 {
                        loop_start_ms =
                            Some(((lp.start() as u64 * 1000) / sample_rate as u64) as u32);
                        loop_end_ms =
                            Some(((lp.end().get() as u64 * 1000) / sample_rate as u64) as u32);
                    }
                }
                can_convert_wav = matches!(
                    fmt,
                    fsbex::AudioFormat::Pcm8
                        | fsbex::AudioFormat::Pcm16
                        | fsbex::AudioFormat::Pcm24
                        | fsbex::AudioFormat::Pcm32
                        | fsbex::AudioFormat::PcmFloat
                        | fsbex::AudioFormat::Vorbis
                        | fsbex::AudioFormat::ImaAdpcm
                        | fsbex::AudioFormat::Mpeg
                );
                if bits_per_sample == 0 {
                    bits_per_sample = match fmt {
                        fsbex::AudioFormat::Pcm8 => 8,
                        fsbex::AudioFormat::Pcm24 => 24,
                        fsbex::AudioFormat::Pcm32 | fsbex::AudioFormat::PcmFloat => 32,
                        _ => 16,
                    };
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Ok(bank) = fsb5_wasm::parse_fsb5(&raw) {
            sound_type = format!("FSB5 ({:?})", bank.format);
            if let Some(stream) = bank.streams.first() {
                sample_rate = stream.sample_rate;
                channels = stream.channels;
                if sample_rate > 0 && length_sec <= 0.0 {
                    length_sec = stream.num_samples as f32 / sample_rate as f32;
                }
                if let Some((ls, le)) = stream.loop_points {
                    if sample_rate > 0 {
                        loop_start_ms = Some(((ls as u64 * 1000) / sample_rate as u64) as u32);
                        loop_end_ms = Some(((le as u64 * 1000) / sample_rate as u64) as u32);
                    }
                }
                can_convert_wav = matches!(
                    bank.format,
                    fsb5_wasm::Fsb5Format::Pcm8
                        | fsb5_wasm::Fsb5Format::Pcm16
                        | fsb5_wasm::Fsb5Format::Pcm24
                        | fsb5_wasm::Fsb5Format::Pcm32
                        | fsb5_wasm::Fsb5Format::PcmFloat
                        | fsb5_wasm::Fsb5Format::ImaAdpcm
                        | fsb5_wasm::Fsb5Format::Mpeg
                );
                if bits_per_sample == 0 {
                    bits_per_sample = match bank.format {
                        fsb5_wasm::Fsb5Format::Pcm8 => 8,
                        fsb5_wasm::Fsb5Format::Pcm24 => 24,
                        fsb5_wasm::Fsb5Format::Pcm32 | fsb5_wasm::Fsb5Format::PcmFloat => 32,
                        _ => 16,
                    };
                }
            }
        }
    } else if raw.len() >= 4 && (&raw[0..4] == b"OggS" || &raw[0..4] == b"RIFF" || &raw[0..4] == b"fLaC" || raw[0] == 0xFF || &raw[0..3] == b"ID3") {
        can_convert_wav = true;
    }

    AudioInfo {
        sample_rate,
        channels,
        bits_per_sample,
        length_sec,
        compression_format: comp,
        sound_type,
        extension: ext,
        can_convert_wav,
        loop_start_ms,
        loop_end_ms,
    }
}

/// Converts an `AudioClip` to standard PCM/IEEE-Float WAV bytes (when `convert_to_wav == true`)
/// or extracts its native container/raw stream.
pub fn extract_audio_clip(clip: &AudioClip, convert_to_wav: bool) -> Result<DecodedAudio> {
    let mut raw = clip.audio_data.get_data()?;
    if raw.is_empty() {
        return Err(AssetStudioError::InvalidData("empty AudioClip data".into()));
    }
    let info = probe_audio_clip(clip);

    // 1. Legacy Unity < 2.6 raw WAV
    if clip.is_legacy_raw_wav() {
        if clip.audio_data.endian == EndianType::BigEndian && clip.format != 1 {
            for chunk in raw.chunks_exact_mut(2) {
                chunk.swap(0, 1);
            }
        }
        let channels = ((clip.format + 1) / 2).max(1) as u16;
        let bits = if clip.format == 1 { 8u16 } else { 16u16 };
        let sample_rate = clip.frequency.max(8000) as u32;
        let wav = build_wav_header_and_data(&raw, 1, channels, sample_rate, bits);
        return Ok(DecodedAudio {
            bytes: wav,
            mime_type: "audio/wav".to_string(),
            extension: ".wav".to_string(),
            info,
        });
    }

    // 2. Already WAV
    if raw.len() >= 12 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WAVE" {
        return Ok(DecodedAudio {
            bytes: raw,
            mime_type: "audio/wav".to_string(),
            extension: ".wav".to_string(),
            info,
        });
    }

    // 3. FSB5 container
    if raw.len() >= 4 && &raw[0..4] == b"FSB5" {
        if !convert_to_wav {
            return Ok(DecodedAudio {
                bytes: raw,
                mime_type: "application/octet-stream".to_string(),
                extension: ".fsb".to_string(),
                info,
            });
        }

        if let Ok(wav) = decode_fsb5_to_wav(&raw, clip.subsound_index.max(0) as usize) {
            return Ok(DecodedAudio {
                bytes: wav,
                mime_type: "audio/wav".to_string(),
                extension: ".wav".to_string(),
                info,
            });
        }
        // Fallback: if fsbex can output Ogg/PCM directly, return Ogg if symphonia failed
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(bank) = fsbex::Bank::new(raw.as_slice()) {
            let target_idx = clip.subsound_index.max(0) as usize;
            let mut iter = bank.into_iter();
            let chosen = iter.nth(target_idx).or_else(|| {
                fsbex::Bank::new(raw.as_slice())
                    .ok()
                    .and_then(|b| b.into_iter().next())
            });
            if let Some(stream) = chosen {
                let mut encoded = Vec::new();
                if stream.write(&mut encoded).is_ok() && !encoded.is_empty() {
                    let is_ogg = encoded.starts_with(b"OggS");
                    return Ok(DecodedAudio {
                        bytes: encoded,
                        mime_type: if is_ogg { "audio/ogg" } else { "audio/wav" }.to_string(),
                        extension: if is_ogg { ".ogg" } else { ".wav" }.to_string(),
                        info,
                    });
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Ok(bank) = fsb5_wasm::parse_fsb5(&raw) {
            if bank.format == fsb5_wasm::Fsb5Format::Mpeg {
                let idx = clip.subsound_index.max(0) as usize;
                if let Some(stream) = bank.streams.get(idx).or_else(|| bank.streams.first()) {
                    let end = (stream.data_start + stream.data_len).min(raw.len());
                    if stream.data_start < end {
                        return Ok(DecodedAudio {
                            bytes: raw[stream.data_start..end].to_vec(),
                            mime_type: "audio/mpeg".to_string(),
                            extension: ".mp3".to_string(),
                            info,
                        });
                    }
                }
            } else if bank.format == fsb5_wasm::Fsb5Format::Vorbis {
                return Err(AssetStudioError::Unsupported(
                    "FSB5 Vorbis decoding requires the Desktop/CLI build (WebAssembly supports PCM/ADPCM/MPEG/Ogg/MP3/WAV)".into(),
                ));
            }
        }
    }

    // 4. Non-FSB compressed stream (Ogg/MP3/M4A/FLAC)
    if convert_to_wav {
        let hint_ext = info.extension.trim_start_matches('.');
        if let Ok(wav) = transcode_with_symphonia(&raw, Some(hint_ext)) {
            return Ok(DecodedAudio {
                bytes: wav,
                mime_type: "audio/wav".to_string(),
                extension: ".wav".to_string(),
                info,
            });
        }
    }

    let mime = match info.extension.as_str() {
        ".ogg" => "audio/ogg",
        ".mp3" => "audio/mpeg",
        ".m4a" => "audio/mp4",
        ".flac" => "audio/flac",
        ".wav" => "audio/wav",
        _ => "application/octet-stream",
    }
    .to_string();

    Ok(DecodedAudio {
        bytes: raw,
        mime_type: mime,
        extension: info.extension.clone(),
        info,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_fsb5_to_wav(raw: &[u8], subsound_index: usize) -> Result<Vec<u8>> {
    let bank = fsbex::Bank::new(raw)
        .map_err(|e| AssetStudioError::InvalidData(format!("FSB5 parse error: {e}")))?;
    let fmt = bank.format();
    let stream = bank
        .into_iter()
        .nth(subsound_index)
        .or_else(|| fsbex::Bank::new(raw).ok()?.into_iter().next())
        .ok_or_else(|| AssetStudioError::InvalidData("FSB5 contains no streams".into()))?;

    match fmt {
        fsbex::AudioFormat::Pcm8
        | fsbex::AudioFormat::Pcm16
        | fsbex::AudioFormat::Pcm24
        | fsbex::AudioFormat::Pcm32
        | fsbex::AudioFormat::PcmFloat => {
            let mut wav = Vec::new();
            stream
                .write(&mut wav)
                .map_err(|e| AssetStudioError::InvalidData(format!("FSB5 PCM write error: {e}")))?;
            Ok(wav)
        }
        fsbex::AudioFormat::Vorbis => {
            let mut ogg = Vec::new();
            stream
                .write(&mut ogg)
                .map_err(|e| AssetStudioError::InvalidData(format!("FSB5 Vorbis write error: {e}")))?;
            transcode_with_symphonia(&ogg, Some("ogg"))
        }
        _ => Err(AssetStudioError::Unsupported(format!(
            "FSB5 format {fmt:?} decoding is not implemented in pure Rust"
        ))),
    }
}

#[cfg(target_arch = "wasm32")]
fn decode_fsb5_to_wav(raw: &[u8], subsound_index: usize) -> Result<Vec<u8>> {
    let bank = fsb5_wasm::parse_fsb5(raw)?;
    let stream = bank
        .streams
        .get(subsound_index)
        .or_else(|| bank.streams.first())
        .ok_or_else(|| AssetStudioError::InvalidData("FSB5 contains no streams".into()))?;
    let end = (stream.data_start + stream.data_len).min(raw.len());
    if stream.data_start >= end {
        return Err(AssetStudioError::InvalidData("empty FSB5 stream payload".into()));
    }
    let payload = &raw[stream.data_start..end];
    match bank.format {
        fsb5_wasm::Fsb5Format::Pcm8 => Ok(build_wav_header_and_data(
            payload,
            1,
            stream.channels,
            stream.sample_rate,
            8,
        )),
        fsb5_wasm::Fsb5Format::Pcm16 => {
            let mut data = payload.to_vec();
            if bank.flags & 0x01 != 0 {
                for chunk in data.chunks_exact_mut(2) {
                    chunk.swap(0, 1);
                }
            }
            Ok(build_wav_header_and_data(
                &data,
                1,
                stream.channels,
                stream.sample_rate,
                16,
            ))
        }
        fsb5_wasm::Fsb5Format::Pcm24 => Ok(build_wav_header_and_data(
            payload,
            1,
            stream.channels,
            stream.sample_rate,
            24,
        )),
        fsb5_wasm::Fsb5Format::Pcm32 => Ok(build_wav_header_and_data(
            payload,
            1,
            stream.channels,
            stream.sample_rate,
            32,
        )),
        fsb5_wasm::Fsb5Format::PcmFloat => Ok(build_wav_header_and_data(
            payload,
            3,
            stream.channels,
            stream.sample_rate,
            32,
        )),
        fsb5_wasm::Fsb5Format::ImaAdpcm => {
            let pcm = fsb5_wasm::decode_ima_adpcm(payload, stream.channels as usize);
            Ok(build_wav_header_and_data(
                &pcm,
                1,
                stream.channels,
                stream.sample_rate,
                16,
            ))
        }
        fsb5_wasm::Fsb5Format::Mpeg => transcode_with_symphonia(payload, Some("mp3")),
        other => Err(AssetStudioError::Unsupported(format!(
            "FSB5 format {other:?} decoding is not available in WebAssembly"
        ))),
    }
}

#[cfg(target_arch = "wasm32")]
mod fsb5_wasm {
    use assetstudio_core::{AssetStudioError, Result};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fsb5Format {
        Unknown,
        Pcm8,
        Pcm16,
        Pcm24,
        Pcm32,
        PcmFloat,
        GcAdpcm,
        ImaAdpcm,
        Vag,
        Hevag,
        Xma,
        Mpeg,
        Celt,
        At9,
        Xwma,
        Vorbis,
        Fadpcm,
        Opus,
    }

    impl Fsb5Format {
        fn from_u32(v: u32) -> Self {
            match v {
                1 => Self::Pcm8,
                2 => Self::Pcm16,
                3 => Self::Pcm24,
                4 => Self::Pcm32,
                5 => Self::PcmFloat,
                6 => Self::GcAdpcm,
                7 => Self::ImaAdpcm,
                8 => Self::Vag,
                9 => Self::Hevag,
                10 => Self::Xma,
                11 => Self::Mpeg,
                12 => Self::Celt,
                13 => Self::At9,
                14 => Self::Xwma,
                15 => Self::Vorbis,
                16 => Self::Fadpcm,
                17 => Self::Opus,
                _ => Self::Unknown,
            }
        }
    }

    pub struct Fsb5Stream {
        pub sample_rate: u32,
        pub channels: u16,
        pub num_samples: u32,
        pub loop_points: Option<(u32, u32)>,
        pub data_start: usize,
        pub data_len: usize,
    }

    pub struct Fsb5Bank {
        pub format: Fsb5Format,
        pub flags: u32,
        pub streams: Vec<Fsb5Stream>,
    }

    fn read_u32_le(data: &[u8], off: usize) -> Result<u32> {
        let slice = data
            .get(off..off + 4)
            .ok_or_else(|| AssetStudioError::InvalidData("truncated FSB5 header".into()))?;
        Ok(u32::from_le_bytes(slice.try_into().unwrap()))
    }

    fn read_u64_le(data: &[u8], off: usize) -> Result<u64> {
        let slice = data
            .get(off..off + 8)
            .ok_or_else(|| AssetStudioError::InvalidData("truncated FSB5 stream header".into()))?;
        Ok(u64::from_le_bytes(slice.try_into().unwrap()))
    }

    pub fn parse_fsb5(raw: &[u8]) -> Result<Fsb5Bank> {
        if raw.len() < 60 || &raw[0..4] != b"FSB5" {
            return Err(AssetStudioError::InvalidData("invalid FSB5 magic".into()));
        }
        let version = read_u32_le(raw, 4)?;
        let num_streams = read_u32_le(raw, 8)? as usize;
        let stream_headers_size = read_u32_le(raw, 12)? as usize;
        let name_table_size = read_u32_le(raw, 16)? as usize;
        let total_data_size = read_u32_le(raw, 20)? as usize;
        let format = Fsb5Format::from_u32(read_u32_le(raw, 24)?);

        let (flags, base_header_size) = match version {
            0 => (0u32, 64usize),
            1 => (read_u32_le(raw, 32)?, 60usize),
            _ => {
                return Err(AssetStudioError::Unsupported(format!(
                    "unsupported FSB5 version {version}"
                )));
            }
        };

        let data_section_start = base_header_size + stream_headers_size + name_table_size;
        if num_streams == 0 || data_section_start > raw.len() {
            return Err(AssetStudioError::InvalidData("invalid FSB5 table layout".into()));
        }

        let mut pos = base_header_size;
        let mut parsed = Vec::with_capacity(num_streams);
        for _ in 0..num_streams {
            let bits = read_u64_le(raw, pos)?;
            pos += 8;
            let mut has_chunks = (bits & 1) != 0;
            let sr_flag = ((bits >> 1) & 0x0F) as u32;
            let ch_flag = ((bits >> 5) & 0x03) as u32;
            let data_offset = (((bits >> 7) & 0x07FF_FFFF) as usize) * 32;
            let num_samples = ((bits >> 34) & 0x3FFF_FFFF) as u32;

            let mut sample_rate = match sr_flag {
                0 => 4000,
                1 => 8000,
                2 => 11000,
                3 => 11025,
                4 => 16000,
                5 => 22050,
                6 => 24000,
                7 => 32000,
                8 => 44100,
                9 => 48000,
                10 => 96000,
                _ => 44100,
            };
            let mut channels: u16 = match ch_flag {
                0 => 1,
                1 => 2,
                2 => 6,
                3 => 8,
                _ => 1,
            };
            let mut loop_points = None;

            while has_chunks {
                let chunk_hdr = read_u32_le(raw, pos)?;
                pos += 4;
                has_chunks = (chunk_hdr & 1) != 0;
                let chunk_size = ((chunk_hdr >> 1) & 0x00FF_FFFF) as usize;
                let chunk_type = (chunk_hdr >> 25) & 0x7F;
                if pos + chunk_size > raw.len() {
                    break;
                }
                match chunk_type {
                    1 if chunk_size >= 1 => {
                        channels = raw[pos] as u16;
                    }
                    2 if chunk_size >= 4 => {
                        sample_rate = read_u32_le(raw, pos)?;
                    }
                    3 if chunk_size >= 8 => {
                        let start = read_u32_le(raw, pos)?;
                        let end = read_u32_le(raw, pos + 4)?;
                        loop_points = Some((start, end));
                    }
                    _ => {}
                }
                pos += chunk_size;
            }

            parsed.push((sample_rate, channels, num_samples, loop_points, data_offset));
        }

        let mut streams = Vec::with_capacity(parsed.len());
        for i in 0..parsed.len() {
            let (sample_rate, channels, num_samples, loop_points, offset) = parsed[i];
            let next_offset = if i + 1 < parsed.len() {
                parsed[i + 1].4
            } else {
                total_data_size
            };
            let data_len = next_offset.saturating_sub(offset);
            streams.push(Fsb5Stream {
                sample_rate,
                channels,
                num_samples,
                loop_points,
                data_start: data_section_start + offset,
                data_len,
            });
        }

        Ok(Fsb5Bank {
            format,
            flags,
            streams,
        })
    }

    const IMA_STEP_TABLE: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60,
        66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
        408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707,
        1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132,
        7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623,
        27086, 29794, 32767,
    ];
    const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

    pub fn decode_ima_adpcm(data: &[u8], channels: usize) -> Vec<u8> {
        let ch = channels.max(1);
        let block_size = 36 * ch;
        let mut out = Vec::new();
        for block in data.chunks_exact(block_size) {
            let mut pred = vec![0i32; ch];
            let mut idx = vec![0i32; ch];
            for c in 0..ch {
                pred[c] = i16::from_le_bytes([block[c * 4], block[c * 4 + 1]]) as i32;
                idx[c] = (block[c * 4 + 2] as i32).clamp(0, 88);
            }
            for &p in &pred {
                out.extend_from_slice(&(p as i16).to_le_bytes());
            }
            let payload = &block[ch * 4..];
            for step_grp in 0..8 {
                let mut ch_samples = vec![[0i16; 8]; ch];
                for c in 0..ch {
                    let word_off = (step_grp * ch + c) * 4;
                    for b in 0..4 {
                        let byte = payload[word_off + b];
                        for n in 0..2 {
                            let nibble = if n == 0 { byte & 0x0F } else { byte >> 4 } as usize;
                            let step = IMA_STEP_TABLE[idx[c] as usize];
                            let mut diff = step >> 3;
                            if nibble & 1 != 0 {
                                diff += step >> 2;
                            }
                            if nibble & 2 != 0 {
                                diff += step >> 1;
                            }
                            if nibble & 4 != 0 {
                                diff += step;
                            }
                            if nibble & 8 != 0 {
                                pred[c] -= diff;
                            } else {
                                pred[c] += diff;
                            }
                            pred[c] = pred[c].clamp(-32768, 32767);
                            idx[c] = (idx[c] + IMA_INDEX_TABLE[nibble]).clamp(0, 88);
                            ch_samples[c][b * 2 + n] = pred[c] as i16;
                        }
                    }
                }
                for s in 0..8 {
                    for c in 0..ch {
                        out.extend_from_slice(&ch_samples[c][s].to_le_bytes());
                    }
                }
            }
        }
        out
    }
}

fn transcode_with_symphonia(data: &[u8], hint_ext: Option<&str>) -> Result<Vec<u8>> {
    let owned = data.to_vec();
    let mss = MediaSourceStream::new(Box::new(Cursor::new(owned)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        if !ext.is_empty() {
            hint.with_extension(ext);
        }
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| AssetStudioError::InvalidData(format!("audio probe error: {e}")))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| AssetStudioError::InvalidData("no supported audio track found".into()))?;
    let track_id = track.id;

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AssetStudioError::InvalidData(format!("audio decoder init error: {e}")))?;

    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(44100);
    let mut channels = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(2);
    let mut pcm16: Vec<u8> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                channels = spec.channels.count() as u16;
                let mut sample_buf = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
                sample_buf.copy_interleaved_ref(decoded);
                for &s in sample_buf.samples() {
                    pcm16.extend_from_slice(&s.to_le_bytes());
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if pcm16.is_empty() {
        return Err(AssetStudioError::InvalidData(
            "decoded audio contains 0 PCM samples".into(),
        ));
    }

    Ok(build_wav_header_and_data(&pcm16, 1, channels, sample_rate, 16))
}

pub fn build_wav_header_and_data(
    pcm_data: &[u8],
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
) -> Vec<u8> {
    let data_size = pcm_data.len() as u32;
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * block_align as u32;
    let mut out = Vec::with_capacity(44 + pcm_data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(data_size + 36).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&audio_format.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(pcm_data);
    out
}

pub fn detect_audio_extension(clip: &AudioClip, raw: &[u8]) -> String {
    if clip.is_legacy_raw_wav() {
        return ".wav".to_string();
    }
    if raw.len() >= 4 {
        if &raw[0..4] == b"FSB5" || &raw[0..4] == b"FSB4" {
            return ".fsb".to_string();
        }
        if &raw[0..4] == b"OggS" {
            return ".ogg".to_string();
        }
        if &raw[0..4] == b"RIFF" {
            return ".wav".to_string();
        }
        if &raw[0..4] == b"fLaC" {
            return ".flac".to_string();
        }
        if &raw[0..3] == b"ID3" || (raw[0] == 0xFF && (raw[1] & 0xE0) == 0xE0) {
            return ".mp3".to_string();
        }
    }
    if clip.version.lt_major(5) {
        return match clip.sound_type {
            FMODSoundType::ACC => ".m4a",
            FMODSoundType::AIFF => ".aif",
            FMODSoundType::ASF => ".wma",
            FMODSoundType::FLAC => ".flac",
            FMODSoundType::FSB | FMODSoundType::AUDIOQUEUE => ".fsb",
            FMODSoundType::IT => ".it",
            FMODSoundType::MOD => ".mod",
            FMODSoundType::MPEG => ".mp3",
            FMODSoundType::OGGVORBIS => ".ogg",
            FMODSoundType::S3M => ".s3m",
            FMODSoundType::WAV => ".wav",
            FMODSoundType::XM => ".xm",
            FMODSoundType::XMA => ".xma",
            FMODSoundType::VAG => ".vag",
            FMODSoundType::Unknown => ".AudioClip",
        }
        .to_string();
    }
    if clip.compression_format == AudioCompressionFormat::AAC {
        return ".m4a".to_string();
    }
    ".AudioClip".to_string()
}
