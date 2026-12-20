use std::num::NonZeroU64;

use wasmtime::component::{Resource, ResourceTable};
use wasmtime::{Result, ensure, format_err};

use crate::{
    BindGroup, BindGroupLayout, ComputePipeline, LogicalDevice, PipelineLayout, RenderPipeline,
    Sampler, convert, encoder, texture, texture_format, webgpu::*,
};

pub(crate) fn sampler(
    device: &wgpu::Device,
    logical: LogicalDevice,
    descriptor: Option<GpuSamplerDescriptor>,
) -> Sampler {
    let mut native = wgpu::SamplerDescriptor::default();
    let mut label = String::new();
    if let Some(desc) = descriptor {
        label = desc.label.unwrap_or_default();
        native.label = Some(&label);
        native.address_mode_u = desc
            .address_mode_u
            .map(convert::address_mode)
            .unwrap_or_default();
        native.address_mode_v = desc
            .address_mode_v
            .map(convert::address_mode)
            .unwrap_or_default();
        native.address_mode_w = desc
            .address_mode_w
            .map(convert::address_mode)
            .unwrap_or_default();
        native.mag_filter = desc
            .mag_filter
            .map(convert::filter_mode)
            .unwrap_or_default();
        native.min_filter = desc
            .min_filter
            .map(convert::filter_mode)
            .unwrap_or_default();
        native.mipmap_filter = desc
            .mipmap_filter
            .map(convert::mipmap_filter_mode)
            .unwrap_or_default();
        native.lod_min_clamp = desc.lod_min_clamp.unwrap_or(native.lod_min_clamp);
        native.lod_max_clamp = desc.lod_max_clamp.unwrap_or(native.lod_max_clamp);
        native.compare = desc.compare.map(convert::compare_function);
        native.anisotropy_clamp = desc.max_anisotropy.unwrap_or(1);
    }
    Sampler::new(logical, device.create_sampler(&native), label)
}

pub(crate) fn bind_group_layout(
    device: &wgpu::Device,
    logical: LogicalDevice,
    descriptor: GpuBindGroupLayoutDescriptor,
) -> Result<BindGroupLayout> {
    ensure!(
        descriptor.entries.len() <= logical.limits().max_bindings_per_bind_group as usize,
        "bind group exceeds logical device limit"
    );
    let entries = descriptor
        .entries
        .into_iter()
        .map(layout_entry)
        .collect::<Result<Vec<_>>>()?;
    let label = descriptor.label.unwrap_or_default();
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(&label),
        entries: &entries,
    });
    Ok(BindGroupLayout::new(logical, layout, label))
}

fn layout_entry(entry: GpuBindGroupLayoutEntry) -> Result<wgpu::BindGroupLayoutEntry> {
    let entries = [
        entry.buffer.map(|buffer| wgpu::BindingType::Buffer {
            ty: match buffer.type_.unwrap_or(GpuBufferBindingType::Uniform) {
                GpuBufferBindingType::Uniform => wgpu::BufferBindingType::Uniform,
                GpuBufferBindingType::Storage => {
                    wgpu::BufferBindingType::Storage { read_only: false }
                }
                GpuBufferBindingType::ReadOnlyStorage => {
                    wgpu::BufferBindingType::Storage { read_only: true }
                }
            },
            has_dynamic_offset: buffer.has_dynamic_offset.unwrap_or_default(),
            min_binding_size: buffer.min_binding_size.and_then(NonZeroU64::new),
        }),
        entry.sampler.map(|sampler| {
            wgpu::BindingType::Sampler(
                sampler
                    .type_
                    .map(convert::sampler_binding_type)
                    .unwrap_or(wgpu::SamplerBindingType::Filtering),
            )
        }),
        entry.texture.map(|texture| wgpu::BindingType::Texture {
            sample_type: match texture.sample_type.unwrap_or(GpuTextureSampleType::Float) {
                GpuTextureSampleType::Float => wgpu::TextureSampleType::Float { filterable: true },
                GpuTextureSampleType::UnfilterableFloat => {
                    wgpu::TextureSampleType::Float { filterable: false }
                }
                GpuTextureSampleType::Depth => wgpu::TextureSampleType::Depth,
                GpuTextureSampleType::Sint => wgpu::TextureSampleType::Sint,
                GpuTextureSampleType::Uint => wgpu::TextureSampleType::Uint,
            },
            view_dimension: texture
                .view_dimension
                .map(texture::view_dimension)
                .unwrap_or(wgpu::TextureViewDimension::D2),
            multisampled: texture.multisampled.unwrap_or_default(),
        }),
        entry
            .storage_texture
            .map(|texture| wgpu::BindingType::StorageTexture {
                access: texture
                    .access
                    .map(convert::storage_texture_access)
                    .unwrap_or(wgpu::StorageTextureAccess::WriteOnly),
                format: texture_format::to_native(texture.format),
                view_dimension: texture
                    .view_dimension
                    .map(texture::view_dimension)
                    .unwrap_or(wgpu::TextureViewDimension::D2),
            }),
    ];
    let mut entries = entries.into_iter().flatten();
    let ty = entries
        .next()
        .ok_or_else(|| format_err!("bind group layout entry has no resource type"))?;
    ensure!(
        entries.next().is_none(),
        "bind group layout entry has multiple resource types"
    );
    let visibility = entry.visibility;
    let mut stages = wgpu::ShaderStages::empty();
    stages.set(
        wgpu::ShaderStages::VERTEX,
        visibility.contains(GpuShaderStage::VERTEX),
    );
    stages.set(
        wgpu::ShaderStages::FRAGMENT,
        visibility.contains(GpuShaderStage::FRAGMENT),
    );
    stages.set(
        wgpu::ShaderStages::COMPUTE,
        visibility.contains(GpuShaderStage::COMPUTE),
    );
    Ok(wgpu::BindGroupLayoutEntry {
        binding: entry.binding,
        visibility: stages,
        ty,
        count: None,
    })
}

pub(crate) fn pipeline_layout(
    device: &wgpu::Device,
    logical: LogicalDevice,
    table: &ResourceTable,
    descriptor: GpuPipelineLayoutDescriptor,
) -> Result<PipelineLayout> {
    let immediate_size = descriptor.immediate_size.unwrap_or_default();
    ensure!(
        immediate_size <= logical.limits().max_immediate_size,
        "pipeline immediate data exceeds logical device limit"
    );
    ensure!(
        descriptor.bind_group_layouts.len() <= logical.limits().max_bind_groups as usize,
        "pipeline has too many bind groups"
    );
    let layouts = descriptor
        .bind_group_layouts
        .iter()
        .map(|layout| {
            layout
                .as_ref()
                .map(|handle| table.get(handle)?.native(&logical))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    let label = descriptor.label.unwrap_or_default();
    let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(&label),
        bind_group_layouts: &layouts,
        immediate_size,
    });
    Ok(PipelineLayout::new(logical, pipeline, label))
}

pub(crate) fn bind_group(
    device: &wgpu::Device,
    logical: LogicalDevice,
    table: &ResourceTable,
    descriptor: GpuBindGroupDescriptor,
) -> Result<BindGroup> {
    let label = descriptor.label.unwrap_or_default();
    let layout = table.get(&descriptor.layout)?.native(&logical)?;
    let owned_views = descriptor
        .entries
        .iter()
        .map(|entry| -> Result<_> {
            if let GpuBindingResource::GpuTexture(texture) = &entry.resource {
                return Ok(Some(
                    table
                        .get(texture)?
                        .native(&logical)?
                        .create_view(&Default::default()),
                ));
            }
            Ok(None)
        })
        .collect::<Result<Vec<_>>>()?;
    let entries = descriptor
        .entries
        .iter()
        .zip(&owned_views)
        .map(|(entry, view)| -> Result<_> {
            let resource = match &entry.resource {
                GpuBindingResource::GpuBuffer(buffer) => {
                    table.get(buffer)?.native(&logical)?.as_entire_binding()
                }
                GpuBindingResource::GpuBufferBinding(binding) => {
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: table.get(&binding.buffer)?.native(&logical)?,
                        offset: binding.offset.unwrap_or_default(),
                        size: binding.size.and_then(NonZeroU64::new),
                    })
                }
                GpuBindingResource::GpuSampler(sampler) => {
                    wgpu::BindingResource::Sampler(table.get(sampler)?.native(&logical)?)
                }
                GpuBindingResource::GpuTexture(_) => {
                    wgpu::BindingResource::TextureView(view.as_ref().expect("created binding view"))
                }
                GpuBindingResource::GpuTextureView(view) => {
                    wgpu::BindingResource::TextureView(table.get(view)?.native(&logical)?)
                }
            };
            Ok(wgpu::BindGroupEntry {
                binding: entry.binding,
                resource,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let native = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(&label),
        layout,
        entries: &entries,
    });
    Ok(BindGroup::new(logical, native, label))
}

fn layout<'a>(
    table: &'a ResourceTable,
    device: &LogicalDevice,
    layout: &GpuLayoutMode,
) -> Result<Option<&'a wgpu::PipelineLayout>> {
    match layout {
        GpuLayoutMode::Specific(handle) => Ok(Some(table.get(handle)?.native(device)?)),
        GpuLayoutMode::Auto => Ok(None),
    }
}

fn constants<'a>(
    table: &'a ResourceTable,
    constants: Option<&Resource<crate::PipelineConstants>>,
) -> Result<Vec<(&'a str, f64)>> {
    Ok(match constants {
        Some(handle) => table
            .get(handle)?
            .0
            .iter()
            .map(|(key, value)| (key.as_str(), *value))
            .collect(),
        None => Vec::new(),
    })
}

pub(crate) fn compute_pipeline(
    device: &wgpu::Device,
    logical: LogicalDevice,
    table: &ResourceTable,
    desc: GpuComputePipelineDescriptor,
) -> Result<ComputePipeline> {
    let label = desc.label.unwrap_or_default();
    let constants = constants(table, desc.compute.constants.as_ref())?;
    let native = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(&label),
        layout: layout(table, &logical, &desc.layout)?,
        module: table.get(&desc.compute.module)?.native(&logical)?,
        entry_point: desc.compute.entry_point.as_deref(),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants: &constants,
            ..Default::default()
        },
        cache: None,
    });
    Ok(ComputePipeline::new(logical, native, label))
}

pub(crate) fn render_pipeline(
    device: &wgpu::Device,
    logical: LogicalDevice,
    table: &ResourceTable,
    desc: GpuRenderPipelineDescriptor,
) -> Result<RenderPipeline> {
    let label = desc.label.unwrap_or_default();
    let buffer_layouts = desc.vertex.buffers.unwrap_or_default();
    ensure!(
        buffer_layouts.len() <= logical.limits().max_vertex_buffers as usize,
        "too many vertex buffers"
    );
    let attributes: Vec<Vec<_>> = buffer_layouts
        .iter()
        .map(|buffer| {
            buffer.as_ref().map_or_else(Vec::new, |b| {
                b.attributes
                    .iter()
                    .map(|attribute| wgpu::VertexAttribute {
                        format: convert::vertex_format(attribute.format),
                        offset: attribute.offset,
                        shader_location: attribute.shader_location,
                    })
                    .collect()
            })
        })
        .collect();
    let buffers: Vec<_> = buffer_layouts
        .iter()
        .zip(&attributes)
        .map(|(buffer, attributes)| {
            buffer.as_ref().map(|buffer| wgpu::VertexBufferLayout {
                array_stride: buffer.array_stride,
                step_mode: buffer
                    .step_mode
                    .map(convert::vertex_step_mode)
                    .unwrap_or_default(),
                attributes,
            })
        })
        .collect();
    ensure!(
        attributes.iter().map(Vec::len).sum::<usize>()
            <= logical.limits().max_vertex_attributes as usize,
        "too many vertex attributes"
    );
    let vertex_constants = constants(table, desc.vertex.constants.as_ref())?;
    let vertex = wgpu::VertexState {
        module: table.get(&desc.vertex.module)?.native(&logical)?,
        entry_point: desc.vertex.entry_point.as_deref(),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants: &vertex_constants,
            ..Default::default()
        },
        buffers: &buffers,
    };
    let targets = desc.fragment.as_ref().map_or_else(Vec::new, |fragment| {
        fragment
            .targets
            .iter()
            .map(|target| {
                target.as_ref().map(|target| wgpu::ColorTargetState {
                    format: texture_format::to_native(target.format),
                    blend: target.blend.as_ref().map(|blend| wgpu::BlendState {
                        color: blend_component(&blend.color),
                        alpha: blend_component(&blend.alpha),
                    }),
                    write_mask: target
                        .write_mask
                        .map_or(wgpu::ColorWrites::ALL, color_write_mask),
                })
            })
            .collect()
    });
    ensure!(
        targets.len() <= logical.limits().max_color_attachments as usize,
        "too many color attachments"
    );
    let fragment_constants = constants(
        table,
        desc.fragment.as_ref().and_then(|f| f.constants.as_ref()),
    )?;
    let fragment = desc
        .fragment
        .as_ref()
        .map(|fragment| -> Result<_> {
            Ok(wgpu::FragmentState {
                module: table.get(&fragment.module)?.native(&logical)?,
                entry_point: fragment.entry_point.as_deref(),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &fragment_constants,
                    ..Default::default()
                },
                targets: &targets,
            })
        })
        .transpose()?;
    let primitive = desc
        .primitive
        .map(|primitive| wgpu::PrimitiveState {
            topology: primitive
                .topology
                .map(convert::primitive_topology)
                .unwrap_or_default(),
            strip_index_format: primitive.strip_index_format.map(encoder::index_format),
            front_face: primitive
                .front_face
                .map(convert::front_face)
                .unwrap_or_default(),
            cull_mode: match primitive.cull_mode {
                Some(GpuCullMode::Front) => Some(wgpu::Face::Front),
                Some(GpuCullMode::Back) => Some(wgpu::Face::Back),
                _ => None,
            },
            unclipped_depth: primitive.unclipped_depth.unwrap_or_default(),
            ..Default::default()
        })
        .unwrap_or_default();
    ensure!(
        !primitive.unclipped_depth
            || logical
                .features()
                .contains(wgpu::Features::DEPTH_CLIP_CONTROL),
        "depth clip control is not enabled"
    );
    let native = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(&label),
        layout: layout(table, &logical, &desc.layout)?,
        vertex,
        fragment,
        primitive,
        depth_stencil: desc.depth_stencil.map(depth_stencil),
        multisample: desc
            .multisample
            .map(|sample| wgpu::MultisampleState {
                count: sample.count.unwrap_or(1),
                mask: u64::from(sample.mask.unwrap_or(u32::MAX)),
                alpha_to_coverage_enabled: sample.alpha_to_coverage_enabled.unwrap_or_default(),
            })
            .unwrap_or_default(),
        multiview_mask: None,
        cache: None,
    });
    Ok(RenderPipeline::new(logical, native, label))
}

fn color_write_mask(mask: GpuColorWrite) -> wgpu::ColorWrites {
    if mask.contains(GpuColorWrite::ALL) {
        return wgpu::ColorWrites::ALL;
    }
    let mut native = wgpu::ColorWrites::empty();
    native.set(wgpu::ColorWrites::RED, mask.contains(GpuColorWrite::RED));
    native.set(
        wgpu::ColorWrites::GREEN,
        mask.contains(GpuColorWrite::GREEN),
    );
    native.set(wgpu::ColorWrites::BLUE, mask.contains(GpuColorWrite::BLUE));
    native.set(
        wgpu::ColorWrites::ALPHA,
        mask.contains(GpuColorWrite::ALPHA),
    );
    native
}

fn blend_component(component: &GpuBlendComponent) -> wgpu::BlendComponent {
    wgpu::BlendComponent {
        src_factor: component
            .src_factor
            .map(convert::blend_factor)
            .unwrap_or(wgpu::BlendFactor::One),
        dst_factor: component
            .dst_factor
            .map(convert::blend_factor)
            .unwrap_or(wgpu::BlendFactor::Zero),
        operation: component
            .operation
            .map(convert::blend_operation)
            .unwrap_or_default(),
    }
}

fn depth_stencil(state: GpuDepthStencilState) -> wgpu::DepthStencilState {
    let format = texture_format::to_native(state.format);
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: state
            .depth_write_enabled
            .or_else(|| format.has_depth_aspect().then_some(false)),
        depth_compare: state
            .depth_compare
            .map(convert::compare_function)
            .or_else(|| {
                format
                    .has_depth_aspect()
                    .then_some(wgpu::CompareFunction::Always)
            }),
        stencil: wgpu::StencilState {
            front: state.stencil_front.map(stencil_face).unwrap_or_default(),
            back: state.stencil_back.map(stencil_face).unwrap_or_default(),
            read_mask: state.stencil_read_mask.unwrap_or(u32::MAX),
            write_mask: state.stencil_write_mask.unwrap_or(u32::MAX),
        },
        bias: wgpu::DepthBiasState {
            constant: state.depth_bias.unwrap_or_default(),
            slope_scale: state.depth_bias_slope_scale.unwrap_or_default(),
            clamp: state.depth_bias_clamp.unwrap_or_default(),
        },
    }
}

fn stencil_face(face: GpuStencilFaceState) -> wgpu::StencilFaceState {
    wgpu::StencilFaceState {
        compare: face
            .compare
            .map(convert::compare_function)
            .unwrap_or(wgpu::CompareFunction::Always),
        fail_op: face
            .fail_op
            .map(convert::stencil_operation)
            .unwrap_or_default(),
        depth_fail_op: face
            .depth_fail_op
            .map(convert::stencil_operation)
            .unwrap_or_default(),
        pass_op: face
            .pass_op
            .map(convert::stencil_operation)
            .unwrap_or_default(),
    }
}
