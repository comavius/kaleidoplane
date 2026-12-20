use bevy_app::{App, AppExit};
use clap::Parser;
use kaleido_studio::KaleidoStudioPlugin;

#[derive(Parser)]
#[command(about = "Run Kaleido Studio", version)]
struct Cli {}

fn main() -> AppExit {
    Cli::parse();

    App::new().add_plugins(KaleidoStudioPlugin).run()
}
