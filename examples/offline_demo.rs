//! Synthetic audio only. No cassette hardware, metadata service or GUI required.
use puredub_core::{Audio, Project, Track, export, time};
use std::{fs, path::PathBuf};

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 1 {
        return Err("Usage: cargo run --example offline_demo -- <new-demo-directory>".into());
    }
    let root = PathBuf::from(&args[0]);
    fs::create_dir(&root).map_err(|e| format!("Choose a NEW demo directory: {e}"))?;
    let source = root.join("synthetic.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 8000,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&source)
        .map_err(|e| e.to_string())?;
    let mut writer = hound::WavWriter::new(file, spec).map_err(|e| e.to_string())?;
    for frame in 0..16000 {
        for sample in [frame * 127, -frame * 127] {
            writer.write_sample(sample).map_err(|e| e.to_string())?;
        }
    }
    writer.finalize().map_err(|e| e.to_string())?;
    let audio = Audio::load(&source)?;
    let mut project = Project {
        source: source.to_string_lossy().into(),
        artist: "Synthetic demo".into(),
        album: "Offline export".into(),
        end: time(audio.duration()),
        tracks: vec![
            Track {
                title: "First second".into(),
                side: "A".into(),
                length_ms: Some(1000),
                ..Default::default()
            },
            Track {
                title: "Second second".into(),
                side: "A".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    project.suggest_starts(&audio, false)?;
    let count = export(&project, &audio, &root)?;
    println!(
        "Exported and sample-verified {count} synthetic tracks in {}",
        root.display()
    );
    Ok(())
}
