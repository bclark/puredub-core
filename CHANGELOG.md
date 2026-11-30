# Changelog

## 0.2.0 unreleased

- Retain seekable WAV sources and compact analysis instead of complete PCM arrays.
- Encode FLAC frames directly to disk, finalize STREAMINFO and MD5, then tag and
  verify samples with bounded source reads.
- Replace `Audio::samples()` with bounded `Audio::read_frames(first, count)`.
  `Audio::read` now owns a `Read + Seek + Send + 'static` source.
- Accept RIFF WAV up to approximately 4 GiB; detect truncated or modified sources.
- Explicitly report the existing pinned encoder's 96 kHz export ceiling.
- Preserve version-1 project JSON, tagging, exclusive exports and integer PCM.
- Add full cassette-side allocation tests plus source and container safety checks.

## 0.1.0

- Extract the offline processing library from PureDub 0.1.0.
- Preserve integer PCM WAV import, waveform overview, quiet-region analysis,
  range validation, tagged FLAC export and post-tagging sample verification.
- Move atomic duration-based cut suggestions into the shared library.
- Add read-only audio accessors, seekable-reader import and version-checked project JSON.
- Add synthetic offline export and saved-project export examples.
- Retain the version-1 project shape, including the opaque legacy release_id field.
- No mobile clients, bindings, live capture, streaming or cancellation API yet.
