# Changelog

## 0.1.0

- Extract the offline processing library from PureDub 0.1.0.
- Preserve integer PCM WAV import, waveform overview, quiet-region analysis,
  range validation, tagged FLAC export and post-tagging sample verification.
- Move atomic duration-based cut suggestions into the shared library.
- Add read-only audio accessors, seekable-reader import and version-checked project JSON.
- Add synthetic offline export and saved-project export examples.
- Retain the version-1 project shape, including the opaque legacy release_id field.
- No mobile clients, bindings, live capture, streaming or cancellation API yet.
