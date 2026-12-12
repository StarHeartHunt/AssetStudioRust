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
                        loop_start_ms = Some(((lp.start() as u64 * 1000) / sample_rate as u64) as u32);
                        loop_end_ms = Some(((lp.end().get() as u64 * 1000) / sample_rate as u64) as u32);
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
