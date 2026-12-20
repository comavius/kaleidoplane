#[cfg(target_os = "linux")]
mod demo;
#[cfg(all(target_os = "linux", feature = "wasm"))]
mod wasm;

#[cfg(all(target_os = "linux", feature = "wasm"))]
const USAGE: &str = "Usage: kaleidoplane [--wasm <file.wasm> <width>x<height> [--time] [--reuse-instance] [--headless]]";
#[cfg(not(all(target_os = "linux", feature = "wasm")))]
const USAGE: &str = "Usage: kaleidoplane";

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut arguments = std::env::args_os().skip(1);
    let mode = arguments.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--help")) {
        println!("{USAGE}");
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        use std::{sync::Arc, time::Duration};

        use kaleido_core::renderer::RenderSessionFactory;

        let (open, continuous): (RenderSessionFactory, bool) = match mode.as_deref() {
            None => (Arc::new(demo::open), false),
            #[cfg(feature = "wasm")]
            Some(mode) if mode == std::ffi::OsStr::new("--wasm") => {
                let path = arguments.next().ok_or(USAGE)?;
                let size = arguments.next().ok_or(USAGE)?;
                let mut headless = false;
                let mut reuse_instance = false;
                let mut with_time = false;
                for flag in arguments {
                    match flag.to_str() {
                        Some("--time") if !with_time => with_time = true,
                        Some("--reuse-instance") if !reuse_instance => reuse_instance = true,
                        Some("--headless") if !headless => headless = true,
                        _ => return Err(USAGE.into()),
                    }
                }
                let plugin =
                    wasm::TexturePlugin::load(path.as_ref(), &size, with_time, reuse_instance)?;
                if headless {
                    plugin.render_once()?;
                    return Ok(());
                }
                (Arc::new(move |device, queue| plugin.open(device, queue)), with_time)
            }
            _ => return Err(USAGE.into()),
        };
        // SAFETY: the factories use Studio's device and queue on its worker.
        // GraphSession submits all texture writes before returning each frame.
        unsafe {
            if continuous {
                kaleido_studio::run_with_renderer_at_interval(open, Duration::from_millis(16))?;
            } else {
                kaleido_studio::run_with_renderer(open)?;
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        if mode.is_some() {
            return Err("Wasm texture execution is available on Linux".into());
        }
        kaleido_studio::run()?;
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "wasm"))]
fn parse_texture_size(size: &std::ffi::OsStr) -> Result<[u32; 2], &'static str> {
    let parse = || {
        let (width, height) = size.to_str()?.split_once('x')?;
        let size = [width.parse().ok()?, height.parse().ok()?];
        size.iter().all(|&dimension| dimension > 0).then_some(size)
    };
    parse().ok_or("texture size must be <width>x<height> with positive integers")
}
