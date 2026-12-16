#[cfg(target_os = "linux")]
mod demo;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    // SAFETY: the graph session submits through the supplied queue on Studio's worker
    // and returns its textures only after submitting their writes.
    unsafe { kaleido_studio::run_with_renderer(std::sync::Arc::new(demo::open)) }?;
    #[cfg(not(target_os = "linux"))]
    kaleido_studio::run()?;
    Ok(())
}
