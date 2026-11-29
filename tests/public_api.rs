use puredub_core::{Audio, Project, Track, regions};
use std::io::Cursor;

#[test]
fn manual_projects_work_without_services_and_failed_suggestions_are_atomic() {
    let mut bytes = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut bytes, spec).unwrap();
    for i in 0..24000 {
        writer.write_sample((i % 1000) as i16).unwrap();
    }
    writer.finalize().unwrap();
    // Audio::read must rewind, since the cursor is currently at the end.
    let audio = Audio::read(bytes).unwrap();
    assert_eq!(audio.duration(), 3.0);
    assert_eq!(audio.read_frames(0, 24000).unwrap().len(), 24000);
    assert_eq!(audio.spec().sample_rate, 8000);
    assert!(!audio.peaks().is_empty());
    let mut project = Project {
        end: "0:03".into(),
        tracks: vec![
            Track {
                title: "Manual one".into(),
                side: "A".into(),
                length_ms: Some(1000),
                ..Default::default()
            },
            Track {
                title: "Manual two".into(),
                side: "A".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    project.suggest_starts(&audio, false).unwrap();
    assert_eq!(
        regions(&project, &audio).unwrap(),
        vec![(0, 0, 8000), (1, 8000, 24000)]
    );
    let saved = project.to_json().unwrap();
    let mut reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.tracks[1].start, "0:01.000");
    reopened.tracks[0].length_ms = Some(0);
    assert!(reopened.suggest_starts(&audio, true).is_err());
    assert_eq!(reopened.tracks[1].start, "0:01.000");
    reopened.tracks[0].length_ms = Some(5000);
    assert!(reopened.suggest_starts(&audio, false).is_err());
    assert_eq!(reopened.tracks[0].start, "0:00.000");
    reopened.version = 2;
    assert!(reopened.to_json().is_err());
    let mut unsupported: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    unsupported["version"] = 2.into();
    assert!(Project::from_json(&serde_json::to_vec(&unsupported).unwrap()).is_err());
}
