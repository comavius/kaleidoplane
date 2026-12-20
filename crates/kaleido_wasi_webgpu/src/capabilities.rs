use wasmtime::{Result, component::Resource};

use crate::{Context, webgpu::*};

pub struct Features(pub wgpu::Features);
pub struct Limits(pub wgpu::Limits);

macro_rules! features {
    ($($variant:ident, $name:literal => $value:expr),+ $(,)?) => {
        pub(crate) fn feature_flag(value: GpuFeatureName) -> Option<wgpu::Features> {
            match value {
                $(GpuFeatureName::$variant => $value,)+
            }
        }

        impl HostGpuSupportedFeatures for Context<'_> {
            fn has(&mut self, handle: Resource<Features>, name: String) -> Result<bool> {
                let flag = match name.as_str() {
                    $($name => $value,)+
                    _ => None,
                };
                Ok(flag.is_some_and(|f| self.table.get(&handle).is_ok_and(|features| features.0.contains(f))))
            }

            fn drop(&mut self, handle: Resource<Features>) -> Result<()> {
                self.table.delete(handle)?;
                Ok(())
            }
        }
    }
}

features! {
    CoreFeaturesAndLimits, "core-features-and-limits" => Some(wgpu::Features::empty()),
    DepthClipControl, "depth-clip-control" => Some(wgpu::Features::DEPTH_CLIP_CONTROL),
    Depth32floatStencil8, "depth32float-stencil8" => Some(wgpu::Features::DEPTH32FLOAT_STENCIL8),
    TextureCompressionBc, "texture-compression-bc" => Some(wgpu::Features::TEXTURE_COMPRESSION_BC),
    TextureCompressionBcSliced3d, "texture-compression-bc-sliced3d" => Some(wgpu::Features::TEXTURE_COMPRESSION_BC_SLICED_3D),
    TextureCompressionEtc2, "texture-compression-etc2" => Some(wgpu::Features::TEXTURE_COMPRESSION_ETC2),
    TextureCompressionAstc, "texture-compression-astc" => Some(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
    TextureCompressionAstcSliced3d, "texture-compression-astc-sliced3d" => Some(wgpu::Features::TEXTURE_COMPRESSION_ASTC_SLICED_3D),
    TimestampQuery, "timestamp-query" => Some(wgpu::Features::TIMESTAMP_QUERY),
    IndirectFirstInstance, "indirect-first-instance" => Some(wgpu::Features::INDIRECT_FIRST_INSTANCE),
    ShaderF16, "shader-f16" => Some(wgpu::Features::SHADER_F16),
    Rg11b10ufloatRenderable, "rg11b10ufloat-renderable" => Some(wgpu::Features::RG11B10UFLOAT_RENDERABLE),
    Bgra8unormStorage, "bgra8unorm-storage" => Some(wgpu::Features::BGRA8UNORM_STORAGE),
    Float32Filterable, "float32-filterable" => Some(wgpu::Features::FLOAT32_FILTERABLE),
    Float32Blendable, "float32-blendable" => Some(wgpu::Features::FLOAT32_BLENDABLE),
    ClipDistances, "clip-distances" => Some(wgpu::Features::CLIP_DISTANCES),
    DualSourceBlending, "dual-source-blending" => Some(wgpu::Features::DUAL_SOURCE_BLENDING),
    Subgroups, "subgroups" => Some(wgpu::Features::SUBGROUP),
    TextureFormatsTier1, "texture-formats-tier1" => None,
    TextureFormatsTier2, "texture-formats-tier2" => None,
    PrimitiveIndex, "primitive-index" => Some(wgpu::Features::PRIMITIVE_INDEX),
    TextureComponentSwizzle, "texture-component-swizzle" => None,
}

macro_rules! limits {
    ($($method:ident : $ty:ty => $field:ident, $name:literal;)+) => {
        impl HostGpuSupportedLimits for Context<'_> {
            $(fn $method(&mut self, handle: Resource<Limits>) -> Result<$ty> {
                Ok(self.table.get(&handle)?.0.$field)
            })+

            fn drop(&mut self, handle: Resource<Limits>) -> Result<()> {
                self.table.delete(handle)?;
                Ok(())
            }
        }

        pub(crate) fn parse_limit(record: &mut wgpu::Limits, name: &str, value: u64) -> std::result::Result<(), RequestDeviceError> {
            let key = name.replace('-', "").to_ascii_lowercase();
            if key.ends_with("offsetalignment") && !value.is_power_of_two() {
                return Err(limit_error(name));
            }
            match key.as_str() {
                $($name => {
                    let requested = <$ty>::try_from(value).map_err(|_| limit_error(name))?;
                    if $name.ends_with("offsetalignment") {
                        record.$field = record.$field.min(requested);
                    } else {
                        record.$field = record.$field.max(requested);
                    }
                },)+
                _ => return Err(limit_error(name)),
            }
            Ok(())
        }
    }
}

fn limit_error(name: &str) -> RequestDeviceError {
    RequestDeviceError {
        kind: RequestDeviceErrorKind::OperationError,
        message: format!("invalid GPU limit {name}"),
    }
}

limits! {
    max_texture_dimension1_d: u32 => max_texture_dimension_1d, "maxtexturedimension1d";
    max_texture_dimension2_d: u32 => max_texture_dimension_2d, "maxtexturedimension2d";
    max_texture_dimension3_d: u32 => max_texture_dimension_3d, "maxtexturedimension3d";
    max_texture_array_layers: u32 => max_texture_array_layers, "maxtexturearraylayers";
    max_bind_groups: u32 => max_bind_groups, "maxbindgroups";
    max_bind_groups_plus_vertex_buffers: u32 => max_bind_groups_plus_vertex_buffers, "maxbindgroupsplusvertexbuffers";
    max_immediate_size: u32 => max_immediate_size, "maximmediatesize";
    max_bindings_per_bind_group: u32 => max_bindings_per_bind_group, "maxbindingsperbindgroup";
    max_dynamic_uniform_buffers_per_pipeline_layout: u32 => max_dynamic_uniform_buffers_per_pipeline_layout, "maxdynamicuniformbuffersperpipelinelayout";
    max_dynamic_storage_buffers_per_pipeline_layout: u32 => max_dynamic_storage_buffers_per_pipeline_layout, "maxdynamicstoragebuffersperpipelinelayout";
    max_sampled_textures_per_shader_stage: u32 => max_sampled_textures_per_shader_stage, "maxsampledtexturespershaderstage";
    max_samplers_per_shader_stage: u32 => max_samplers_per_shader_stage, "maxsamplerspershaderstage";
    max_storage_buffers_per_shader_stage: u32 => max_storage_buffers_per_shader_stage, "maxstoragebufferspershaderstage";
    max_storage_buffers_in_vertex_stage: u32 => max_storage_buffers_per_shader_stage, "maxstoragebuffersinvertexstage";
    max_storage_buffers_in_fragment_stage: u32 => max_storage_buffers_per_shader_stage, "maxstoragebuffersinfragmentstage";
    max_storage_textures_per_shader_stage: u32 => max_storage_textures_per_shader_stage, "maxstoragetexturespershaderstage";
    max_storage_textures_in_vertex_stage: u32 => max_storage_textures_per_shader_stage, "maxstoragetexturesinvertexstage";
    max_storage_textures_in_fragment_stage: u32 => max_storage_textures_per_shader_stage, "maxstoragetexturesinfragmentstage";
    max_uniform_buffers_per_shader_stage: u32 => max_uniform_buffers_per_shader_stage, "maxuniformbufferspershaderstage";
    max_uniform_buffer_binding_size: u64 => max_uniform_buffer_binding_size, "maxuniformbufferbindingsize";
    max_storage_buffer_binding_size: u64 => max_storage_buffer_binding_size, "maxstoragebufferbindingsize";
    min_uniform_buffer_offset_alignment: u32 => min_uniform_buffer_offset_alignment, "minuniformbufferoffsetalignment";
    min_storage_buffer_offset_alignment: u32 => min_storage_buffer_offset_alignment, "minstoragebufferoffsetalignment";
    max_vertex_buffers: u32 => max_vertex_buffers, "maxvertexbuffers";
    max_buffer_size: u64 => max_buffer_size, "maxbuffersize";
    max_vertex_attributes: u32 => max_vertex_attributes, "maxvertexattributes";
    max_vertex_buffer_array_stride: u32 => max_vertex_buffer_array_stride, "maxvertexbufferarraystride";
    max_inter_stage_shader_variables: u32 => max_inter_stage_shader_variables, "maxinterstageshadervariables";
    max_color_attachments: u32 => max_color_attachments, "maxcolorattachments";
    max_color_attachment_bytes_per_sample: u32 => max_color_attachment_bytes_per_sample, "maxcolorattachmentbytespersample";
    max_compute_workgroup_storage_size: u32 => max_compute_workgroup_storage_size, "maxcomputeworkgroupstoragesize";
    max_compute_invocations_per_workgroup: u32 => max_compute_invocations_per_workgroup, "maxcomputeinvocationsperworkgroup";
    max_compute_workgroup_size_x: u32 => max_compute_workgroup_size_x, "maxcomputeworkgroupsizex";
    max_compute_workgroup_size_y: u32 => max_compute_workgroup_size_y, "maxcomputeworkgroupsizey";
    max_compute_workgroup_size_z: u32 => max_compute_workgroup_size_z, "maxcomputeworkgroupsizez";
    max_compute_workgroups_per_dimension: u32 => max_compute_workgroups_per_dimension, "maxcomputeworkgroupsperdimension";
}
