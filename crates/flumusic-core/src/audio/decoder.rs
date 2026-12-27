use std::sync::{Arc, Mutex};
use std::time::Instant;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::domain::{AudioCodec, PlaybackError};
use crate::logging;

use super::ring_buffer::{DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE_HZ};

/// Pure-Rust audio decoder interface producing stereo `48_000 Hz` interleaved `f32` PCM.
pub trait AudioDecoder: Send {
    /// Decodes the next chunk of stereo `48_000 Hz` PCM samples into `out`.
    ///
    /// Returns `Ok(true)` when samples were written to `out`, or `Ok(false)` on clean EOF.
    fn next_pcm_chunk(&mut self, out: &mut Vec<f32>) -> Result<bool, PlaybackError>;

    /// Seeks the underlying demuxer/decoder to `position_ms`.
    fn seek_ms(&mut self, position_ms: u64) -> Result<(), PlaybackError>;

    /// Returns the normalized output sample rate in Hertz (`48_000`).
    fn sample_rate_hz(&self) -> u32;

    /// Returns the normalized output channel count (`2`).
    fn channels(&self) -> u16;
}

/// [`AudioDecoder`] implementation backed by `symphonia`.
pub struct SymphoniaAudioDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    codec_hint: Option<AudioCodec>,
    sample_buf: Option<SampleBuffer<f32>>,
    error_sink: Option<Arc<Mutex<Option<PlaybackError>>>>,
}

impl SymphoniaAudioDecoder {
    /// Probes and opens `source` with an optional container/codec hint.
    pub fn open(
        source: Box<dyn MediaSource>,
        codec_hint: Option<AudioCodec>,
    ) -> Result<Self, PlaybackError> {
        Self::open_with_error_sink(source, codec_hint, None)
    }

    /// Probes and opens `source` with an optional container/codec hint and shared I/O error sink.
    pub fn open_with_error_sink(
        source: Box<dyn MediaSource>,
        codec_hint: Option<AudioCodec>,
        error_sink: Option<Arc<Mutex<Option<PlaybackError>>>>,
    ) -> Result<Self, PlaybackError> {
        let open_started = Instant::now();
        let byte_len = source.byte_len();
        let mss = MediaSourceStream::new(
            source,
            MediaSourceStreamOptions {
                buffer_len: 262_144,
            },
        );
        let mut hint = Hint::new();
        let ext = codec_hint.and_then(codec_to_extension);
        let mime = codec_hint.map(codec_to_mime);
        if let Some(ext) = ext {
            hint.with_extension(ext);
        }
        if let Some(mime) = mime {
            hint.mime_type(mime);
        }

        logging::info(&format!(
            "decoder open codec_hint={codec_hint:?} ext={ext:?} mime={mime:?} initial_byte_len={byte_len:?}"
        ));

        let format_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };

        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &MetadataOptions::default())
            .map_err(|err| {
                let err_str = logging::redact_sensitive_text(&err.to_string());
                logging::error(&format!(
                    "decoder probe_failed codec_hint={codec_hint:?} reason={err_str}"
                ));
                if let Some(underlying) = take_error_from_sink(&error_sink) {
                    return underlying;
                }
                PlaybackError::DecodeFailed {
                    codec: codec_hint,
                    detail: format!("failed to probe audio container: {err_str}"),
                    recoverable: false,
                }
            })?;

        let format = probed.format;
        let mut candidates: Vec<(usize, bool)> = format
            .tracks()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.codec_params.codec != CODEC_TYPE_NULL)
            .map(|(idx, t)| {
                let has_audio_params =
                    t.codec_params.sample_rate.is_some() || t.codec_params.channels.is_some();
                (idx, has_audio_params)
            })
            .collect();

        if candidates.is_empty() {
            logging::error(&format!(
                "decoder no_audio_track codec_hint={codec_hint:?} track_count={}",
                format.tracks().len()
            ));
            return Err(PlaybackError::DecodeFailed {
                codec: codec_hint,
                detail: "no supported audio track found in container".to_string(),
                recoverable: false,
            });
        }

        // Prioritize tracks that advertise audio sample_rate or channels (e.g., muxed MP4 itag=18
        // where track 0 may be video without audio parameters).
        candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        struct SelectedAudioTrack {
            id: u32,
            codec: symphonia::core::codecs::CodecType,
            sample_rate: Option<u32>,
            channels: Option<usize>,
            decoder: Box<dyn Decoder>,
        }

        let mut selected: Option<SelectedAudioTrack> = None;
        let mut last_codec_err: Option<String> = None;

        for (idx, _) in candidates {
            let Some(track) = format.tracks().get(idx) else {
                continue;
            };
            match symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
            {
                Ok(decoder) => {
                    selected = Some(SelectedAudioTrack {
                        id: track.id,
                        codec: track.codec_params.codec,
                        sample_rate: track.codec_params.sample_rate,
                        channels: track.codec_params.channels.map(|c| c.count()),
                        decoder,
                    });
                    break;
                }
                Err(err) => {
                    let err_str = logging::redact_sensitive_text(&err.to_string());
                    logging::debug(&format!(
                        "decoder skipping_track codec_hint={codec_hint:?} track_id={} track_codec={:?} sample_rate={:?} ch={:?} reason={err_str}",
                        track.id,
                        track.codec_params.codec,
                        track.codec_params.sample_rate,
                        track.codec_params.channels.map(|c| c.count()),
                    ));
                    last_codec_err = Some(err_str);
                }
            }
        }

        let Some(SelectedAudioTrack {
            id: track_id,
            codec: track_codec,
            sample_rate: track_rate,
            channels: track_channels,
            decoder,
        }) = selected
        else {
            let reason = last_codec_err.unwrap_or_else(|| "no supported codec".to_string());
            logging::error(&format!(
                "decoder codec_init_failed codec_hint={codec_hint:?} track_count={} reason={reason}",
                format.tracks().len()
            ));
            return Err(PlaybackError::DecodeFailed {
                codec: codec_hint,
                detail: format!("failed to initialize decoder: {reason}"),
                recoverable: false,
            });
        };

        let elapsed_ms = open_started.elapsed().as_millis();
        logging::info(&format!(
            "decoder opened codec_hint={codec_hint:?} track_id={track_id} track_codec={track_codec:?} sample_rate={track_rate:?} ch={track_channels:?} elapsed_ms={elapsed_ms}"
        ));

        Ok(Self {
            format,
            decoder,
            track_id,
            codec_hint,
            sample_buf: None,
            error_sink,
        })
    }
}

impl AudioDecoder for SymphoniaAudioDecoder {
    fn next_pcm_chunk(&mut self, out: &mut Vec<f32>) -> Result<bool, PlaybackError> {
        out.clear();

        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(ref io_err))
                    if io_err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => {
                    let err_str = logging::redact_sensitive_text(&err.to_string());
                    logging::error(&format!(
                        "decoder demux_packet_failed codec_hint={:?} reason={err_str}",
                        self.codec_hint
                    ));
                    if let Some(underlying) = take_error_from_sink(&self.error_sink) {
                        return Err(underlying);
                    }
                    return Err(PlaybackError::DecodeFailed {
                        codec: self.codec_hint,
                        detail: format!("demuxer packet error: {err_str}"),
                        recoverable: false,
                    });
                }
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            let audio_buf = match self.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymphoniaError::IoError(ref io_err))
                    if io_err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => {
                    let err_str = logging::redact_sensitive_text(&err.to_string());
                    logging::error(&format!(
                        "decoder decode_packet_failed codec_hint={:?} reason={err_str}",
                        self.codec_hint
                    ));
                    return Err(PlaybackError::DecodeFailed {
                        codec: self.codec_hint,
                        detail: format!("decoder error: {err_str}"),
                        recoverable: false,
                    });
                }
            };

            if audio_buf.frames() == 0 {
                continue;
            }

            let spec = *audio_buf.spec();
            let src_channels = u16::try_from(spec.channels.count()).unwrap_or(DEFAULT_CHANNELS);
            let src_rate = spec.rate;
            let capacity = audio_buf.capacity();

            let sbuf = match self.sample_buf.as_mut() {
                Some(existing) if existing.capacity() >= capacity => existing,
                _ => self
                    .sample_buf
                    .insert(SampleBuffer::<f32>::new(capacity as u64, spec)),
            };
            sbuf.copy_interleaved_ref(audio_buf);

            convert_to_stereo_48k(sbuf.samples(), src_channels, src_rate, out);
            if !out.is_empty() {
                return Ok(true);
            }
        }
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<(), PlaybackError> {
        let seconds = position_ms / 1_000;
        let frac = ((position_ms % 1_000) as f64) / 1_000.0;
        self.format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time: Time::new(seconds, frac),
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|err| {
                let err_str = logging::redact_sensitive_text(&err.to_string());
                logging::warn(&format!(
                    "decoder seek_failed codec_hint={:?} position_ms={position_ms} reason={err_str}",
                    self.codec_hint
                ));
                if let Some(underlying) = take_error_from_sink(&self.error_sink) {
                    return underlying;
                }
                PlaybackError::DecodeFailed {
                    codec: self.codec_hint,
                    detail: format!("seek failed at {position_ms} ms: {err_str}"),
                    recoverable: true,
                }
            })?;
        self.decoder.reset();
        Ok(())
    }

    fn sample_rate_hz(&self) -> u32 {
        DEFAULT_SAMPLE_RATE_HZ
    }

    fn channels(&self) -> u16 {
        DEFAULT_CHANNELS
    }
}

/// Normalizes interleaved `f32` PCM from `(src_channels, src_sample_rate_hz)` into
/// stereo (`2` channels) at `48_000 Hz`.
///
/// - Mono input duplicates each sample to Left and Right.
/// - Multi-channel input (`> 2` channels) keeps the first 2 channels.
/// - Sample rates other than `48_000 Hz` are linearly resampled.
pub fn convert_to_stereo_48k(
    input: &[f32],
    src_channels: u16,
    src_sample_rate_hz: u32,
    out: &mut Vec<f32>,
) {
    out.clear();
    let ch = usize::from(src_channels);
    if input.is_empty() || ch == 0 || src_sample_rate_hz == 0 {
        return;
    }

    let src_frames = input.len() / ch;
    if src_frames == 0 {
        return;
    }

    if src_sample_rate_hz == DEFAULT_SAMPLE_RATE_HZ {
        out.reserve(src_frames.saturating_mul(2));
        for frame_idx in 0..src_frames {
            let (l, r) = read_stereo_frame(input, ch, frame_idx);
            out.push(l);
            out.push(r);
        }
        return;
    }

    let dst_frames_u64 = ((src_frames as u64).saturating_mul(u64::from(DEFAULT_SAMPLE_RATE_HZ)))
        / u64::from(src_sample_rate_hz);
    let dst_frames = usize::try_from(dst_frames_u64.max(1)).unwrap_or(usize::MAX / 2);
    out.reserve(dst_frames.saturating_mul(2));

    let ratio = f64::from(src_sample_rate_hz) / f64::from(DEFAULT_SAMPLE_RATE_HZ);
    let last_src = src_frames - 1;

    for dst_idx in 0..dst_frames {
        let src_pos = (dst_idx as f64) * ratio;
        let idx0 = (src_pos.floor() as usize).min(last_src);
        let idx1 = idx0.saturating_add(1).min(last_src);
        let frac = (src_pos - (idx0 as f64)) as f32;

        let (l0, r0) = read_stereo_frame(input, ch, idx0);
        let (l1, r1) = read_stereo_frame(input, ch, idx1);
        out.push(l0 + (l1 - l0) * frac);
        out.push(r0 + (r1 - r0) * frac);
    }
}

fn read_stereo_frame(input: &[f32], ch: usize, frame_idx: usize) -> (f32, f32) {
    let base = frame_idx.saturating_mul(ch);
    let left = input.get(base).copied().unwrap_or(0.0);
    if ch == 1 {
        (left, left)
    } else {
        let right = input.get(base.saturating_add(1)).copied().unwrap_or(0.0);
        (left, right)
    }
}

fn codec_to_extension(codec: AudioCodec) -> Option<&'static str> {
    match codec {
        AudioCodec::Aac => Some("m4a"),
        AudioCodec::Mp3 => Some("mp3"),
        AudioCodec::Flac => Some("flac"),
        AudioCodec::Pcm => Some("wav"),
        AudioCodec::Opus => Some("webm"),
    }
}

fn codec_to_mime(codec: AudioCodec) -> &'static str {
    match codec {
        AudioCodec::Aac => "audio/mp4",
        AudioCodec::Mp3 => "audio/mpeg",
        AudioCodec::Flac => "audio/flac",
        AudioCodec::Pcm => "audio/wav",
        AudioCodec::Opus => "audio/webm",
    }
}

fn take_error_from_sink(sink: &Option<Arc<Mutex<Option<PlaybackError>>>>) -> Option<PlaybackError> {
    let sink = sink.as_ref()?;
    let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
    guard.take()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use crate::audio::stream_reader::RangeHttpStreamReader;
    use crate::domain::{AudioQuality, ProviderId, StreamSource, TrackId};
    use crate::providers::http::{HttpBytesResponse, HttpClient, HttpRequest, HttpResponse};

    use super::*;

    fn build_pcm16_wav(sample_rate_hz: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data_bytes = (samples.len() * 2) as u32;
        let byte_rate = sample_rate_hz * u32::from(channels) * 2;
        let block_align = channels * 2;
        let riff_size = 36 + data_bytes;

        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&sample_rate_hz.to_le_bytes());
        wav.extend_from_slice(&byte_rate.to_le_bytes());
        wav.extend_from_slice(&block_align.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        wav
    }

    struct InMemoryRangeHttp {
        bytes: Vec<u8>,
    }

    impl HttpClient for InMemoryRangeHttp {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            unreachable!()
        }

        fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
            let total = self.bytes.len();
            let range_val = request
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("range"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("bytes=0-");
            let (_, spec) = range_val.split_once('=').unwrap();
            let (s, e) = spec.split_once('-').unwrap();
            let start: usize = s.parse().unwrap();
            let end: usize = e
                .parse::<usize>()
                .unwrap_or(total.saturating_sub(1))
                .min(total.saturating_sub(1));
            Ok(HttpBytesResponse {
                status: 206,
                headers: vec![(
                    "Content-Range".to_string(),
                    format!("bytes {start}-{end}/{total}"),
                )],
                body: self.bytes[start..=end].to_vec(),
            })
        }
    }

    #[test]
    fn convert_to_stereo_48k_handles_mono_multichannel_and_resampling() {
        let mut out = Vec::new();
        convert_to_stereo_48k(&[0.25, -0.5], 1, 48_000, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);

        // >2 channels keeps first 2.
        convert_to_stereo_48k(&[0.1, 0.2, 0.9, 0.8], 4, 48_000, &mut out);
        assert_eq!(out, vec![0.1, 0.2]);

        // 24 kHz mono -> 48 kHz stereo doubles frame count.
        convert_to_stereo_48k(&[0.0, 1.0, 0.0], 1, 24_000, &mut out);
        assert_eq!(out.len(), 12); // 6 stereo frames
        assert!((out[0] - 0.0).abs() < 1e-6);
        assert!((out[2] - 0.5).abs() < 1e-6);
        assert!((out[4] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn decodes_mono_24k_and_stereo_44k_and_stereo_48k_wav_buffers() {
        for (rate, ch, frames) in [
            (24_000u32, 1u16, 480usize),
            (44_100, 2, 882),
            (48_000, 2, 960),
        ] {
            let mut raw = Vec::with_capacity(frames * usize::from(ch));
            for i in 0..frames {
                let val = ((i % 100) as i16) * 200;
                for _ in 0..ch {
                    raw.push(val);
                }
            }
            let wav = build_pcm16_wav(rate, ch, &raw);
            let mut decoder =
                SymphoniaAudioDecoder::open(Box::new(Cursor::new(wav)), Some(AudioCodec::Pcm))
                    .unwrap();
            assert_eq!(decoder.sample_rate_hz(), 48_000);
            assert_eq!(decoder.channels(), 2);

            let mut total_samples = 0usize;
            let mut pcm = Vec::new();
            while decoder.next_pcm_chunk(&mut pcm).unwrap() {
                assert_eq!(pcm.len() % 2, 0);
                total_samples += pcm.len();
            }
            assert!(total_samples > 0);
            // Clean EOF on subsequent call.
            assert!(!decoder.next_pcm_chunk(&mut pcm).unwrap());
        }
    }

    #[test]
    fn decodes_and_seeks_through_range_http_stream_reader() {
        let mut raw = Vec::new();
        for i in 0..9_600usize {
            let v = ((i % 200) as i16) * 100;
            raw.push(v);
            raw.push(-v);
        }
        let wav = build_pcm16_wav(48_000, 2, &raw);
        let http = Arc::new(InMemoryRangeHttp { bytes: wav });
        let source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "wav-test".to_string(),
            },
            uri: "https://cdn.test/audio.wav".to_string(),
            codec: AudioCodec::Pcm,
            quality: AudioQuality::Lossless,
            bitrate_kbps: 1536,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: false,
        };

        let reader = RangeHttpStreamReader::new(http, source).with_chunk_size(1024);
        let mut decoder =
            SymphoniaAudioDecoder::open(Box::new(reader), Some(AudioCodec::Pcm)).unwrap();

        let mut chunk = Vec::new();
        assert!(decoder.next_pcm_chunk(&mut chunk).unwrap());
        assert!(!chunk.is_empty());

        decoder.seek_ms(100).unwrap();
        assert!(decoder.next_pcm_chunk(&mut chunk).unwrap());
        assert!(!chunk.is_empty());
    }

    #[test]
    fn invalid_input_returns_decode_failed() {
        let garbage = vec![0xDEu8, 0xAD, 0xBE, 0xEF, 0x00, 0x11, 0x22, 0x33];
        for codec in [
            AudioCodec::Aac,
            AudioCodec::Mp3,
            AudioCodec::Flac,
            AudioCodec::Pcm,
            AudioCodec::Opus,
        ] {
            let err =
                SymphoniaAudioDecoder::open(Box::new(Cursor::new(garbage.clone())), Some(codec))
                    .err()
                    .expect("garbage bytes must fail");
            assert!(matches!(
                err,
                PlaybackError::DecodeFailed {
                    codec: Some(c),
                    recoverable: false,
                    ..
                } if c == codec
            ));
        }

        // Empty / invalid conversion inputs are safe no-ops.
        let mut out = vec![1.0_f32];
        convert_to_stereo_48k(&[], 2, 48_000, &mut out);
        assert!(out.is_empty());
        convert_to_stereo_48k(&[0.5], 0, 48_000, &mut out);
        assert!(out.is_empty());
        convert_to_stereo_48k(&[0.5], 2, 48_000, &mut out);
        assert!(out.is_empty());
    }

    fn mp4_box(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = u32::try_from(8 + payload.len()).unwrap();
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(box_type);
        out.extend_from_slice(payload);
        out
    }

    fn mp4_full_box(box_type: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
        let mut full = Vec::with_capacity(4 + payload.len());
        let vf = (u32::from(version) << 24) | (flags & 0x00FF_FFFF);
        full.extend_from_slice(&vf.to_be_bytes());
        full.extend_from_slice(payload);
        mp4_box(box_type, &full)
    }

    fn build_fmp4_aac_stream() -> Vec<u8> {
        build_fmp4_aac_stream_with_prefix_track(false)
    }

    /// Builds a fragmented MP4 stream with optional track 1 (`Opus`, unsupported by Symphonia 0.5
    /// pure-Rust decoder) before track 2 (`mp4a` AAC-LC), simulating multi-track / muxed selection.
    fn build_fmp4_aac_stream_with_prefix_track(include_unsupported_first_track: bool) -> Vec<u8> {
        // Minimal valid silent stereo AAC-LC raw_data_block (CPE + END).
        const SILENT_AAC_FRAME: [u8; 6] = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
        let aac_track_id: u32 = if include_unsupported_first_track {
            2
        } else {
            1
        };

        // ftyp: major_brand="dash", minor=0, compat=["iso6", "mp41"]
        let mut ftyp_payload = Vec::new();
        ftyp_payload.extend_from_slice(b"dash");
        ftyp_payload.extend_from_slice(&0u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"iso6mp41");
        let ftyp = mp4_box(b"ftyp", &ftyp_payload);

        // mvhd (v0): 96 bytes payload
        let mut mvhd_payload = vec![0u8; 96];
        mvhd_payload[8..12].copy_from_slice(&44_100u32.to_be_bytes());
        mvhd_payload[12..16].copy_from_slice(&2_048u32.to_be_bytes());
        mvhd_payload[16..20].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        mvhd_payload[20..22].copy_from_slice(&0x0100u16.to_be_bytes());
        mvhd_payload[32..36].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        mvhd_payload[48..52].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        mvhd_payload[64..68].copy_from_slice(&0x4000_0000u32.to_be_bytes());
        mvhd_payload[92..96].copy_from_slice(&(aac_track_id + 1).to_be_bytes());
        let mvhd = mp4_full_box(b"mvhd", 0, 0, &mvhd_payload);

        let build_audio_trak = |track_id: u32, sample_entry: Vec<u8>| {
            let mut tkhd_payload = vec![0u8; 80];
            tkhd_payload[8..12].copy_from_slice(&track_id.to_be_bytes());
            tkhd_payload[16..20].copy_from_slice(&2_048u32.to_be_bytes());
            tkhd_payload[32..34].copy_from_slice(&0x0100u16.to_be_bytes());
            tkhd_payload[36..40].copy_from_slice(&0x0001_0000u32.to_be_bytes());
            tkhd_payload[52..56].copy_from_slice(&0x0001_0000u32.to_be_bytes());
            tkhd_payload[68..72].copy_from_slice(&0x4000_0000u32.to_be_bytes());
            let tkhd = mp4_full_box(b"tkhd", 0, 1, &tkhd_payload);

            let mut mdhd_payload = vec![0u8; 20];
            mdhd_payload[8..12].copy_from_slice(&44_100u32.to_be_bytes());
            mdhd_payload[12..16].copy_from_slice(&2_048u32.to_be_bytes());
            mdhd_payload[16..18].copy_from_slice(&0x55C4u16.to_be_bytes());
            let mdhd = mp4_full_box(b"mdhd", 0, 0, &mdhd_payload);

            let mut hdlr_payload = vec![0u8; 21];
            hdlr_payload[4..8].copy_from_slice(b"soun");
            let hdlr = mp4_full_box(b"hdlr", 0, 0, &hdlr_payload);

            let smhd = mp4_full_box(b"smhd", 0, 0, &[0u8; 4]);
            let url_box = mp4_full_box(b"url ", 0, 1, &[]);
            let mut dref_payload = Vec::new();
            dref_payload.extend_from_slice(&1u32.to_be_bytes());
            dref_payload.extend_from_slice(&url_box);
            let dref = mp4_full_box(b"dref", 0, 0, &dref_payload);
            let dinf = mp4_box(b"dinf", &dref);

            let mut stsd_payload = Vec::new();
            stsd_payload.extend_from_slice(&1u32.to_be_bytes());
            stsd_payload.extend_from_slice(&sample_entry);
            let stsd = mp4_full_box(b"stsd", 0, 0, &stsd_payload);
            let stts = mp4_full_box(b"stts", 0, 0, &0u32.to_be_bytes());
            let stsc = mp4_full_box(b"stsc", 0, 0, &0u32.to_be_bytes());
            let stsz = mp4_full_box(b"stsz", 0, 0, &[0u8; 8]);
            let stco = mp4_full_box(b"stco", 0, 0, &0u32.to_be_bytes());

            let mut stbl_payload = Vec::new();
            stbl_payload.extend_from_slice(&stsd);
            stbl_payload.extend_from_slice(&stts);
            stbl_payload.extend_from_slice(&stsc);
            stbl_payload.extend_from_slice(&stsz);
            stbl_payload.extend_from_slice(&stco);
            let stbl = mp4_box(b"stbl", &stbl_payload);

            let mut minf_payload = Vec::new();
            minf_payload.extend_from_slice(&smhd);
            minf_payload.extend_from_slice(&dinf);
            minf_payload.extend_from_slice(&stbl);
            let minf = mp4_box(b"minf", &minf_payload);

            let mut mdia_payload = Vec::new();
            mdia_payload.extend_from_slice(&mdhd);
            mdia_payload.extend_from_slice(&hdlr);
            mdia_payload.extend_from_slice(&minf);
            let mdia = mp4_box(b"mdia", &mdia_payload);

            let mut trak_payload = Vec::new();
            trak_payload.extend_from_slice(&tkhd);
            trak_payload.extend_from_slice(&mdia);
            mp4_box(b"trak", &trak_payload)
        };

        // esds with AudioSpecificConfig = [0x12, 0x10] (AAC-LC, 44100 Hz, Stereo)
        let esds_payload: Vec<u8> = vec![
            0x03, 25, 0x00, 0x01, 0x00, // ES_Descriptor
            0x04, 17, 0x40, 0x15, 0x00, 0x00, 0x00, // DecoderConfigDescriptor
            0x00, 0x01, 0xF4, 0x00, // maxBitrate
            0x00, 0x01, 0xF4, 0x00, // avgBitrate
            0x05, 0x02, 0x12, 0x10, // DecoderSpecificInfo (AAC-LC 44.1kHz 2ch)
            0x06, 0x01, 0x02, // SLConfigDescriptor
        ];
        let esds = mp4_full_box(b"esds", 0, 0, &esds_payload);

        // mp4a sample entry (28 bytes + esds)
        let mut mp4a_payload = vec![0u8; 28];
        mp4a_payload[6..8].copy_from_slice(&1u16.to_be_bytes()); // data_ref_index = 1
        mp4a_payload[16..18].copy_from_slice(&2u16.to_be_bytes()); // channels = 2
        mp4a_payload[18..20].copy_from_slice(&16u16.to_be_bytes()); // sample_size = 16
        mp4a_payload[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
        mp4a_payload.extend_from_slice(&esds);
        let mp4a = mp4_box(b"mp4a", &mp4a_payload);
        let aac_trak = build_audio_trak(aac_track_id, mp4a);

        let mut moov_payload = Vec::new();
        moov_payload.extend_from_slice(&mvhd);

        let mut mvex_payload = Vec::new();
        if include_unsupported_first_track {
            // Track 1: Opus sample entry with dOps box (unsupported by Symphonia 0.5 pure-Rust decoder)
            let mut dops_payload = vec![0u8; 11];
            dops_payload[0] = 0; // version
            dops_payload[1] = 2; // channels
            dops_payload[4..8].copy_from_slice(&48_000u32.to_be_bytes());
            let dops = mp4_box(b"dOps", &dops_payload);
            let mut opus_payload = vec![0u8; 28];
            opus_payload[6..8].copy_from_slice(&1u16.to_be_bytes());
            opus_payload[16..18].copy_from_slice(&2u16.to_be_bytes());
            opus_payload[18..20].copy_from_slice(&16u16.to_be_bytes());
            opus_payload[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
            opus_payload.extend_from_slice(&dops);
            let opus = mp4_box(b"Opus", &opus_payload);
            moov_payload.extend_from_slice(&build_audio_trak(1, opus));

            let mut trex1_payload = Vec::new();
            trex1_payload.extend_from_slice(&1u32.to_be_bytes());
            trex1_payload.extend_from_slice(&1u32.to_be_bytes());
            trex1_payload.extend_from_slice(&960u32.to_be_bytes());
            trex1_payload.extend_from_slice(&0u32.to_be_bytes());
            trex1_payload.extend_from_slice(&0u32.to_be_bytes());
            mvex_payload.extend_from_slice(&mp4_full_box(b"trex", 0, 0, &trex1_payload));
        }

        moov_payload.extend_from_slice(&aac_trak);

        // mvex -> trex for AAC track
        let mut trex_payload = Vec::new();
        trex_payload.extend_from_slice(&aac_track_id.to_be_bytes());
        trex_payload.extend_from_slice(&1u32.to_be_bytes()); // default_sample_description_index
        trex_payload.extend_from_slice(&1_024u32.to_be_bytes()); // default_sample_duration
        trex_payload.extend_from_slice(&0u32.to_be_bytes()); // default_sample_size
        trex_payload.extend_from_slice(&0u32.to_be_bytes()); // default_sample_flags
        mvex_payload.extend_from_slice(&mp4_full_box(b"trex", 0, 0, &trex_payload));
        let mvex = mp4_box(b"mvex", &mvex_payload);

        moov_payload.extend_from_slice(&mvex);
        let moov = mp4_box(b"moov", &moov_payload);

        // moof: mfhd + traf(tfhd + trun)
        let mfhd = mp4_full_box(b"mfhd", 0, 0, &1u32.to_be_bytes());
        // tfhd flags = 0x020000 (default-base-is-moof)
        let tfhd = mp4_full_box(b"tfhd", 0, 0x02_0000, &aac_track_id.to_be_bytes());
        // First build trun with placeholder data_offset to know exact moof size.
        let sample_size = u32::try_from(SILENT_AAC_FRAME.len()).unwrap();
        let make_moof = |data_offset: i32| {
            let mut trun_payload = Vec::new();
            trun_payload.extend_from_slice(&2u32.to_be_bytes()); // sample_count = 2
            trun_payload.extend_from_slice(&data_offset.to_be_bytes());
            trun_payload.extend_from_slice(&sample_size.to_be_bytes());
            trun_payload.extend_from_slice(&sample_size.to_be_bytes());
            // flags = 0x000201 (data_offset_present | sample_size_present)
            let trun = mp4_full_box(b"trun", 0, 0x00_0201, &trun_payload);
            let mut traf_payload = Vec::new();
            traf_payload.extend_from_slice(&tfhd);
            traf_payload.extend_from_slice(&trun);
            let traf = mp4_box(b"traf", &traf_payload);
            let mut moof_payload = Vec::new();
            moof_payload.extend_from_slice(&mfhd);
            moof_payload.extend_from_slice(&traf);
            mp4_box(b"moof", &moof_payload)
        };

        let moof_len = i32::try_from(make_moof(0).len()).unwrap();
        let moof = make_moof(moof_len + 8); // right after mdat header (8 bytes)

        let mut mdat_payload = Vec::new();
        mdat_payload.extend_from_slice(&SILENT_AAC_FRAME);
        mdat_payload.extend_from_slice(&SILENT_AAC_FRAME);
        let mdat = mp4_box(b"mdat", &mdat_payload);

        let mut out = Vec::new();
        out.extend_from_slice(&ftyp);
        out.extend_from_slice(&moov);
        out.extend_from_slice(&moof);
        out.extend_from_slice(&mdat);
        out
    }

    #[test]
    fn decodes_fmp4_aac_itag140_through_range_reader_with_user_agent() {
        let fmp4_bytes = build_fmp4_aac_stream();
        let recorded_user_agents = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));

        struct RecordingRangeHttp {
            bytes: Vec<u8>,
            user_agents: Arc<std::sync::Mutex<Vec<Option<String>>>>,
        }

        impl HttpClient for RecordingRangeHttp {
            fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                unreachable!()
            }

            fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
                let ua = request
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                    .map(|(_, v)| v.clone());
                self.user_agents.lock().unwrap().push(ua);

                let total = self.bytes.len();
                let range_val = request
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("range"))
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("bytes=0-");
                let (_, spec) = range_val.split_once('=').unwrap();
                let (s, e) = spec.split_once('-').unwrap();
                let start: usize = s.parse().unwrap();
                let end: usize = e
                    .parse::<usize>()
                    .unwrap_or(total.saturating_sub(1))
                    .min(total.saturating_sub(1));
                Ok(HttpBytesResponse {
                    status: 206,
                    headers: vec![
                        ("Content-Type".to_string(), "audio/mp4".to_string()),
                        (
                            "Content-Range".to_string(),
                            format!("bytes {start}-{end}/{total}"),
                        ),
                    ],
                    body: self.bytes[start..=end].to_vec(),
                })
            }
        }

        let http = Arc::new(RecordingRangeHttp {
            bytes: fmp4_bytes,
            user_agents: Arc::clone(&recorded_user_agents),
        });
        let source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "itag140-test".to_string(),
            },
            uri: "https://cdn.test/videoplayback?itag=140".to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: vec![("User-Agent".to_string(), "TestInnerTubeUA/1.0".to_string())],
            expires_at_epoch_ms: None,
            is_local: false,
        };

        let error_sink = Arc::new(Mutex::new(None));
        let reader = RangeHttpStreamReader::new(http, source)
            .with_chunk_size(128)
            .with_error_sink(Some(Arc::clone(&error_sink)));
        let mut decoder = SymphoniaAudioDecoder::open_with_error_sink(
            Box::new(reader),
            Some(AudioCodec::Aac),
            Some(error_sink),
        )
        .unwrap();

        let mut total_samples = 0usize;
        let mut pcm = Vec::new();
        while decoder.next_pcm_chunk(&mut pcm).unwrap() {
            assert_eq!(pcm.len() % 2, 0);
            total_samples += pcm.len();
        }
        assert!(total_samples > 0);
        decoder.seek_ms(0).unwrap();
        assert!(decoder.next_pcm_chunk(&mut pcm).unwrap());

        let uas = recorded_user_agents.lock().unwrap();
        assert!(!uas.is_empty());
        assert!(uas
            .iter()
            .all(|ua| ua.as_deref() == Some("TestInnerTubeUA/1.0")));
    }

    #[test]
    fn open_with_error_sink_preserves_underlying_stream_expired_error() {
        struct Always403Http;
        impl HttpClient for Always403Http {
            fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                unreachable!()
            }
            fn get_bytes(
                &self,
                _request: &HttpRequest,
            ) -> Result<HttpBytesResponse, PlaybackError> {
                Ok(HttpBytesResponse {
                    status: 403,
                    headers: Vec::new(),
                    body: Vec::new(),
                })
            }
        }

        let source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "expired-fmp4".to_string(),
            },
            uri: "https://cdn.test/videoplayback?itag=140".to_string(),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: false,
        };

        let error_sink = Arc::new(Mutex::new(None));
        let reader = RangeHttpStreamReader::new(Arc::new(Always403Http), source)
            .with_error_sink(Some(Arc::clone(&error_sink)));
        let err = SymphoniaAudioDecoder::open_with_error_sink(
            Box::new(reader),
            Some(AudioCodec::Aac),
            Some(error_sink),
        )
        .err()
        .expect("403 must fail");

        assert!(matches!(
            err,
            PlaybackError::StreamExpired {
                recoverable: true,
                ..
            }
        ));
    }

    #[test]
    fn open_logs_elapsed_ms_and_probe_avoids_refetching_offset_zero() {
        let fmp4_bytes = build_fmp4_aac_stream();
        let total = fmp4_bytes.len();
        let requested_ranges = Arc::new(Mutex::new(Vec::<String>::new()));

        struct TrackingRangeHttp {
            bytes: Vec<u8>,
            ranges: Arc<Mutex<Vec<String>>>,
        }

        impl HttpClient for TrackingRangeHttp {
            fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
                unreachable!()
            }

            fn get_bytes(&self, request: &HttpRequest) -> Result<HttpBytesResponse, PlaybackError> {
                let total = self.bytes.len();
                let range_val = request
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("range"))
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("bytes=0-");
                self.ranges.lock().unwrap().push(range_val.to_string());
                let (_, spec) = range_val.split_once('=').unwrap();
                let (s, e) = spec.split_once('-').unwrap();
                let start: usize = s.parse().unwrap();
                let end: usize = e
                    .parse::<usize>()
                    .unwrap_or(total.saturating_sub(1))
                    .min(total.saturating_sub(1));
                Ok(HttpBytesResponse {
                    status: 206,
                    headers: vec![
                        ("Content-Type".to_string(), "audio/mp4".to_string()),
                        (
                            "Content-Range".to_string(),
                            format!("bytes {start}-{end}/{total}"),
                        ),
                    ],
                    body: self.bytes[start..=end].to_vec(),
                })
            }
        }

        let http = Arc::new(TrackingRangeHttp {
            bytes: fmp4_bytes,
            ranges: Arc::clone(&requested_ranges),
        });
        let source = StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "itag140-probe-fast".to_string(),
            },
            uri: format!("https://cdn.test/videoplayback?itag=140&clen={total}"),
            codec: AudioCodec::Aac,
            quality: AudioQuality::High,
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms: None,
            is_local: false,
        };

        let reader = RangeHttpStreamReader::new(http, source);
        let (res, logs) = logging::capture_logs(|| {
            SymphoniaAudioDecoder::open(Box::new(reader), Some(AudioCodec::Aac))
        });
        let mut decoder = res.unwrap();
        let mut pcm = Vec::new();
        assert!(decoder.next_pcm_chunk(&mut pcm).unwrap());

        let opened_line = logs
            .iter()
            .map(|(_, msg)| msg.as_str())
            .find(|msg| msg.contains("decoder opened "))
            .expect("expected decoder opened log");
        assert!(opened_line.contains("elapsed_ms="));

        let ranges = requested_ranges.lock().unwrap();
        assert_eq!(ranges.len(), 1);
        assert!(ranges[0].starts_with("bytes=0-"));
    }

    #[test]
    fn skips_unsupported_first_track_and_decodes_subsequent_aac_track() {
        let multi_track_mp4 = build_fmp4_aac_stream_with_prefix_track(true);
        let mut decoder = SymphoniaAudioDecoder::open(
            Box::new(Cursor::new(multi_track_mp4)),
            Some(AudioCodec::Aac),
        )
        .unwrap();

        let mut pcm = Vec::new();
        let mut total_samples = 0usize;
        while decoder.next_pcm_chunk(&mut pcm).unwrap() {
            total_samples += pcm.len();
        }
        assert!(total_samples > 0);
    }
}
