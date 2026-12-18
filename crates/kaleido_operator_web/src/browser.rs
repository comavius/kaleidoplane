use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use dpi::PhysicalSize;
use euclid::{Box2D, Point2D};
use kaleido_core::renderer::RenderResult;
use servo::{
    EventLoopWaker, Preferences, RenderingContext, RgbaImage, Servo, ServoBuilder,
    SoftwareRenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use url::Url;

#[derive(Default)]
pub(crate) struct LatestFrame {
    pixels: Mutex<Option<Arc<RgbaImage>>>,
}

pub(crate) struct Browser {
    requests: SyncSender<Request>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

static BROWSER: OnceLock<Result<Browser, std::io::Error>> = OnceLock::new();

enum Request {
    Open {
        size: [u32; 2],
        url: Url,
        result: SyncSender<RenderResult<Arc<LatestFrame>>>,
    },
    Close {
        frame: Arc<LatestFrame>,
        done: SyncSender<()>,
    },
    Wake,
    Shutdown,
}

impl Browser {
    pub(crate) fn shared() -> RenderResult<&'static Self> {
        // Servo initializes process-wide preferences, options, and SpiderMonkey.
        // Keep one instance alive so additional operators can open independent views.
        BROWSER
            .get_or_init(|| {
                let (requests, incoming) = mpsc::sync_channel(1);
                // Join Servo before process teardown destroys SpiderMonkey's native globals.
                // SAFETY: this function has C ABI, remains valid for the life of
                // the process, and handles the absence of a running worker.
                if unsafe { libc::atexit(shutdown_browser) } != 0 {
                    return Err(std::io::Error::other("Could not register Servo shutdown"));
                }
                let waker = BrowserWaker(requests.clone());
                let worker = thread::Builder::new()
                    .name("kaleido-servo".into())
                    .spawn(move || run(incoming, waker))?;
                Ok(Self {
                    requests,
                    worker: Mutex::new(Some(worker)),
                })
            })
            .as_ref()
            .map_err(|error| format!("Could not start Servo: {error}").into())
    }

    pub(crate) fn open(&self, size: [u32; 2], url: Url) -> RenderResult<Arc<LatestFrame>> {
        let (result, opened) = mpsc::sync_channel(1);
        self.requests
            .send(Request::Open { size, url, result })
            .map_err(|_| "Servo worker stopped")?;
        opened
            .recv()
            .map_err(|_| "Servo worker stopped opening a page")?
    }

    pub(crate) fn close(&self, frame: Arc<LatestFrame>) {
        let (done, closed) = mpsc::sync_channel(1);
        if self.requests.send(Request::Close { frame, done }).is_ok() {
            let _ = closed.recv();
        }
    }

    pub(crate) fn frame(&self, frame: &LatestFrame) -> RenderResult<Option<Arc<RgbaImage>>> {
        let running = self
            .worker
            .lock()
            .map_err(|_| "Servo worker lock poisoned")?
            .as_ref()
            .is_some_and(|worker| !worker.is_finished());
        if !running {
            return Err("Servo worker stopped".into());
        }
        Ok(frame
            .pixels
            .lock()
            .map_err(|_| "Web frame lock poisoned")?
            .clone())
    }
}

extern "C" fn shutdown_browser() {
    let Some(Ok(browser)) = BROWSER.get() else {
        return;
    };
    let worker = browser
        .worker
        .lock()
        .ok()
        .and_then(|mut worker| worker.take());
    if let Some(worker) = worker
        && worker.thread().id() != thread::current().id()
    {
        let _ = browser.requests.send(Request::Shutdown);
        let _ = worker.join();
    }
}

fn run(requests: Receiver<Request>, waker: BrowserWaker) {
    let servo = ServoBuilder::default()
        .event_loop_waker(Box::new(waker))
        .preferences(Preferences {
            dom_webgl2_enabled: true,
            ..Preferences::default()
        })
        .build();
    let mut pages = Vec::<WebPage>::new();
    let mut next = requests.recv().ok();
    while let Some(request) = next {
        match request {
            Request::Open { size, url, result } => match WebPage::new(&servo, size, url) {
                Ok(page) => {
                    if result.send(Ok(page.frame.clone())).is_ok() {
                        pages.push(page);
                    }
                }
                Err(error) => {
                    let _ = result.send(Err(error));
                }
            },
            Request::Close { frame, done } => {
                // Release the view and its GL context on the browser thread before
                // the operator's owner continues tearing down its render session.
                pages.retain(|page| !Arc::ptr_eq(&frame, &page.frame));
                let _ = done.send(());
            }
            Request::Wake => {}
            Request::Shutdown => return,
        }

        servo.spin_event_loop();
        for page in &pages {
            page.paint_if_ready();
        }
        next = if pages.iter().any(|page| page.view.animating()) {
            match requests.recv_timeout(Duration::from_millis(16)) {
                Ok(request) => Some(request),
                Err(RecvTimeoutError::Timeout) => Some(Request::Wake),
                Err(RecvTimeoutError::Disconnected) => None,
            }
        } else {
            requests.recv().ok()
        };
    }
}

#[derive(Clone)]
struct BrowserWaker(SyncSender<Request>);

impl EventLoopWaker for BrowserWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        // Any queued request also pumps Servo, so one pending wake is enough.
        let _ = self.0.try_send(Request::Wake);
    }
}

#[derive(Default)]
struct FrameReady(Cell<bool>);

impl WebViewDelegate for FrameReady {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.0.set(true);
    }
}

struct WebPage {
    view: WebView,
    surface: Rc<SoftwareRenderingContext>,
    ready: Rc<FrameReady>,
    frame: Arc<LatestFrame>,
}

impl WebPage {
    fn new(servo: &Servo, [width, height]: [u32; 2], url: Url) -> RenderResult<Self> {
        // Servo uses the surfman connection to share WebGL canvas surfaces with WebRender.
        let surface = SoftwareRenderingContext::new(PhysicalSize::new(width, height))
            .map_err(|error| format!("Could not create Servo's offscreen context: {error:?}"))?;
        let surface = Rc::new(surface);
        let ready = Rc::new(FrameReady::default());
        let view = WebViewBuilder::new(servo, surface.clone())
            .url(url)
            .delegate(ready.clone())
            .build();
        Ok(Self {
            view,
            surface,
            ready,
            frame: Arc::new(LatestFrame::default()),
        })
    }

    fn paint_if_ready(&self) {
        if !self.ready.0.take() {
            return;
        }
        let size = self.surface.size();
        let rect = Box2D::new(
            Point2D::origin(),
            Point2D::new(size.width as i32, size.height as i32),
        );
        self.view.paint();
        let frame = self.surface.read_to_image(rect);
        self.surface.present();
        if let Some(frame) = frame {
            *self.frame.pixels.lock().expect("Web frame lock") = Some(Arc::new(frame));
        }
    }
}
