# Contributing

Open an issue with the concrete input, expected behavior and reproduction steps.
Do not upload copyrighted recordings or private project paths; prefer short
synthetic WAVs. Label synthetic evidence explicitly.

Use stable Rust. Run formatting, tests, Clippy and documentation checks from the
README. Changes to cuts, import, tagging or encoding must exercise source/sample
preservation, range validation and overwrite protection. Keep GUI, network,
playback, hardware capture and metadata-provider dependencies out of this crate.

The pre-1.0 API can change, but describe breaking changes in CHANGELOG.md. Track mobile bindings as follow-up work. Keep import, previews, encoding and
verification bounded; the streaming integration test enforces an allocation ceiling.
Hardware tests must state interface, input routing, sample format, platform and
whether both channels were independently verified.

Contributions are provided under the repository's MIT license. Preserve original
copyright notices and document new dependency licenses in THIRD_PARTY.md.
