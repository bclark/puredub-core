use puredub_core::{Audio, MAX_READ_FRAMES, Project, Track, export};
use std::{fs, io::Cursor};

fn wav(bits: u16, channels: u16, count: usize) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels,
            sample_rate: 8000,
            bits_per_sample: bits,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..count {
        writer
            .write_sample(if i % 2 == 0 {
                (1 << (bits - 1)) - 1
            } else {
                -(1 << (bits - 1))
            })
            .unwrap();
    }
    writer.finalize().unwrap();
    bytes.into_inner()
}

#[test]
fn ranges_truncation_source_changes_and_tiny_tracks_are_safe() {
    let root = std::env::temp_dir().join(format!("puredub-source-safety-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    for bits in [16, 24] {
        for channels in [1, 2] {
            let bytes = wav(bits, channels, 3 * channels as usize);
            assert!(Audio::read(Cursor::new(bytes[..bytes.len() - 1].to_vec())).is_err());
            let audio = Audio::read(Cursor::new(bytes)).unwrap();
            assert!(audio.read_frames(usize::MAX, 1).is_err());
            assert!(audio.read_frames(0, MAX_READ_FRAMES + 1).is_err());
            assert!(audio.read_frames(3, 0).unwrap().is_empty());
            let project = Project {
                artist: "Synthetic".into(),
                album: format!("Tiny {bits} {channels}"),
                end: "0.000375".into(),
                tracks: vec![Track {
                    title: "Tiny".into(),
                    side: "A".into(),
                    start: "0".into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            assert_eq!(export(&project, &audio, &root).unwrap(), 1);
            let path = root.join(format!(
                "Synthetic - Tiny {bits} {channels} - Side A/01 - Tiny.flac"
            ));
            let mut reader = claxon::FlacReader::open(path).unwrap();
            assert_eq!(reader.samples().count(), 3 * channels as usize);
        }
    }
    let source = root.join("synthetic.wav");
    fs::write(&source, wav(24, 2, 16000)).unwrap();
    let audio = Audio::load(&source).unwrap();
    // An in-place source truncation must never produce stale or zero-padded PCM.
    fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_len(100)
        .unwrap();
    assert!(audio.read_frames(0, 1).unwrap_err().contains("changed"));
    drop(audio);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn padded_24_bit_containers_seek_by_storage_width() {
    use std::io::Write;
    for channels in [1u16, 2] {
        let count = (MAX_READ_FRAMES + 31) * channels as usize;
        let samples: Vec<i32> = (0..count)
            .map(|i| ((i * 7919) % 16_777_216) as i32 - 8_388_608)
            .collect();
        let mut bytes = Vec::new();
        bytes.write_all(b"RIFF").unwrap();
        bytes
            .write_all(&(36 + count as u32 * 4).to_le_bytes())
            .unwrap();
        bytes.write_all(b"WAVEfmt ").unwrap();
        bytes.write_all(&16u32.to_le_bytes()).unwrap();
        bytes.write_all(&1u16.to_le_bytes()).unwrap();
        bytes.write_all(&channels.to_le_bytes()).unwrap();
        bytes.write_all(&8000u32.to_le_bytes()).unwrap();
        bytes
            .write_all(&(8000u32 * u32::from(channels) * 4).to_le_bytes())
            .unwrap();
        bytes.write_all(&(channels * 4).to_le_bytes()).unwrap();
        bytes.write_all(&24u16.to_le_bytes()).unwrap();
        bytes.write_all(b"data").unwrap();
        bytes.write_all(&(count as u32 * 4).to_le_bytes()).unwrap();
        for sample in &samples {
            bytes.write_all(&sample.to_le_bytes()).unwrap();
        }
        let audio = Audio::read(Cursor::new(bytes)).unwrap();
        for (first, frames) in [(17, 100), (MAX_READ_FRAMES, 31), (0, 3)] {
            let start = first * channels as usize;
            let end = start + frames * channels as usize;
            assert_eq!(
                audio.read_frames(first, frames).unwrap(),
                samples[start..end]
            );
        }
    }
}

#[test]
fn high_rate_import_has_an_explicit_export_limit_before_creating_output() {
    let mut bytes = wav(24, 2, 16000);
    bytes[24..28].copy_from_slice(&192000u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&(192000u32 * 2 * 3).to_le_bytes());
    let audio = Audio::read(Cursor::new(bytes)).unwrap();
    assert_eq!(audio.spec().sample_rate, 192000);
    let project = Project {
        end: "0.01".into(),
        tracks: vec![Track {
            side: "A".into(),
            start: "0".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let missing_parent =
        std::env::temp_dir().join(format!("puredub-rate-no-output-{}", std::process::id()));
    let error = export(&project, &audio, &missing_parent).unwrap_err();
    assert!(error.contains("96 kHz"));
    assert!(!missing_parent.exists());
}
