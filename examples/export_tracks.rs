//! Export a manually authored or previously saved project, without a GUI or network.
use puredub_core::{Audio, Project, export};
use std::{fs, path::PathBuf};

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err(
            "Usage: cargo run --example export_tracks -- <project.json> <existing-output-parent>"
                .into(),
        );
    }
    let project = Project::from_json(&fs::read(&args[0]).map_err(|e| e.to_string())?)?;
    let audio = Audio::load(&PathBuf::from(&project.source))?;
    let count = export(&project, &audio, &PathBuf::from(&args[1]))?;
    println!("Exported and sample-verified {count} tracks. Source unchanged.");
    Ok(())
}
