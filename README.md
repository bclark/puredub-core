# PureDub Core

Offline Rust library for turning captured cassette-side WAV recordings into named,
tagged, sample-verified FLAC tracks. MIT licensed. Extracted from
[PureDub](https://github.com/bclark/puredub); usable without its GUI, MusicBrainz,
an account, or any network access at runtime.

## Try it without hardware

Install stable Rust and your platform's C/C++ build tools, then:

```sh
git clone https://github.com/bclark/puredub-core.git
cd puredub-core
cargo test --locked
cargo run --locked --example offline_demo -- demo-output
```

The demo generates **synthetic** 24-bit stereo audio and exports two one-second
FLAC tracks. It refuses an existing demo directory. Every track is decoded after
tagging and compared with the corresponding source samples. No sound device or
external FFmpeg installation is needed. Dependency downloads happen at build time.

## Use the library

The streaming API below is version 0.2. It requires the streaming revision on this branch until merged into main. The `v0.1.0` tag retains the original in-memory API. After integration, a Git dependency can select the 0.2 API:

```toml
[dependencies]
puredub-core = { git = "https://github.com/bclark/puredub-core", version = "0.2" }
```

```rust
use puredub_core::{Audio, Project, Track, export, time};
use std::path::Path;

fn main() -> Result<(), String> {
    let audio = Audio::load(Path::new("side-a.wav"))?;
    let project = Project {
        source: "side-a.wav".into(),
        artist: "Example artist".into(),
        album: "Example album".into(),
        end: time(audio.duration()),
        tracks: vec![Track {
            title: "Entire side".into(), side: "A".into(), start: "0:00.000".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    // Existing parent directory; a NEW artist/album/side folder is created inside it.
    export(&project, &audio, Path::new("exports"))?;
    Ok(())
}
```

For multiple tracks, set each `Track.start` manually or supply `length_ms` values
and call `project.suggest_starts(&audio, true)`. Review every cut by listening;
silence and published durations cannot establish correct boundaries automatically.

`Audio::load` retains a read-only source handle. `Audio::read` takes ownership of a
`Read + Seek + Send + 'static` reader. Callers can stage mobile documents into
app-owned storage or supply an owned seekable handle. Keep the source unchanged
while open. `Audio::read_frames(first, count)` reads at most `MAX_READ_FRAMES`
(65,536) frames per call; it replaces the whole-recording `samples()` accessor.
Import scans PCM in chunks, retaining only waveform peaks and 100 ms energy values. Export currently requires a writable local parent directory; mobile
apps must copy verified results to a document provider when necessary.

`Project::to_json` and `Project::from_json` serialize version-1 projects without
performing file access. A project references its original WAV; it doesn't embed it.
Source paths are resolved by the caller's process, not relative to the JSON file.
The legacy `release_id` field is optional in purpose (use an empty string for
manual projects); Core never interprets it or contacts a service.

Export an existing project with:

```sh
cargo run --locked --example export_tracks -- side-a.puredub.json exports
```

## Boundaries and guarantees

- Input: mono/stereo **16-bit or 24-bit integer PCM WAV**, 8–192 kHz, at most
  the RIFF limit of approximately 4 GiB. RF64, float WAV, FLAC input and live capture
  are not implemented. FLAC export currently supports rates through 96 kHz due
  to the pinned encoder; higher-rate imports produce an explicit export error.
- Original PCM samples are preserved through export: no resampling, normalization,
  denoising, fades, Dolby processing or speed correction.
- Cut times are rounded to sample frames. Export ranges are `[start, end)` and
  adjacent selected tracks meet at the same frame. Leading/tail trimming is explicit.
- Export preserves source sample rate, bit depth and channels. Tags include title,
  artist, album, album track number/total and year when valid.
- Existing export directories are refused. A failed export retains partial files
  and reports their directory. Never place source recordings inside a new output
  directory. The source is opened read-only.
- Analog cassette capture itself is not bit-perfect extraction of the original tape.
  Verification proves preservation of the captured PCM, not capture quality.

## Current limitations and platform status

This is a **0.2 API**, subject to changes before 1.0. Errors are descriptive
`String` values, not yet stable machine-readable codes. Operations are synchronous;
callers own worker threads and UI progress. Export has no cancellation/progress
callback yet. The PureDub Android application owns its JNI bridge; Core remains independent of
platform UI or bindings. Swift/iOS bindings remain future work.

Import reads and discards bounded PCM chunks while accumulating compact analysis.
Export writes one FLAC frame at a time, then tags using bounded file shifting and
verifies decoded samples against bounded reads of the original WAV. Neither the
complete side nor complete encoded track is accumulated in RAM. Disk space is
still required for the WAV and exported tracks. Reader access is serialized; IO
errors and detected source-file length/modification changes require reopening.

A measured synthetic 45-minute, stereo 24-bit WAV at 48 kHz (777,600,068 bytes)
imported and exported with 1,224,196 bytes of additional peak Rust allocations in
a Windows release test. This is allocator evidence for that synthetic workload,
not total process memory or a real cassette/hardware benchmark. The test also
compares every decoded output sample. To reproduce with a different rate or length:

```powershell
$env:PUREDUB_TEST_RATE = "48000"
$env:PUREDUB_TEST_MINUTES = "45"
cargo test --release --locked --test streaming -- --nocapture
```

A second Windows release run used a 60-minute stereo 24-bit WAV at 96 kHz:
2,073,600,068 source bytes and 1,355,265 bytes of additional peak Rust allocations.
Import, whole-side FLAC export and comparison of every decoded sample passed.
The fixture was synthetic; this is not a phone performance or hardware-capture test.

Routine CI runs the same full 45-minute duration at 8 kHz with a 32 MiB additional
Rust allocation ceiling. Additional tests cover invalid ranges, truncated sources,
changed files, 24-bit PCM in 32-bit containers, and very short final FLAC blocks.

Windows is locally tested with synthetic audio. GitHub Actions checks Windows,
Linux and macOS in `.github/workflows/check.yml`. PureDub checks Android ARM64
and x86-64 consumer builds; iOS and real cassette hardware remain unverified.
The library deliberately excludes UI, file dialogs, playback, device recording,
and metadata services. Optional metadata belongs in
[release-metadata](https://github.com/bclark/release-metadata), with conversion
performed by the application.

## Development

```sh
cargo fmt --check
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo doc --no-deps --locked
```

Tests cover 16/24-bit full-scale signals, tag persistence, contiguous cuts, source
preservation, overwrite protection, manual-only use and atomic cut suggestions.
`flacenc` is pinned to 0.5.1; its fixed predictor is disabled for 24-bit export
because of an overflow in cost estimation on full-scale transients. Changes to
that dependency must pass the sample-preservation tests.

See [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md),
[LICENSE](LICENSE), and [THIRD_PARTY.md](THIRD_PARTY.md).
