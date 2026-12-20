use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use futures::{
    FutureExt,
    channel::{mpsc, oneshot},
};
use wasi_gfx_runtime_shared::{FuturePipeMap, StreamPipeMap};
use wasmtime::component::{Access, Accessor, FutureReader, Resource, StreamReader};
use wasmtime::{Result, ensure};

use crate::{
    AdapterInfo, BindGroup, BindGroupLayout, Buffer, BundleEncoder, ComputePipeline, Context,
    ContextView, Encoder, Features, GuestDevice, HasContext, Limits, PipelineLayout, QuerySet,
    Queue, RenderPipeline, Sampler, Shader, Texture, descriptors, webgpu::*,
};

#[derive(Clone, Debug)]
pub struct DeviceLoss {
    reason: GpuDeviceLostReason,
    message: String,
}

#[derive(Clone, Debug)]
pub struct GpuError {
    kind: GpuErrorKind,
    message: String,
}

pub struct UncapturedError(GpuError);

#[derive(Debug, Default)]
pub(crate) struct Events(Mutex<EventState>);

#[derive(Debug, Default)]
struct EventState {
    lost: Option<DeviceLoss>,
    waiting_for_loss: Vec<oneshot::Sender<DeviceLoss>>,
    scopes: Vec<(GpuErrorFilter, Option<GpuError>)>,
    uncaptured: Vec<mpsc::UnboundedSender<GpuError>>,
}

impl Events {
    pub(crate) fn destroy(&self) {
        self.lose(DeviceLoss {
            reason: GpuDeviceLostReason::Destroyed,
            message: "logical device destroyed".into(),
        });
    }

    fn lose(&self, loss: DeviceLoss) {
        let mut state = self.0.lock().expect("device events");
        let loss = state.lost.get_or_insert(loss).clone();
        for sender in state.waiting_for_loss.drain(..) {
            let _ = sender.send(loss.clone());
        }
    }

    fn loss(&self) -> oneshot::Receiver<DeviceLoss> {
        let (sender, receiver) = oneshot::channel();
        let mut state = self.0.lock().expect("device events");
        if let Some(loss) = &state.lost {
            let _ = sender.send(loss.clone());
        } else {
            state
                .waiting_for_loss
                .retain(|sender| !sender.is_canceled());
            state.waiting_for_loss.push(sender);
        }
        receiver
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<GpuError> {
        let (sender, receiver) = mpsc::unbounded();
        let mut state = self.0.lock().expect("device events");
        state.uncaptured.retain(|s| !s.is_closed());
        state.uncaptured.push(sender);
        receiver
    }

    fn report(&self, error: GpuError) {
        let filter = match error.kind {
            GpuErrorKind::ValidationError => GpuErrorFilter::Validation,
            GpuErrorKind::OutOfMemoryError => GpuErrorFilter::OutOfMemory,
            GpuErrorKind::InternalError => GpuErrorFilter::Internal,
        };
        let mut state = self.0.lock().expect("device events");
        if let Some((_, captured)) = state
            .scopes
            .iter_mut()
            .rev()
            .find(|(candidate, _)| *candidate == filter)
        {
            captured.get_or_insert(error);
            return;
        }
        state
            .uncaptured
            .retain(|sender| sender.unbounded_send(error.clone()).is_ok());
    }
}

/// Shares the native loss callback among all operators using a renderer device.
#[derive(Default)]
pub struct DeviceMonitor(Mutex<NativeLoss>);

#[derive(Default)]
struct NativeLoss {
    loss: Option<DeviceLoss>,
    guests: Vec<Weak<Events>>,
}

impl DeviceMonitor {
    pub fn shared(device: &wgpu::Device, identity: usize) -> Arc<Self> {
        static MONITORS: OnceLock<Mutex<HashMap<usize, Weak<DeviceMonitor>>>> = OnceLock::new();
        let mut monitors = MONITORS
            .get_or_init(Default::default)
            .lock()
            .expect("device monitors");
        if let Some(monitor) = monitors.get(&identity).and_then(Weak::upgrade) {
            return monitor;
        }
        monitors.retain(|_, monitor| monitor.strong_count() != 0);
        let monitor = Arc::new(Self::default());
        let weak = Arc::downgrade(&monitor);
        device.set_device_lost_callback(move |reason, message| {
            if let Some(monitor) = weak.upgrade() {
                let loss = DeviceLoss {
                    reason: match reason {
                        wgpu::DeviceLostReason::Destroyed => GpuDeviceLostReason::Destroyed,
                        _ => GpuDeviceLostReason::Unknown,
                    },
                    message,
                };
                let mut state = monitor.0.lock().expect("native device loss");
                for guest in state.guests.drain(..).filter_map(|guest| guest.upgrade()) {
                    guest.lose(loss.clone());
                }
                state.loss = Some(loss);
            }
        });
        monitors.insert(identity, Arc::downgrade(&monitor));
        monitor
    }

    pub(crate) fn register(&self, events: &Arc<Events>) {
        let mut state = self.0.lock().expect("native device loss");
        if let Some(loss) = &state.loss {
            events.lose(loss.clone());
        } else {
            state.guests.retain(|guest| guest.strong_count() != 0);
            state.guests.push(Arc::downgrade(events));
        }
    }
}

fn native_scopes(device: &wgpu::Device) -> [wgpu::ErrorScopeGuard; 3] {
    [
        device.push_error_scope(wgpu::ErrorFilter::Internal),
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
        device.push_error_scope(wgpu::ErrorFilter::Validation),
    ]
}

fn pop_scopes(scopes: [wgpu::ErrorScopeGuard; 3]) -> Vec<GpuError> {
    let [internal, memory, validation] = scopes;
    [validation.pop(), memory.pop(), internal.pop()]
        .into_iter()
        .filter_map(|scope| {
            scope.now_or_never().flatten().map(|error| {
                let kind = match error {
                    wgpu::Error::Validation { .. } => GpuErrorKind::ValidationError,
                    wgpu::Error::OutOfMemory { .. } => GpuErrorKind::OutOfMemoryError,
                    wgpu::Error::Internal { .. } => GpuErrorKind::InternalError,
                };
                GpuError {
                    kind,
                    message: error.to_string(),
                }
            })
        })
        .collect()
}

fn create<T: Send + 'static>(
    context: &mut Context<'_>,
    handle: Resource<GuestDevice>,
    operation: impl FnOnce(&Context<'_>, crate::LogicalDevice) -> Result<T>,
) -> Result<Resource<T>> {
    let state = context.table.get(&handle)?;
    ensure!(!state.device.is_destroyed(), "device is destroyed");
    let logical = state.device.clone();
    let events = state.events.clone();
    let scopes = native_scopes(context.device);
    let value = operation(context, logical);
    for error in pop_scopes(scopes) {
        events.report(error);
    }
    Ok(context.table.push(value?)?)
}

impl HostGpuDevice for Context<'_> {
    fn features(&mut self, device: Resource<GuestDevice>) -> Result<Resource<Features>> {
        let features = self.table.get(&device)?.device.features();
        Ok(self.table.push(Features(features))?)
    }

    fn limits(&mut self, device: Resource<GuestDevice>) -> Result<Resource<Limits>> {
        let limits = self.table.get(&device)?.device.limits().clone();
        Ok(self.table.push(Limits(limits))?)
    }

    fn adapter_info(&mut self, device: Resource<GuestDevice>) -> Result<Resource<AdapterInfo>> {
        self.table.get(&device)?;
        Ok(self.table.push(AdapterInfo(self.device.adapter_info()))?)
    }

    fn queue(&mut self, device: Resource<GuestDevice>) -> Result<Resource<Queue>> {
        let state = self.table.get(&device)?;
        Ok(self
            .table
            .push(Queue::new(state.device.clone(), state.queue_label.clone()))?)
    }

    fn destroy(&mut self, device: Resource<GuestDevice>) -> Result<()> {
        let state = self.table.get(&device)?;
        state.device.destroy();
        state.events.destroy();
        Ok(())
    }

    fn create_buffer(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuBufferDescriptor,
    ) -> Result<Resource<Buffer>> {
        self.frame.charge_resource(desc.size)?;
        create(self, device, |context, logical| {
            Buffer::new(context.device, logical, desc)
        })
    }

    fn create_texture(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuTextureDescriptor,
    ) -> Result<Resource<Texture>> {
        self.frame
            .charge_resource(crate::texture::allocation_size(&desc))?;
        create(self, device, |context, logical| {
            Texture::new(context.device, logical, desc)
        })
    }

    fn create_sampler(
        &mut self,
        device: Resource<GuestDevice>,
        desc: Option<GpuSamplerDescriptor>,
    ) -> Result<Resource<Sampler>> {
        create(self, device, |context, logical| {
            Ok(descriptors::sampler(context.device, logical, desc))
        })
    }

    fn create_bind_group_layout(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuBindGroupLayoutDescriptor,
    ) -> Result<Resource<BindGroupLayout>> {
        create(self, device, |context, logical| {
            descriptors::bind_group_layout(context.device, logical, desc)
        })
    }

    fn create_pipeline_layout(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuPipelineLayoutDescriptor,
    ) -> Result<Resource<PipelineLayout>> {
        create(self, device, |context, logical| {
            descriptors::pipeline_layout(context.device, logical, context.table, desc)
        })
    }

    fn create_bind_group(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuBindGroupDescriptor,
    ) -> Result<Resource<BindGroup>> {
        create(self, device, |context, logical| {
            descriptors::bind_group(context.device, logical, context.table, desc)
        })
    }

    fn create_shader_module(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuShaderModuleDescriptor,
    ) -> Result<Resource<Shader>> {
        let events = self.table.get(&device)?.events.clone();
        let shader = create(self, device, |context, logical| {
            Ok(Shader::new(context.device, logical, desc))
        })?;
        if let Some(error) = self.table.get(&shader)?.validation_error() {
            events.report(GpuError {
                kind: GpuErrorKind::ValidationError,
                message: error.into(),
            });
        }
        Ok(shader)
    }

    fn create_compute_pipeline(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuComputePipelineDescriptor,
    ) -> Result<Resource<ComputePipeline>> {
        create(self, device, |context, logical| {
            descriptors::compute_pipeline(context.device, logical, context.table, desc)
        })
    }

    fn create_render_pipeline(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuRenderPipelineDescriptor,
    ) -> Result<Resource<RenderPipeline>> {
        create(self, device, |context, logical| {
            descriptors::render_pipeline(context.device, logical, context.table, desc)
        })
    }

    fn create_command_encoder(
        &mut self,
        device: Resource<GuestDevice>,
        desc: Option<GpuCommandEncoderDescriptor>,
    ) -> Result<Resource<Encoder>> {
        create(self, device, |context, logical| {
            Encoder::new(
                context.device,
                logical,
                desc.and_then(|d| d.label).unwrap_or_default(),
            )
        })
    }

    fn create_render_bundle_encoder(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuRenderBundleEncoderDescriptor,
    ) -> Result<Resource<BundleEncoder>> {
        create(self, device, |_, logical| BundleEncoder::new(logical, desc))
    }

    fn create_query_set(
        &mut self,
        device: Resource<GuestDevice>,
        desc: GpuQuerySetDescriptor,
    ) -> Result<std::result::Result<Resource<QuerySet>, CreateQuerySetError>> {
        Ok(create(self, device, |context, logical| {
            QuerySet::new(context.device, logical, desc)
        })
        .map_err(|error| CreateQuerySetError {
            kind: CreateQuerySetErrorKind::TypeError,
            message: error.to_string(),
        }))
    }

    fn label(&mut self, device: Resource<GuestDevice>) -> Result<String> {
        Ok(self.table.get(&device)?.label.clone())
    }

    fn set_label(&mut self, device: Resource<GuestDevice>, label: String) -> Result<()> {
        self.table.get_mut(&device)?.label = label;
        Ok(())
    }

    fn push_error_scope(
        &mut self,
        device: Resource<GuestDevice>,
        filter: GpuErrorFilter,
    ) -> Result<()> {
        self.table
            .get(&device)?
            .events
            .0
            .lock()
            .expect("device events")
            .scopes
            .push((filter, None));
        Ok(())
    }

    fn drop(&mut self, device: Resource<GuestDevice>) -> Result<()> {
        self.table.delete(device)?;
        Ok(())
    }
}

fn full_pipeline<T: Send + 'static>(
    context: &mut Context<'_>,
    handle: Resource<GuestDevice>,
    operation: impl FnOnce(&Context<'_>, crate::LogicalDevice) -> Result<T>,
) -> Result<std::result::Result<Resource<T>, CreatePipelineError>> {
    let device = context.table.get(&handle)?.device.clone();
    let scopes = native_scopes(context.device);
    let result = operation(context, device);
    let errors = pop_scopes(scopes);
    if let Some(error) = errors.into_iter().next() {
        let reason = match error.kind {
            GpuErrorKind::ValidationError => GpuPipelineErrorReason::Validation,
            _ => GpuPipelineErrorReason::Internal,
        };
        return Ok(Err(CreatePipelineError {
            kind: CreatePipelineErrorKind::GpuPipelineError(reason),
            message: error.message,
        }));
    }
    Ok(match result {
        Ok(value) => Ok(context.table.push(value)?),
        Err(error) => Err(CreatePipelineError {
            kind: CreatePipelineErrorKind::GpuPipelineError(GpuPipelineErrorReason::Validation),
            message: error.to_string(),
        }),
    })
}

impl<T: ContextView> HostGpuDeviceWithStore<T> for HasContext {
    async fn create_compute_pipeline_async(
        accessor: &Accessor<T, Self>,
        device: Resource<GuestDevice>,
        desc: GpuComputePipelineDescriptor,
    ) -> Result<std::result::Result<Resource<ComputePipeline>, CreatePipelineError>> {
        accessor.with(|mut access| {
            full_pipeline(&mut access.get(), device, |context, logical| {
                descriptors::compute_pipeline(context.device, logical, context.table, desc)
            })
        })
    }

    async fn create_render_pipeline_async(
        accessor: &Accessor<T, Self>,
        device: Resource<GuestDevice>,
        desc: GpuRenderPipelineDescriptor,
    ) -> Result<std::result::Result<Resource<RenderPipeline>, CreatePipelineError>> {
        accessor.with(|mut access| {
            full_pipeline(&mut access.get(), device, |context, logical| {
                descriptors::render_pipeline(context.device, logical, context.table, desc)
            })
        })
    }

    async fn pop_error_scope(
        accessor: &Accessor<T, Self>,
        device: Resource<GuestDevice>,
    ) -> Result<std::result::Result<Option<Resource<GpuError>>, PopErrorScopeError>> {
        accessor.with(|mut access| {
            let context = access.get();
            let scope = context
                .table
                .get(&device)?
                .events
                .0
                .lock()
                .expect("device events")
                .scopes
                .pop();
            match scope {
                Some((_, error)) => Ok(Ok(error
                    .map(|error| context.table.push(error))
                    .transpose()?)),
                None => Ok(Err(PopErrorScopeError {
                    kind: PopErrorScopeErrorKind::OperationError,
                    message: "device has no error scope".into(),
                })),
            }
        })
    }

    fn lost(
        mut access: Access<T, Self>,
        device: Resource<GuestDevice>,
    ) -> Result<FutureReader<Resource<DeviceLoss>>> {
        let waiting = access.get().table.get(&device)?.events.loss();
        FutureReader::new(
            access,
            FuturePipeMap(
                Box::pin(async move {
                    waiting.await.unwrap_or(DeviceLoss {
                        reason: GpuDeviceLostReason::Unknown,
                        message: "device was dropped".into(),
                    })
                }),
                Some(|state: &mut T, loss| Ok(state.webgpu_context().table.push(loss)?)),
            ),
        )
    }

    fn on_uncaptured_error(
        mut access: Access<T, Self>,
        device: Resource<GuestDevice>,
    ) -> Result<StreamReader<Resource<GpuError>>> {
        let receiver = access.get().table.get(&device)?.events.subscribe();
        StreamReader::new(
            access,
            StreamPipeMap(receiver, |state: &mut T, error| {
                Ok(state.webgpu_context().table.push(error)?)
            }),
        )
    }
}

impl HostGpuDeviceLostInfo for Context<'_> {
    fn reason(&mut self, handle: Resource<DeviceLoss>) -> Result<GpuDeviceLostReason> {
        Ok(self.table.get(&handle)?.reason)
    }
    fn message(&mut self, handle: Resource<DeviceLoss>) -> Result<String> {
        Ok(self.table.get(&handle)?.message.clone())
    }
    fn drop(&mut self, handle: Resource<DeviceLoss>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}

impl HostGpuError for Context<'_> {
    fn kind(&mut self, handle: Resource<GpuError>) -> Result<GpuErrorKind> {
        Ok(self.table.get(&handle)?.kind)
    }
    fn message(&mut self, handle: Resource<GpuError>) -> Result<String> {
        Ok(self.table.get(&handle)?.message.clone())
    }
    fn drop(&mut self, handle: Resource<GpuError>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}

impl HostGpuUncapturedErrorEvent for Context<'_> {
    fn error(&mut self, handle: Resource<UncapturedError>) -> Result<Resource<GpuError>> {
        let error = self.table.get(&handle)?.0.clone();
        Ok(self.table.push(error)?)
    }
    fn drop(&mut self, handle: Resource<UncapturedError>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}
