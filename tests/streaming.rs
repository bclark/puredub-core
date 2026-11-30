//! A full cassette side, with an allocation ceiling that catches full-side buffering.
use puredub_core::{Audio, MAX_READ_FRAMES, Project, Track, export};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs,
    io::{BufWriter, Write},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

struct MeasuredAllocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for MeasuredAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
            PEAK.fetch_max(live, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            if size >= layout.size() {
                let live = LIVE.fetch_add(size - layout.size(), Relaxed) + size - layout.size();
                PEAK.fetch_max(live, Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        next
    }
}

#[global_allocator]
static ALLOCATOR: MeasuredAllocator = MeasuredAllocator;

#[test]
fn full_cassette_side_uses_bounded_memory_and_verifies_all_samples() {
    // Default is 45 minutes at the lowest supported rate for routine CI.
    // Set PUREDUB_TEST_RATE=48000 for the same test with a 778 MB WAV.
    let rate: u32 = std::env::var("PUREDUB_TEST_RATE")
        .map(|s| s.parse().unwrap())
        .unwrap_or(8000);
    let minutes: usize = std::env::var("PUREDUB_TEST_MINUTES")
        .map(|s| s.parse().unwrap())
        .unwrap_or(45);
    assert!((8000..=96000).contains(&rate));
    assert!((1..=90).contains(&minutes));
    let frames = rate as usize * minutes * 60;
    let root = std::env::temp_dir().join(format!("puredub-long-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let source = root.join("synthetic-cassette-side.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    // Write a real RIFF header with Hound, then a repeated stereo frame in chunks.
    // Full-scale opposite-polarity channels make channel/sample errors observable.
    let writer = hound::WavWriter::create(&source, spec).unwrap();
    writer.finalize().unwrap();
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&source)
        .unwrap();
    use std::io::{Read, Seek, SeekFrom};
    let header_len = file.metadata().unwrap().len();
    let mut chunk = vec![0; 6 * 8192];
    for frame in chunk.as_chunks_mut::<6>().0 {
        frame.copy_from_slice(&[0xff, 0xff, 0x7f, 0x00, 0x00, 0x80]);
    }
    file.seek(SeekFrom::End(0)).unwrap();
    let mut output = BufWriter::new(file);
    let data_bytes = frames as u64 * 6;
    let mut remaining = data_bytes;
    while remaining > 0 {
        let count = remaining.min(chunk.len() as u64) as usize;
        output.write_all(&chunk[..count]).unwrap();
        remaining -= count as u64;
    }
    output.flush().unwrap();
    let mut file = output.into_inner().unwrap();
    file.seek(SeekFrom::Start(4)).unwrap();
    file.write_all(&((header_len + data_bytes - 8) as u32).to_le_bytes())
        .unwrap();
    file.seek(SeekFrom::Start(header_len - 4)).unwrap();
    file.write_all(&(data_bytes as u32).to_le_bytes()).unwrap();
    file.flush().unwrap();
    drop(file);
    drop(chunk);
    let original_length = fs::metadata(&source).unwrap().len();

    let baseline = LIVE.load(Relaxed);
    PEAK.store(baseline, Relaxed);
    let audio = Audio::load(&source).unwrap();
    assert_eq!(audio.duration(), (minutes * 60) as f64);
    assert!(audio.peaks().len() <= 1800);
    assert_eq!(audio.full_scale_samples(), frames * 2);
    assert!(audio.read_frames(0, MAX_READ_FRAMES + 1).is_err());
    assert!(audio.read_frames(frames, 1).is_err());
    assert_eq!(
        audio.read_frames(frames - 1, 1).unwrap(),
        [8_388_607, -8_388_608]
    );
    assert_eq!(audio.read_frames(0, 1).unwrap(), [8_388_607, -8_388_608]);
    let project = Project {
        source: source.to_string_lossy().into(),
        artist: "Synthetic".into(),
        album: "Cassette side".into(),
        end: format!("{minutes}:00"),
        tracks: vec![Track {
            title: "Entire side".into(),
            side: "A".into(),
            start: "0:00".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(export(&project, &audio, &root).unwrap(), 1);
    let peak_extra = PEAK.load(Relaxed).saturating_sub(baseline);
    assert!(
        peak_extra < 32 * 1024 * 1024,
        "Peak extra allocation: {peak_extra} bytes"
    );
    println!(
        "Synthetic {minutes} minute stereo 24-bit side at {rate} Hz: {original_length} input bytes, {peak_extra} peak extra Rust allocation bytes"
    );
    let flac = root.join("Synthetic - Cassette side - Side A/01 - Entire side.flac");
    let mut decoded = claxon::FlacReader::open(flac).unwrap();
    assert_eq!(decoded.streaminfo().samples, Some(frames as u64));
    assert_ne!(decoded.streaminfo().md5sum, [0; 16]);
    for (i, sample) in decoded.samples().enumerate() {
        assert_eq!(
            sample.unwrap(),
            if i % 2 == 0 { 8_388_607 } else { -8_388_608 }
        );
    }
    assert_eq!(fs::metadata(&source).unwrap().len(), original_length);
    // Check unchanged source bytes at both ends without reading it into memory.
    let mut file = fs::File::open(&source).unwrap();
    for offset in [header_len, original_length - 6] {
        file.seek(SeekFrom::Start(offset)).unwrap();
        let mut frame = [0; 6];
        file.read_exact(&mut frame).unwrap();
        assert_eq!(frame, [0xff, 0xff, 0x7f, 0x00, 0x00, 0x80]);
    }
    drop(file);
    drop(decoded);
    drop(audio);
    fs::remove_dir_all(root).unwrap();
}
