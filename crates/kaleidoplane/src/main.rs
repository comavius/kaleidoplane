#[cfg(target_os = "linux")]
mod demo;
#[cfg(target_os = "linux")]
mod wasm;
#[cfg(all(target_os = "linux", feature = "web"))]
mod web;

const USAGE: &str = "Usage: kaleidoplane [--wasm <file.wasm> <width>x<height> [--time] [--reuse-instance] [--headless] | --web <width>x<height> [url]]";

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--help")) {
        println!("{USAGE}");
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        use std::{ffi::OsStr, sync::Arc, time::Duration};

        let mut continuous = false;
        let open: kaleido_core::renderer::RenderSessionFactory = match mode.as_deref() {
            None => Arc::new(demo::open),
            Some(mode) if mode == OsStr::new("--wasm") => {
                let path = args.next().ok_or(USAGE)?;
                let size = args.next().ok_or(USAGE)?;
                let mut headless = false;
                let mut reuse_instance = false;
                let mut with_time = false;
                for flag in args {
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
                continuous = with_time;
                Arc::new(move |device, queue| plugin.open(device, queue))
            }
            #[cfg(feature = "web")]
            Some(mode) if mode == OsStr::new("--web") => {
                let size = parse_texture_size(&args.next().ok_or(USAGE)?)?;
                let url = args
                    .next()
                    .map(|url| url.into_string().map_err(|_| "URL must be UTF-8"))
                    .transpose()?;
                if args.next().is_some() {
                    return Err(USAGE.into());
                }
                continuous = true;
                Arc::new(move |device, queue| web::open(device, queue, size, url.as_deref()))
            }
            #[cfg(not(feature = "web"))]
            Some(mode) if mode == OsStr::new("--web") => {
                return Err("Rebuild with --features web to use the Web operator".into());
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
            return Err("Wasm and Web texture execution are available on Linux".into());
        }
        kaleido_studio::run()?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn parse_texture_size(size: &std::ffi::OsStr) -> Result<[u32; 2], &'static str> {
    let parse = || {
        let (width, height) = size.to_str()?.split_once('x')?;
        let size = [width.parse().ok()?, height.parse().ok()?];
        size.iter().all(|&dimension| dimension > 0).then_some(size)
    };
    parse().ok_or("texture size must be <width>x<height> with positive integers")
}
