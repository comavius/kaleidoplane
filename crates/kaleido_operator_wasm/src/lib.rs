//! Wasmtime graph operators using the renderer's native device through WASI WebGPU.

mod data;

use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use futures::{FutureExt, channel::oneshot, future};
use kaleido_core::{
    data::Data,
    operator::{EvaluationResult, Module, Operator, PortSpecs, RootModule},
};
use kaleido_wasi_webgpu::{
    Context as WebGpuContext, ContextView as WebGpuContextView, DeviceMonitor, Frame,
};
use wasmtime::{
    Cache, CacheConfig, Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline,
    component::{Component, HasSelf, InstancePre, Linker, ResourceTable, TypedFunc},
    ensure, format_err,
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

mod bindings {
    wasmtime::component::bindgen!({
        path: "../kaleido_plugin_wasm/wit",
        world: "operator",
        imports: { default: trappable },
        require_store_data_send: true,
        with: {
            "wasi:webgpu/webgpu": kaleido_wasi_webgpu::webgpu,
        },
    });
}

use bindings::kaleido::plugin::data as data_api;

const MAX_OBJECTS: usize = 4096;
const MAX_HOST_BYTES: usize = 64 * 1024 * 1024;

struct State {
    device: wgpu::Device,
    monitor: Arc<DeviceMonitor>,
    frame: Frame,
    table: ResourceTable,
    wasi: WasiCtx,
    limits: StoreLimits,
    objects: Vec<Data>,
    inputs: Vec<Option<u32>>,
    outputs: Vec<Option<u32>>,
    ports: PortSpecs,
    host_bytes: usize,
}

impl WebGpuContextView for State {
    fn webgpu_context(&mut self) -> WebGpuContext<'_> {
        WebGpuContext {
            device: &self.device,
            monitor: &self.monitor,
            frame: &mut self.frame,
            table: &mut self.table,
        }
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl State {
    fn insert(&mut self, data: Data) -> wasmtime::Result<u32> {
        ensure!(
            self.objects.len() < MAX_OBJECTS,
            "too many plugin data objects"
        );
        let handle = self.objects.len() as u32;
        self.objects.push(data);
        Ok(handle)
    }

    fn data(&self, handle: u32) -> wasmtime::Result<&Data> {
        self.objects
            .get(handle as usize)
            .ok_or_else(|| format_err!("invalid plugin handle {handle}"))
    }
}

/// A compiled plugin that can be attached to a renderer after loading.
#[derive(Clone)]
pub struct WasmPlugin {
    instance: InstancePre<State>,
}

/// Evaluates a compiled plugin for a graph node.
pub struct WasmOperator {
    name: String,
    ports: PortSpecs,
    device: wgpu::Device,
    device_address: usize,
    monitor: Arc<DeviceMonitor>,
    timeout: Duration,
    plugin: WasmPlugin,
    reusable: Option<Mutex<Option<Runtime>>>,
}

struct Runtime {
    store: Store<State>,
    evaluate: Option<TypedFunc<(), (Result<(), String>,)>>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid Wasm execution timeout")]
    InvalidTimeout,
    #[error("could not start a Wasm worker: {0}")]
    Worker(#[from] std::io::Error),
    #[error("Wasm execution exceeded its deadline")]
    Timeout,
    #[error("Wasm component failed: {0:#}")]
    Wasm(#[from] wasmtime::Error),
    #[error("Wasm guest reported an error: {0}")]
    Guest(String),
    #[error("Wasm operator is on a different GPU device from the renderer")]
    DeviceMismatch,
}

impl WasmPlugin {
    /// Compiles and links a component before any renderer device is needed.
    pub fn compile(component: impl AsRef<[u8]>) -> Result<Self, Error> {
        let mut config = Config::new();
        config
            .epoch_interruption(true)
            .wasm_component_model_async(true)
            .cranelift_opt_level(wasmtime::OptLevel::None)
            .cache(Cache::new(CacheConfig::new()).ok());
        let engine = Engine::new(&config)?;
        let component = Component::new(&engine, component)?;
        let mut linker = Linker::<State>::new(&engine);
        kaleido_wasi_webgpu::add_to_linker(&mut linker)?;
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
        data_api::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        Ok(Self {
            instance: linker.instantiate_pre(&component)?,
        })
    }

    /// Attaches this plugin to the device and queue used to render its graph.
    pub fn attach(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        name: impl Into<String>,
        ports: PortSpecs,
        timeout: Duration,
    ) -> Result<WasmOperator, Error> {
        validate_timeout(timeout)?;
        self.operator(device, name, ports, timeout)
    }

    fn operator(
        &self,
        device: &wgpu::Device,
        name: impl Into<String>,
        ports: PortSpecs,
        timeout: Duration,
    ) -> Result<WasmOperator, Error> {
        let device_address = native_device_address(device).ok_or(Error::DeviceMismatch)?;
        Ok(WasmOperator {
            name: name.into(),
            ports,
            device: device.clone(),
            device_address,
            monitor: DeviceMonitor::shared(device, device_address),
            timeout,
            plugin: self.clone(),
            reusable: None,
        })
    }
}

fn validate_timeout(timeout: Duration) -> Result<(), Error> {
    if timeout.is_zero() || Instant::now().checked_add(timeout).is_none() {
        return Err(Error::InvalidTimeout);
    }
    Ok(())
}

impl WasmOperator {
    pub fn new(
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        name: impl Into<String>,
        ports: PortSpecs,
        component: impl AsRef<[u8]>,
        timeout: Duration,
    ) -> Result<Self, Error> {
        validate_timeout(timeout)?;
        let plugin = WasmPlugin::compile(component)?;
        plugin.operator(device, name, ports, timeout)
    }

    /// Keeps guest state between successful evaluations. On failure the instance is discarded.
    pub fn reuse_instance(mut self) -> Self {
        self.reusable = Some(Mutex::new(None));
        self
    }

    fn new_runtime(&self) -> Result<Runtime, Error> {
        let mut table = ResourceTable::new();
        table.set_max_capacity(MAX_OBJECTS);
        let state = State {
            device: self.device.clone(),
            monitor: self.monitor.clone(),
            frame: Frame::default(),
            table,
            wasi: WasiCtx::builder().inherit_stderr().build(),
            limits: StoreLimitsBuilder::new()
                .memory_size(MAX_HOST_BYTES)
                .table_elements(131_072)
                .instances(16)
                .memories(4)
                .tables(16)
                .build(),
            objects: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            ports: self.ports.clone(),
            host_bytes: 0,
        };
        let mut store = Store::new(self.plugin.instance.engine(), state);
        store.limiter(|state| &mut state.limits);
        Ok(Runtime {
            store,
            evaluate: None,
        })
    }

    fn run_frame(
        &self,
        Runtime { store, evaluate }: &mut Runtime,
        inputs: Vec<Option<Data>>,
    ) -> Result<(Vec<Option<Data>>, Vec<wgpu::CommandBuffer>), Error> {
        let state = store.data_mut();
        state.inputs.clear();
        state.outputs.resize(self.ports.outputs.len(), None);
        state.host_bytes = 0;
        state.register_inputs(&self.ports, inputs)?;
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .ok_or(Error::InvalidTimeout)?;
        // Epoch interruption covers CPU-bound guests. The channel also wakes a suspended call.
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |_| {
            Ok(if Instant::now() >= deadline {
                UpdateDeadline::Interrupt
            } else {
                UpdateDeadline::Continue(1)
            })
        });
        let (cancel, wait) = mpsc::channel::<()>();
        let (expired, expiration) = oneshot::channel();
        let engine = self.plugin.instance.engine().clone();
        let watchdog = thread::Builder::new()
            .name("kaleido-wasm-watchdog".into())
            .spawn(move || {
                if wait.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    engine.increment_epoch();
                    let _ = expired.send(());
                    // A concurrent store can extend its epoch deadline immediately before this tick.
                    while wait.recv_timeout(Duration::from_millis(1))
                        == Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        engine.increment_epoch();
                    }
                }
            })?;

        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let result = futures::executor::block_on(async {
            let run = async {
                if evaluate.is_none() {
                    let instance = self.plugin.instance.instantiate_async(&mut *store).await?;
                    *evaluate = Some(instance.get_typed_func(&mut *store, "evaluate")?);
                }
                let (result,) = evaluate
                    .as_ref()
                    .expect("Wasm evaluate export")
                    .call_async(&mut *store, ())
                    .await?;
                Ok::<_, wasmtime::Error>(result)
            };
            match future::select(run.boxed(), expiration).await {
                future::Either::Left((result, _)) => result?.map_err(Error::Guest),
                future::Either::Right(_) => Err(Error::Timeout),
            }
        });
        let timed_out = Instant::now() >= deadline;
        drop(cancel);
        watchdog.join().expect("Wasm watchdog panicked");
        let errors = [validation.pop(), memory.pop(), internal.pop()];
        if timed_out {
            return Err(Error::Timeout);
        }
        result?;
        if let Some(error) = errors
            .into_iter()
            .filter_map(|error| error.now_or_never().flatten())
            .next()
        {
            return Err(format_err!("{error}").into());
        }
        let state = store.data_mut();
        let outputs = state.take_outputs(&self.ports.outputs)?;
        state.objects.clear();
        Ok((outputs, state.frame.take_commands()))
    }
}

impl Operator for WasmOperator {
    const MODULE: Module = Module {
        root: RootModule::Std,
        path: &["wasm"],
    };

    fn display_name(&self) -> &str {
        &self.name
    }

    fn port_specs(&self) -> PortSpecs {
        self.ports.clone()
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        if native_device_address(device) != Some(self.device_address) {
            return Err(Box::new(Error::DeviceMismatch));
        }
        let Some(reusable) = &self.reusable else {
            return Ok(self.run_frame(&mut self.new_runtime()?, inputs)?);
        };
        let mut reusable = reusable.lock().expect("Wasm instance lock");
        let mut runtime = match reusable.take() {
            Some(runtime) => runtime,
            None => self.new_runtime()?,
        };
        let result = self.run_frame(&mut runtime, inputs)?;
        if !runtime.store.data().frame.should_recycle() {
            *reusable = Some(runtime);
        }
        Ok(result)
    }
}

fn native_device_address(device: &wgpu::Device) -> Option<usize> {
    fn address<A: wgpu::hal::Api>(device: &wgpu::Device) -> Option<usize> {
        // SAFETY: only use the address while the public guard is held and never
        // dereference it later. The operator's cloned Device keeps it alive.
        unsafe { device.as_hal::<A>() }.map(|guard| std::ptr::from_ref(&*guard).addr())
    }

    #[cfg(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd"
    ))]
    if let Some(address) = address::<wgpu::hal::api::Vulkan>(device) {
        return Some(address);
    }
    #[cfg(target_vendor = "apple")]
    if let Some(address) = address::<wgpu::hal::api::Metal>(device) {
        return Some(address);
    }
    #[cfg(windows)]
    if let Some(address) = address::<wgpu::hal::api::Dx12>(device) {
        return Some(address);
    }
    #[cfg(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd"
    ))]
    if let Some(address) = address::<wgpu::hal::api::Gles>(device) {
        return Some(address);
    }
    address::<wgpu::hal::api::Noop>(device)
}
