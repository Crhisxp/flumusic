use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::domain::{AudioCodec, PlaybackError};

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
}

impl SymphoniaAudioDecoder {
    /// Probes and opens `source` with an optional container/codec hint.
    pub fn open(
        source: Box<dyn MediaSource>,
        codec_hint: Option<AudioCodec>,
    ) -> Result<Self, PlaybackError> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = codec_hint.and_then(codec_to_extension) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|err| PlaybackError::DecodeFailed {
                codec: codec_hint,
                detail: format!("failed to probe audio container: {err}"),
                recoverable: false,
            })?;

        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| PlaybackError::DecodeFailed {
                codec: codec_hint,
                detail: "no supported audio track found in container".to_string(),
                recoverable: false,
            })?;

        let track_id = track.id;
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|err| PlaybackError::DecodeFailed {
                codec: codec_hint,
                detail: format!("failed to initialize decoder: {err}"),
                recoverable: false,
            })?;

        Ok(Self {
            format,
            decoder,
            track_id,
            codec_hint,
            sample_buf: None,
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
                    return Err(PlaybackError::DecodeFailed {
                        codec: self.codec_hint,
                        detail: format!("demuxer packet error: {err}"),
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
                    return Err(PlaybackError::DecodeFailed {
                        codec: self.codec_hint,
                        detail: format!("decoder error: {err}"),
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
            .map_err(|err| PlaybackError::DecodeFailed {
                codec: self.codec_hint,
                detail: format!("seek failed at {position_ms} ms: {err}"),
                recoverable: true,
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
}
