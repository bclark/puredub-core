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

Until a crates.io release is published, use the Git release tag:

```toml
[dependencies]
puredub-core = { git = "https://github.com/bclark/puredub-core", tag = "v0.1.0" }
```

```rust,no_run
use puredub_core::{Audio, Project, Track, export, time};
use std::path::Path;

# fn main() -> Result<(), String> {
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
# Ok(())
# }
```

For multiple tracks, set each `Track.start` manually or supply `length_ms` values
and call `project.suggest_starts(&audio, true)`. Review every cut by listening;
silence and published durations cannot establish correct boundaries automatically.

`Audio::read` accepts a seekable reader instead of a filesystem path. The caller
can stage a mobile document into app-owned storage or supply its own seekable
file handle. Export currently requires a writable local parent directory; mobile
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
  2,000,000,000 bytes. Float WAV, FLAC input and live capture are not implemented.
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

This is a **0.1 API**, subject to changes before 1.0. Errors are descriptive
`String` values, not yet stable machine-readable codes. Operations are synchronous;
callers own worker threads and UI progress. Export has no cancellation/progress
callback yet. A Rust API is provided; Kotlin/Swift bindings and mobile clients are
not implemented in this release.

Decoded samples are held in RAM as interleaved `i32`: approximately
`seconds × sample_rate × channels × 4` bytes, plus analysis and encoder buffers.
A 45-minute stereo side at 96 kHz needs about **1.93 GiB for samples alone**.
The 2 GB file limit is not a memory budget; constrained devices need chunked
processing before long recordings are practical.

Windows is locally tested with synthetic audio. Linux/macOS checks are defined
in `ci/check.yml`; Android/iOS builds and real cassette hardware are unverified.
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
[LICENSE](LICENSE), and [THIRD_PARTY.md](THIRD_PARTY.md). `ci/check.yml` is a
GitHub Actions template; this publishing credential lacks workflow scope, so it
must be installed as `.github/workflows/check.yml` by a workflow-authorized owner.
