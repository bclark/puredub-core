//! Offline audio processing for cassette-side recordings.
//!
//! No GUI, playback device, network client, or metadata provider is required.
//! Load a WAV with [`Audio::load`] (or [`Audio::read`] for a seekable reader),
//! construct a [`Project`], review its cut positions, then call [`export`].
//! Exported FLACs are decoded and compared sample-by-sample after tagging.
//!
//! Operations are synchronous; applications own background jobs and storage
//! permissions. Import retains only analysis summaries; export encodes one FLAC
//! frame at a time. The seekable source stays open for previews and verification.

use flacenc::{component::BitRepr, error::Verify};
use lofty::{
    config::WriteOptions,
    tag::{Accessor, Tag, TagExt, TagType},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};

/// Editable track information, independent of any metadata provider.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Track {
    pub title: String,
    pub side: String,
    pub length_ms: Option<u64>,
    pub start: String,
}

/// One source recording and selected side; all album tracks retain their numbering.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub source: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    /// Optional opaque source reference. Core never interprets or resolves it.
    /// Kept for compatibility with existing version-1 PureDub projects.
    pub release_id: String,
    pub side: String,
    pub offset: String,
    pub end: String,
    pub tracks: Vec<Track>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            source: String::new(),
            artist: String::new(),
            album: String::new(),
            year: String::new(),
            release_id: String::new(),
            side: "A".into(),
            offset: "0:00.000".into(),
            end: String::new(),
            tracks: vec![],
        }
    }
}

/// Maximum frames returned by one [`Audio::read_frames`] call.
/// Clients can iterate over larger ranges without allocating a whole recording.
pub const MAX_READ_FRAMES: usize = 65_536;

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// Validated integer PCM with a retained seekable source and compact analysis.
/// No complete decoded recording or encoded track is retained in memory.
/// Keep the source unchanged while it is open. Reads serialize through a mutex.
pub struct Audio {
    spec: hound::WavSpec,
    input: Mutex<BufReader<Box<dyn ReadSeek>>>,
    data_start: u64,
    bytes_per_sample: usize,
    sample_count: usize,
    source_stamp: Option<(fs::File, fs::Metadata)>,
    peaks: Vec<f32>,
    quiet: Vec<f32>,
    clipped: usize,
}

impl Audio {
    /// Open and scan mono/stereo 16/24-bit integer PCM RIFF WAV at 8–192 kHz.
    /// Only summaries remain in RAM. The read-only file handle stays open.
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|e| e.to_string())?;
        let stamp = (
            file.try_clone().map_err(|e| e.to_string())?,
            file.metadata().map_err(|e| e.to_string())?,
        );
        let mut audio = Self::read(file)?;
        audio.source_stamp = Some(stamp);
        audio.check_source()?;
        Ok(audio)
    }

    /// Take ownership of a seekable source, rewind it, and scan in bounded chunks.
    /// The source must remain readable and unchanged for the lifetime of `Audio`.
    /// An owned reader replaces the previous borrowed-reader API in version 0.2.
    pub fn read<R: Read + Seek + Send + 'static>(input: R) -> Result<Self, String> {
        let mut input: BufReader<Box<dyn ReadSeek>> =
            BufReader::with_capacity(65_536, Box::new(input));
        let bytes = input.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        if bytes > u64::from(u32::MAX) + 8 {
            return Err("Import a RIFF WAV up to 4 GiB. RF64 is not supported.".into());
        }
        input.rewind().map_err(|e| e.to_string())?;
        let reader = hound::WavReader::new(&mut input).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        let sample_count = reader.len() as usize;
        if spec.sample_format != hound::SampleFormat::Int
            || ![16, 24].contains(&spec.bits_per_sample)
            || ![1, 2].contains(&spec.channels)
        {
            return Err("Import a mono or stereo 16-bit/24-bit integer PCM WAV. Float WAV and other formats are not supported yet.".into());
        }
        if !(8000..=192000).contains(&spec.sample_rate) {
            return Err("Unsupported sample rate (8–192 kHz supported).".into());
        }
        if sample_count == 0 || !sample_count.is_multiple_of(spec.channels as usize) {
            return Err("WAV has no complete audio frames.".into());
        }
        // Hound leaves the reader immediately after the data chunk's length.
        // Retain the actual storage width, including 24-bit PCM in 32-bit containers.
        let data_start = input.stream_position().map_err(|e| e.to_string())?;
        input
            .seek(SeekFrom::Start(data_start - 4))
            .map_err(|e| e.to_string())?;
        let mut length = [0; 4];
        input.read_exact(&mut length).map_err(|e| e.to_string())?;
        let data_bytes = u32::from_le_bytes(length) as u64;
        if data_start + data_bytes > bytes {
            return Err("WAV data is truncated.".into());
        }
        let bytes_per_sample = data_bytes as usize / sample_count;
        if !matches!(
            (bytes_per_sample, spec.bits_per_sample),
            (2, 16) | (3 | 4, 24)
        ) {
            return Err("Unsupported PCM sample container.".into());
        }
        let mut audio = Self {
            spec,
            input: Mutex::new(input),
            data_start,
            bytes_per_sample,
            sample_count,
            source_stamp: None,
            peaks: vec![],
            quiet: vec![],
            clipped: 0,
        };
        let scale = (1u32 << (spec.bits_per_sample - 1)) as f64;
        let peak_window = sample_count.div_ceil(1800);
        let quiet_window = (spec.sample_rate as usize / 10) * spec.channels as usize;
        let (mut peak, mut energy) = (0.0f32, 0.0f64);
        let mut seen = 0;
        for first in (0..audio.frames()).step_by(MAX_READ_FRAMES) {
            let samples =
                audio.read_frames(first, (audio.frames() - first).min(MAX_READ_FRAMES))?;
            for sample in samples {
                let magnitude = f64::from(sample).abs();
                audio.clipped += usize::from(magnitude >= scale - 1.0);
                peak = peak.max((magnitude / scale) as f32);
                energy += (f64::from(sample) / scale).powi(2);
                seen += 1;
                if seen % peak_window == 0 || seen == sample_count {
                    audio.peaks.push(peak);
                    peak = 0.0;
                }
                if seen % quiet_window == 0 || seen == sample_count {
                    let count = (seen - 1) % quiet_window + 1;
                    audio.quiet.push((energy / count as f64).sqrt() as f32);
                    energy = 0.0;
                }
            }
        }
        Ok(audio)
    }

    fn check_source(&self) -> Result<(), String> {
        if let Some((file, original)) = &self.source_stamp {
            let current = file.metadata().map_err(|e| e.to_string())?;
            if current.len() != original.len()
                || current.modified().ok() != original.modified().ok()
            {
                return Err(
                    "The source WAV changed after import. Reimport it before continuing.".into(),
                );
            }
        }
        Ok(())
    }

    fn frames(&self) -> usize {
        self.sample_count / self.spec.channels as usize
    }

    /// Source format; export preserves its sample rate, bit depth and channels.
    pub fn spec(&self) -> hound::WavSpec {
        self.spec
    }

    /// Read unchanged interleaved integer PCM from a validated frame range.
    /// At most [`MAX_READ_FRAMES`] frames may be requested. Errors never return
    /// partial PCM; invalid ranges, truncated reads and changed files are refused.
    pub fn read_frames(&self, first: usize, count: usize) -> Result<Vec<i32>, String> {
        if count > MAX_READ_FRAMES || first > self.frames() || count > self.frames() - first {
            return Err(
                "PCM range is outside the recording or exceeds the read chunk limit.".into(),
            );
        }
        self.check_source()?;
        let samples = count * self.spec.channels as usize;
        let mut bytes = vec![0; samples * self.bytes_per_sample];
        let mut input = self
            .input
            .lock()
            .map_err(|_| "Audio reader failed. Reimport the WAV.")?;
        input
            .seek(SeekFrom::Start(
                self.data_start
                    + (first * self.spec.channels as usize * self.bytes_per_sample) as u64,
            ))
            .map_err(|e| e.to_string())?;
        input
            .read_exact(&mut bytes)
            .map_err(|e| format!("WAV read: {e}"))?;
        let mut pcm = bytes.as_slice();
        (0..samples)
            .map(|_| {
                <i32 as hound::Sample>::read(
                    &mut pcm,
                    self.spec.sample_format,
                    self.bytes_per_sample as u16,
                    self.spec.bits_per_sample,
                )
                .map_err(|e| e.to_string())
            })
            .collect()
    }

    /// Normalized peak magnitudes for a compact waveform overview.
    pub fn peaks(&self) -> &[f32] {
        &self.peaks
    }

    /// Number of full-scale samples; this is a warning indicator, not proof of clipping.
    pub fn full_scale_samples(&self) -> usize {
        self.clipped
    }

    /// Recording length in seconds.
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.spec.sample_rate as f64
    }

    /// Nearest frame at a time in seconds, clamped to the recording.
    pub fn frame(&self, seconds: f64) -> usize {
        ((seconds * self.spec.sample_rate as f64).round() as usize).min(self.frames())
    }

    /// Suggest a sustained quiet region within approximately eight seconds.
    /// This heuristic never establishes a correct track boundary on its own.
    pub fn nearby_quiet(&self, seconds: f64) -> f64 {
        let center = (seconds * 10.0).round() as usize;
        let low = center.saturating_sub(80).max(2);
        let high = center
            .saturating_add(80)
            .min(self.quiet.len().saturating_sub(2));
        // Quiet is only a suggestion: sustained low energy plus a distance penalty.
        (low..high)
            .min_by(|a, b| {
                let score = |i: usize| {
                    self.quiet[i - 1..=i + 1]
                        .iter()
                        .copied()
                        .fold(0.0, f32::max)
                        + i.abs_diff(center) as f32 * 0.00015
                };
                score(*a).total_cmp(&score(*b))
            })
            .map(|i| i as f64 / 10.0)
            .unwrap_or(seconds)
    }
}

impl Project {
    /// Decode a version-1 project. Filesystem access remains the caller's choice.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let project: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if project.version != 1 {
            return Err("Unsupported project version.".into());
        }
        Ok(project)
    }

    /// Encode a version-1 project, without writing or replacing any file.
    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        if self.version != 1 {
            return Err("Unsupported project version.".into());
        }
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    /// Suggest starts from entered durations, optionally finding nearby quiet.
    /// All inputs are checked before changes are applied; failures leave starts intact.
    /// Users must listen across every proposed cut before export.
    pub fn suggest_starts(&mut self, audio: &Audio, quiet_snap: bool) -> Result<(), String> {
        let mut expected = parse_time(&self.offset)?;
        let indices: Vec<_> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.side == self.side)
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            return Err("Assign tracks to the selected side first.".into());
        }
        for &i in indices.iter().take(indices.len() - 1) {
            if self.tracks[i].length_ms.is_none_or(|n| n == 0) {
                return Err(format!(
                    "Track {} has no duration. Set starts manually, or enter durations first.",
                    i + 1
                ));
            }
        }
        let mut starts = Vec::new();
        for (pos, &i) in indices.iter().enumerate() {
            let candidate = if pos > 0 && quiet_snap {
                audio.nearby_quiet(expected)
            } else {
                expected
            };
            if candidate >= audio.duration()
                || starts.last().is_some_and(|previous| *previous >= candidate)
            {
                return Err("Expected track times exceed the recording or overlap. Check side assignments, durations and leading silence.".into());
            }
            starts.push(candidate);
            expected += self.tracks[i].length_ms.unwrap_or(0) as f64 / 1000.0;
        }
        for (i, start) in indices.iter().zip(starts) {
            self.tracks[*i].start = time(start);
        }
        Ok(())
    }
}

/// Parse nonnegative seconds, m:ss or h:mm:ss with optional fractional seconds.
pub fn parse_time(text: &str) -> Result<f64, String> {
    let values: Vec<&str> = text.trim().split(':').collect();
    if values.is_empty() || values.len() > 3 {
        return Err(format!("Invalid time: {text}"));
    }
    let mut result = 0.0;
    for (i, v) in values.iter().enumerate() {
        let n: f64 = v.parse().map_err(|_| format!("Invalid time: {text}"))?;
        if !n.is_finite()
            || n < 0.0
            || (i > 0 && n >= 60.0)
            || (i + 1 < values.len() && n.fract() != 0.0)
        {
            return Err(format!("Invalid time: {text}"));
        }
        result = result * 60.0 + n;
        if !result.is_finite() {
            return Err(format!("Invalid time: {text}"));
        }
    }
    Ok(result)
}

/// Format seconds as m:ss.sss, rounded to milliseconds.
pub fn time(seconds: f64) -> String {
    let millis = (seconds.max(0.0) * 1000.0).round() as u64;
    format!(
        "{}:{:02}.{:03}",
        millis / 60000,
        (millis / 1000) % 60,
        millis % 1000
    )
}

/// Replace common cross-platform forbidden filename characters.
pub fn safe_name(text: &str) -> String {
    let s: String = text
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() {
        "Untitled".into()
    } else {
        s.into()
    }
}

/// Validate cuts and return (album track index, first frame, exclusive end frame).
pub fn regions(project: &Project, audio: &Audio) -> Result<Vec<(usize, usize, usize)>, String> {
    if project.version != 1 {
        return Err("Unsupported project version.".into());
    }
    let tracks: Vec<_> = project
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.side == project.side)
        .collect();
    if tracks.is_empty() {
        return Err("Assign at least one track to this side.".into());
    }
    let end = parse_time(&project.end)?;
    if end > audio.duration() + 0.0005 {
        return Err("Side end exceeds the recording length.".into());
    }
    let mut result = vec![];
    for (pos, (index, track)) in tracks.iter().enumerate() {
        let start = parse_time(&track.start)?;
        let stop = if pos + 1 < tracks.len() {
            parse_time(&tracks[pos + 1].1.start)?
        } else {
            end
        };
        if start >= stop || audio.frame(start) >= audio.frame(stop) {
            return Err(format!(
                "Track {} has an empty or reversed range. Correct the start times and side end.",
                index + 1
            ));
        }
        result.push((*index, audio.frame(start), audio.frame(stop)));
    }
    Ok(result)
}

fn write_component(component: &impl BitRepr, output: &mut impl Write) -> Result<(), String> {
    let mut sink = flacenc::bitsink::ByteSink::new();
    component.write(&mut sink).map_err(|e| e.to_string())?;
    output.write_all(sink.as_slice()).map_err(|e| e.to_string())
}

/// Export the selected side into a NEW artist/album/side directory under `parent`.
/// Returns the number of verified tracks. Existing output directories are refused;
/// failures retain partial output and report its location. Source audio is untouched.
pub fn export(project: &Project, audio: &Audio, parent: &Path) -> Result<usize, String> {
    let spans = regions(project, audio)?;
    if audio.spec.sample_rate > 96_000 {
        return Err("FLAC export supports sample rates up to 96 kHz with the current encoder. The source WAV is unchanged.".into());
    }
    // Validate frame-header representability before the encoder's infallible path.
    flacenc::component::FrameHeader::new(
        4096,
        flacenc::component::ChannelAssignment::Independent(audio.spec.channels as u8),
        audio.spec.bits_per_sample as usize,
        audio.spec.sample_rate as usize,
        flacenc::component::FrameOffset::Frame(0),
    )
    .map_err(|e| format!("FLAC format: {e}"))?;
    audio.check_source()?;
    // create_dir is deliberately exclusive: an existing export is never overwritten.
    let folder = parent.join(format!(
        "{} - {} - Side {}",
        safe_name(&project.artist),
        safe_name(&project.album),
        safe_name(&project.side)
    ));
    fs::create_dir(&folder).map_err(|e|format!("Cannot create a NEW export folder: {e}. Choose another location or rename the previous export."))?;
    let outcome = (|| {
        let mut settings = flacenc::config::Encoder::default();
        // flacenc 0.5.1's fixed predictor can overflow its cost estimate on
        // full-scale 24-bit transients; LPC still falls back to verbatim blocks.
        if audio.spec.bits_per_sample == 24 {
            settings.subframe_coding.use_fixed = false;
        }
        let config = settings
            .into_verified()
            .map_err(|e| format!("FLAC config: {e:?}"))?;
        for (index, start, end) in &spans {
            let track = &project.tracks[*index];
            let channels = audio.spec.channels as usize;
            let file = folder.join(format!(
                "{:02} - {}.flac",
                index + 1,
                safe_name(&track.title)
            ));
            let mut output = BufWriter::new(
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&file)
                    .map_err(|e| e.to_string())?,
            );
            let mut info = flacenc::component::StreamInfo::new(
                audio.spec.sample_rate as usize,
                channels,
                audio.spec.bits_per_sample as usize,
            )
            .map_err(|e| e.to_string())?;
            info.set_block_sizes(config.block_size, config.block_size)
                .map_err(|e| e.to_string())?;
            // A single last-metadata STREAMINFO block; Lofty adds tags afterward.
            output
                .write_all(b"fLaC\x80\x00\x00\x22")
                .map_err(|e| e.to_string())?;
            write_component(&info, &mut output)?;
            let mut framebuf = flacenc::source::FrameBuf::with_size(channels, config.block_size)
                .map_err(|e| e.to_string())?;
            let mut context =
                flacenc::source::Context::new(audio.spec.bits_per_sample as usize, channels);
            use flacenc::source::Fill;
            for (number, first) in (*start..*end).step_by(config.block_size).enumerate() {
                let samples = audio.read_frames(first, (*end - first).min(config.block_size))?;
                framebuf
                    .fill_interleaved(&samples)
                    .map_err(|e| e.to_string())?;
                context
                    .fill_interleaved(&samples)
                    .map_err(|e| e.to_string())?;
                let frame = flacenc::encode_fixed_size_frame(&config, &framebuf, number, &info)
                    .map_err(|e| e.to_string())?;
                info.update_frame_info(&frame);
                write_component(&frame, &mut output)?;
            }
            info.set_md5_digest(&context.md5_digest());
            // Fixed-block STREAMINFO sizes exclude the possibly short final block.
            info.set_block_sizes(config.block_size, config.block_size)
                .map_err(|e| e.to_string())?;
            output.seek(SeekFrom::Start(8)).map_err(|e| e.to_string())?;
            write_component(&info, &mut output)?;
            output.flush().map_err(|e| e.to_string())?;
            drop(output);
            let mut tag = Tag::new(TagType::VorbisComments);
            tag.set_title(track.title.clone());
            tag.set_artist(project.artist.clone());
            tag.set_album(project.album.clone());
            tag.set_track((*index + 1) as u32);
            tag.set_track_total(project.tracks.len() as u32);
            if let Ok(year) = project.year.get(..4).unwrap_or("").parse::<u32>() {
                tag.insert_text(lofty::tag::ItemKey::RecordingDate, year.to_string());
            }
            tag.save_to_path(&file, WriteOptions::default())
                .map_err(|e| e.to_string())?;
            let mut check =
                claxon::FlacReader::open(&file).map_err(|e| format!("FLAC verification: {e}"))?;
            let mut decoded = check.samples();
            for first in (*start..*end).step_by(MAX_READ_FRAMES) {
                for original in audio.read_frames(first, (*end - first).min(MAX_READ_FRAMES))? {
                    let sample = decoded
                        .next()
                        .ok_or("FLAC verification: output ended early")?
                        .map_err(|e| format!("FLAC verification: {e}"))?;
                    if sample != original {
                        return Err("FLAC verification: decoded samples differ from source".into());
                    }
                }
            }
            audio.check_source()?;
            if decoded.next().is_some() {
                return Err("FLAC verification: output has extra samples".into());
            }
        }
        fs::write(
            folder.join("puredub-project.json"),
            serde_json::to_vec_pretty(project).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(spans.len())
    })();
    outcome.map_err(|e: String| {
        format!(
            "Export incomplete: {e}. Partial files are retained in {}. Source audio is unchanged.",
            folder.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tagged_flac_preserves_pcm_and_refuses_overwrite() {
        use lofty::{file::TaggedFileExt, probe::Probe};
        let root = std::env::temp_dir().join(format!(
            "puredub-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        for bits in [16, 24] {
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: 8000,
                bits_per_sample: bits,
                sample_format: hound::SampleFormat::Int,
            };
            let limit = 1i32 << (bits - 1);
            let samples: Vec<i32> = (0..32000)
                .map(|i| match i % 17 {
                    0 => -limit,
                    1 => limit - 1,
                    _ => (i * 179) % limit,
                })
                .collect();
            let source = root.join(format!("{bits}.wav"));
            let mut writer = hound::WavWriter::create(&source, spec).unwrap();
            for sample in &samples {
                writer.write_sample(*sample).unwrap();
            }
            writer.finalize().unwrap();
            let original = fs::read(&source).unwrap();
            let audio = Audio::load(&source).unwrap();
            let project = Project {
                artist: "Test Artist".into(),
                album: format!("Synthetic {bits}"),
                year: "1991".into(),
                source: source.to_string_lossy().into(),
                end: "0:02".into(),
                tracks: vec![
                    Track {
                        title: "First".into(),
                        side: "A".into(),
                        start: "0:00".into(),
                        ..Default::default()
                    },
                    Track {
                        title: "Second".into(),
                        side: "A".into(),
                        start: "0:01".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            assert_eq!(export(&project, &audio, &root).unwrap(), 2);
            let folder = root.join(format!("Test Artist - Synthetic {bits} - Side A"));
            let mut decoded = vec![];
            for (index, title) in ["First", "Second"].iter().enumerate() {
                let path = folder.join(format!("{:02} - {title}.flac", index + 1));
                let mut reader = claxon::FlacReader::open(&path).unwrap();
                assert_eq!(reader.streaminfo().bits_per_sample, u32::from(bits));
                decoded.extend(reader.samples().map(Result::unwrap));
                let tagged = Probe::open(path).unwrap().read().unwrap();
                let tag = tagged.primary_tag().unwrap();
                assert_eq!(tag.title().as_deref(), Some(*title));
                assert_eq!(tag.artist().as_deref(), Some("Test Artist"));
                assert_eq!(tag.track(), Some(index as u32 + 1));
            }
            assert_eq!(decoded, samples);
            assert!(export(&project, &audio, &root).is_err());
            assert_eq!(fs::read(source).unwrap(), original);
            drop(audio);
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn time_and_ranges() {
        assert_eq!(parse_time("1:02.500").unwrap(), 62.5);
        for bad in ["NaN", "-1", "1:60", "1.5:20", "inf", ""] {
            assert!(parse_time(bad).is_err(), "{bad}");
        }
        assert_eq!(time(62.5), "1:02.500");
        let audio = Audio {
            spec: hound::WavSpec {
                channels: 2,
                sample_rate: 10000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
            input: Mutex::new(BufReader::new(Box::new(std::io::Cursor::new(
                Vec::<u8>::new(),
            )))),
            data_start: 0,
            bytes_per_sample: 2,
            sample_count: 40000,
            source_stamp: None,
            peaks: vec![],
            quiet: vec![],
            clipped: 0,
        };
        let mut p = Project {
            end: "0:02".into(),
            tracks: vec![
                Track {
                    side: "A".into(),
                    start: "0:00".into(),
                    ..Default::default()
                },
                Track {
                    side: "A".into(),
                    start: "0:01".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let spans = regions(&p, &audio).unwrap();
        assert_eq!(spans[0].2, spans[1].1);
        assert_eq!(spans[1].2, 20000);
        p.tracks[1].start = "0:00".into();
        assert!(regions(&p, &audio).is_err());
        p.end = "0:03".into();
        assert!(regions(&p, &audio).is_err());
    }
}
