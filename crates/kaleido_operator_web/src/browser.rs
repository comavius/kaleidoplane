use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use dpi::PhysicalSize;
use euclid::{Box2D, Point2D};
use kaleido_core::renderer::RenderResult;
use servo::{
    Cursor, DeviceIntRect, EmbedderControl, EmbedderControlId, EventLoopWaker, InputEvent,
    InputMethodType, Preferences, RenderingContext, RgbaImage, Servo, ServoBuilder,
    SoftwareRenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use url::Url;

pub(crate) struct LatestFrame {
    pixels: Mutex<Option<Arc<RgbaImage>>>,
    status: Mutex<PageStatus>,
}

#[derive(Clone)]
pub(crate) struct PageStatus {
    pub url: Arc<Url>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub cursor: Cursor,
    pub ime: Option<ImeField>,
}

#[derive(Clone, Copy)]
pub(crate) struct ImeField {
    pub bounds: DeviceIntRect,
    pub secure: bool,
}

impl LatestFrame {
    pub fn status(&self) -> PageStatus {
        self.status.lock().expect("Web page status").clone()
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Navigate(Url),
    Back,
    Forward,
    Reload,
    Focus(bool),
    Input(InputEvent),
}

pub(crate) struct Browser {
    requests: SyncSender<Request>,
    controls: Sender<(Arc<LatestFrame>, Action)>,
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
                let (controls, actions) = mpsc::channel();
                // Join Servo before process teardown destroys SpiderMonkey's native globals.
                // SAFETY: this function has C ABI, remains valid for the life of
                // the process, and handles the absence of a running worker.
                if unsafe { libc::atexit(shutdown_browser) } != 0 {
                    return Err(std::io::Error::other("Could not register Servo shutdown"));
                }
                let waker = BrowserWaker(requests.clone());
                let worker = thread::Builder::new()
                    .name("kaleido-servo".into())
                    .spawn(move || run(incoming, actions, waker))?;
                Ok(Self {
                    requests,
                    controls,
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

    pub(crate) fn control(&self, frame: Arc<LatestFrame>, action: Action) -> RenderResult<()> {
        self.controls
            .send((frame, action))
            .map_err(|_| "Servo worker stopped")?;
        let _ = self.requests.try_send(Request::Wake);
        Ok(())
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

fn run(
    requests: Receiver<Request>,
    actions: Receiver<(Arc<LatestFrame>, Action)>,
    waker: BrowserWaker,
) {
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

        for (frame, action) in actions.try_iter() {
            if let Some(page) = pages.iter().find(|page| Arc::ptr_eq(&frame, &page.frame)) {
                page.control(action);
            }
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

struct PageDelegate {
    ready: Cell<bool>,
    frame: Arc<LatestFrame>,
    ime_id: Cell<Option<EmbedderControlId>>,
}

impl WebViewDelegate for PageDelegate {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.ready.set(true);
    }

    fn notify_url_changed(&self, _: WebView, url: Url) {
        self.frame.status.lock().expect("Web page status").url = Arc::new(url);
    }

    fn notify_history_changed(&self, _: WebView, entries: Vec<Url>, current: usize) {
        let mut status = self.frame.status.lock().expect("Web page status");
        status.can_go_back = current > 0;
        status.can_go_forward = current + 1 < entries.len();
    }

    fn notify_cursor_changed(&self, _: WebView, cursor: Cursor) {
        self.frame.status.lock().expect("Web page status").cursor = cursor;
    }

    fn show_embedder_control(&self, _: WebView, control: EmbedderControl) {
        if let EmbedderControl::InputMethod(field) = control {
            self.ime_id.set(Some(field.id()));
            self.frame.status.lock().expect("Web page status").ime = Some(ImeField {
                bounds: field.position(),
                secure: matches!(field.input_method_type(), InputMethodType::Password),
            });
        }
    }

    fn hide_embedder_control(&self, _: WebView, id: EmbedderControlId) {
        if self.ime_id.get() == Some(id) {
            self.ime_id.set(None);
            self.frame.status.lock().expect("Web page status").ime = None;
        }
    }
}

struct WebPage {
    view: WebView,
    surface: Rc<SoftwareRenderingContext>,
    delegate: Rc<PageDelegate>,
    frame: Arc<LatestFrame>,
}

impl WebPage {
    fn new(servo: &Servo, [width, height]: [u32; 2], url: Url) -> RenderResult<Self> {
        // Servo uses the surfman connection to share WebGL canvas surfaces with WebRender.
        let surface = SoftwareRenderingContext::new(PhysicalSize::new(width, height))
            .map_err(|error| format!("Could not create Servo's offscreen context: {error:?}"))?;
        let surface = Rc::new(surface);
        let frame = Arc::new(LatestFrame {
            pixels: Mutex::new(None),
            status: Mutex::new(PageStatus {
                url: Arc::new(url.clone()),
                can_go_back: false,
                can_go_forward: false,
                cursor: Cursor::Default,
                ime: None,
            }),
        });
        let delegate = Rc::new(PageDelegate {
            ready: Cell::new(false),
            frame: frame.clone(),
            ime_id: Cell::new(None),
        });
        let view = WebViewBuilder::new(servo, surface.clone())
            .url(url)
            .delegate(delegate.clone())
            .build();
        Ok(Self {
            view,
            surface,
            delegate,
            frame,
        })
    }

    fn control(&self, action: Action) {
        match action {
            Action::Navigate(url) => self.view.load(url),
            Action::Back if self.view.can_go_back() => {
                self.view.go_back(1);
            }
            Action::Forward if self.view.can_go_forward() => {
                self.view.go_forward(1);
            }
            Action::Back | Action::Forward => {}
            Action::Reload => self.view.reload(),
            Action::Focus(focused) => self.view.set_focused(focused),
            Action::Input(event) => {
                self.view.notify_input_event(event);
            }
        }
    }

    fn paint_if_ready(&self) {
        if !self.delegate.ready.take() {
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
