use wasmtime::component::Resource;
use wasmtime::{Result, ensure, format_err};

use crate::{Context, LogicalDevice, texture_format, webgpu::*};

pub struct Texture {
    device: Option<LogicalDevice>,
    native: wgpu::Texture,
    label: String,
    binding_dimension: Option<GpuTextureViewDimension>,
    borrowed: bool,
    destroyed: bool,
}

pub struct TextureView {
    device: Option<LogicalDevice>,
    native: wgpu::TextureView,
    label: String,
}

impl Texture {
    pub fn new(
        device: &wgpu::Device,
        logical_device: LogicalDevice,
        descriptor: GpuTextureDescriptor,
    ) -> Result<Self> {
        ensure!(!logical_device.is_destroyed(), "device is destroyed");
        let size = extent(descriptor.size);
        let dimension = descriptor.dimension.unwrap_or(GpuTextureDimension::D2);
        let limits = logical_device.limits();
        let within_limits = match dimension {
            GpuTextureDimension::D1 => size.width <= limits.max_texture_dimension_1d,
            GpuTextureDimension::D2 => {
                size.width.max(size.height) <= limits.max_texture_dimension_2d
                    && size.depth_or_array_layers <= limits.max_texture_array_layers
            }
            GpuTextureDimension::D3 => {
                size.width.max(size.height).max(size.depth_or_array_layers)
                    <= limits.max_texture_dimension_3d
            }
        };
        ensure!(within_limits, "texture exceeds logical GPU device limits");
        let views: Vec<_> = descriptor
            .view_formats
            .unwrap_or_default()
            .into_iter()
            .map(texture_format::to_native)
            .collect();
        let format = texture_format::to_native(descriptor.format);
        ensure!(
            std::iter::once(&format)
                .chain(&views)
                .all(|format| logical_device
                    .features()
                    .contains(format.required_features())),
            "texture format requires a feature that is not enabled on the logical device"
        );
        let label = descriptor.label.unwrap_or_default();
        let native = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&label),
            size,
            mip_level_count: descriptor.mip_level_count.unwrap_or(1),
            sample_count: descriptor.sample_count.unwrap_or(1),
            dimension: match dimension {
                GpuTextureDimension::D1 => wgpu::TextureDimension::D1,
                GpuTextureDimension::D2 => wgpu::TextureDimension::D2,
                GpuTextureDimension::D3 => wgpu::TextureDimension::D3,
            },
            format,
            usage: native_usage(descriptor.usage),
            view_formats: &views,
        });
        Ok(Self {
            device: Some(logical_device),
            native,
            label,
            binding_dimension: descriptor.texture_binding_view_dimension,
            borrowed: false,
            destroyed: false,
        })
    }

    pub fn borrowed(native: wgpu::Texture) -> Self {
        Self {
            device: None,
            native,
            label: String::new(),
            binding_dimension: None,
            borrowed: true,
            destroyed: false,
        }
    }

    pub(crate) fn for_device(device: LogicalDevice, native: wgpu::Texture, borrowed: bool) -> Self {
        Self {
            device: Some(device),
            native,
            label: String::new(),
            binding_dimension: None,
            borrowed,
            destroyed: false,
        }
    }

    pub fn export(&self) -> Result<wgpu::Texture> {
        ensure!(!self.destroyed, "output texture is destroyed");
        Ok(self.native.clone())
    }

    pub fn native(&self, device: &LogicalDevice) -> Result<&wgpu::Texture> {
        ensure!(
            self.device.as_ref().is_none_or(|owner| owner == device),
            "texture belongs to another device"
        );
        ensure!(
            !device.is_destroyed() && !self.destroyed,
            "texture is destroyed"
        );
        Ok(&self.native)
    }
}

impl TextureView {
    pub fn native(&self, device: &LogicalDevice) -> Result<&wgpu::TextureView> {
        ensure!(
            self.device.as_ref().is_none_or(|owner| owner == device),
            "texture view belongs to another device"
        );
        ensure!(!device.is_destroyed(), "texture view device is destroyed");
        Ok(&self.native)
    }
}

impl HostGpuTexture for Context<'_> {
    fn create_view(
        &mut self,
        texture: Resource<Texture>,
        descriptor: Option<GpuTextureViewDescriptor>,
    ) -> Result<Resource<TextureView>> {
        let texture = self.table.get(&texture)?;
        let descriptor = descriptor.unwrap_or(GpuTextureViewDescriptor {
            format: None,
            dimension: None,
            usage: None,
            aspect: None,
            base_mip_level: None,
            mip_level_count: None,
            base_array_layer: None,
            array_layer_count: None,
            swizzle: None,
            label: None,
        });
        ensure!(
            matches!(descriptor.swizzle.as_deref(), None | Some("rgba")),
            "texture view swizzling is unavailable"
        );
        let label = descriptor.label.unwrap_or_default();
        let device = texture.device.clone();
        ensure!(
            !texture.destroyed && !device.as_ref().is_some_and(LogicalDevice::is_destroyed),
            "texture is destroyed"
        );
        let native = texture.native.create_view(&wgpu::TextureViewDescriptor {
            label: Some(&label),
            format: descriptor.format.map(texture_format::to_native),
            dimension: descriptor
                .dimension
                .or(texture.binding_dimension)
                .map(view_dimension),
            usage: descriptor.usage.map(native_usage),
            aspect: aspect(descriptor.aspect),
            base_mip_level: descriptor.base_mip_level.unwrap_or_default(),
            mip_level_count: descriptor.mip_level_count,
            base_array_layer: descriptor.base_array_layer.unwrap_or_default(),
            array_layer_count: descriptor.array_layer_count,
        });
        Ok(self.table.push(TextureView {
            device,
            native,
            label,
        })?)
    }

    fn destroy(&mut self, texture: Resource<Texture>) -> Result<()> {
        let texture = self.table.get_mut(&texture)?;
        ensure!(!texture.borrowed, "texture is shared with the renderer");
        texture.destroyed = true;
        Ok(())
    }

    fn width(&mut self, texture: Resource<Texture>) -> Result<u32> {
        Ok(self.table.get(&texture)?.native.width())
    }

    fn height(&mut self, texture: Resource<Texture>) -> Result<u32> {
        Ok(self.table.get(&texture)?.native.height())
    }

    fn depth_or_array_layers(&mut self, texture: Resource<Texture>) -> Result<u32> {
        Ok(self.table.get(&texture)?.native.depth_or_array_layers())
    }

    fn mip_level_count(&mut self, texture: Resource<Texture>) -> Result<u32> {
        Ok(self.table.get(&texture)?.native.mip_level_count())
    }

    fn sample_count(&mut self, texture: Resource<Texture>) -> Result<u32> {
        Ok(self.table.get(&texture)?.native.sample_count())
    }

    fn dimension(&mut self, texture: Resource<Texture>) -> Result<GpuTextureDimension> {
        Ok(match self.table.get(&texture)?.native.dimension() {
            wgpu::TextureDimension::D1 => GpuTextureDimension::D1,
            wgpu::TextureDimension::D2 => GpuTextureDimension::D2,
            wgpu::TextureDimension::D3 => GpuTextureDimension::D3,
        })
    }

    fn format(&mut self, texture: Resource<Texture>) -> Result<GpuTextureFormat> {
        texture_format::to_guest(self.table.get(&texture)?.native.format())
            .ok_or_else(|| format_err!("texture format is unavailable in WASI WebGPU"))
    }

    fn usage(&mut self, texture: Resource<Texture>) -> Result<GpuTextureUsage> {
        Ok(guest_usage(self.table.get(&texture)?.native.usage()))
    }

    fn texture_binding_view_dimension(
        &mut self,
        texture: Resource<Texture>,
    ) -> Result<Option<GpuTextureViewDimension>> {
        Ok(self.table.get(&texture)?.binding_dimension)
    }

    fn label(&mut self, texture: Resource<Texture>) -> Result<String> {
        Ok(self.table.get(&texture)?.label.clone())
    }

    fn set_label(&mut self, texture: Resource<Texture>, label: String) -> Result<()> {
        self.table.get_mut(&texture)?.label = label;
        Ok(())
    }

    fn drop(&mut self, texture: Resource<Texture>) -> Result<()> {
        self.table.delete(texture)?;
        Ok(())
    }
}

impl HostGpuTextureView for Context<'_> {
    fn label(&mut self, view: Resource<TextureView>) -> Result<String> {
        Ok(self.table.get(&view)?.label.clone())
    }

    fn set_label(&mut self, view: Resource<TextureView>, label: String) -> Result<()> {
        self.table.get_mut(&view)?.label = label;
        Ok(())
    }

    fn drop(&mut self, view: Resource<TextureView>) -> Result<()> {
        self.table.delete(view)?;
        Ok(())
    }
}

pub(crate) fn extent(size: GpuExtent3D) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size.width,
        height: size.height.unwrap_or(1),
        depth_or_array_layers: size.depth_or_array_layers.unwrap_or(1),
    }
}

pub(crate) fn aspect(aspect: Option<GpuTextureAspect>) -> wgpu::TextureAspect {
    match aspect.unwrap_or(GpuTextureAspect::All) {
        GpuTextureAspect::All => wgpu::TextureAspect::All,
        GpuTextureAspect::StencilOnly => wgpu::TextureAspect::StencilOnly,
        GpuTextureAspect::DepthOnly => wgpu::TextureAspect::DepthOnly,
    }
}

pub(crate) fn view_dimension(dimension: GpuTextureViewDimension) -> wgpu::TextureViewDimension {
    match dimension {
        GpuTextureViewDimension::D1 => wgpu::TextureViewDimension::D1,
        GpuTextureViewDimension::D2 => wgpu::TextureViewDimension::D2,
        GpuTextureViewDimension::D2Array => wgpu::TextureViewDimension::D2Array,
        GpuTextureViewDimension::Cube => wgpu::TextureViewDimension::Cube,
        GpuTextureViewDimension::CubeArray => wgpu::TextureViewDimension::CubeArray,
        GpuTextureViewDimension::D3 => wgpu::TextureViewDimension::D3,
    }
}

macro_rules! texture_usage {
    ($($flag:ident),* $(,)?) => {
        fn native_usage(usage: GpuTextureUsage) -> wgpu::TextureUsages {
            let mut result = wgpu::TextureUsages::empty();
            $(result.set(wgpu::TextureUsages::$flag, usage.contains(GpuTextureUsage::$flag));)*
            result
        }

        fn guest_usage(usage: wgpu::TextureUsages) -> GpuTextureUsage {
            let mut result = GpuTextureUsage::empty();
            $(if usage.contains(wgpu::TextureUsages::$flag) { result |= GpuTextureUsage::$flag; })*
            result
        }
    };
}

texture_usage!(
    COPY_SRC,
    COPY_DST,
    TEXTURE_BINDING,
    STORAGE_BINDING,
    RENDER_ATTACHMENT,
    TRANSIENT_ATTACHMENT
);

pub(crate) fn allocation_size(descriptor: &GpuTextureDescriptor) -> u64 {
    let format = texture_format::to_native(descriptor.format);
    let dimension = match descriptor.dimension {
        Some(GpuTextureDimension::D1) => wgpu::TextureDimension::D1,
        Some(GpuTextureDimension::D3) => wgpu::TextureDimension::D3,
        _ => wgpu::TextureDimension::D2,
    };
    let size = extent(descriptor.size);
    let (width, height) = format.block_dimensions();
    let block_bytes = u64::from(format.block_copy_size(None).unwrap_or(16));
    let samples = u64::from(descriptor.sample_count.unwrap_or(1));
    (0..descriptor.mip_level_count.unwrap_or(1).min(32)).fold(0u64, |sum, level| {
        let mip = size.mip_level_size(level, dimension);
        let size = u64::from(mip.width.div_ceil(width))
            .saturating_mul(u64::from(mip.height.div_ceil(height)))
            .saturating_mul(u64::from(mip.depth_or_array_layers))
            .saturating_mul(block_bytes)
            .saturating_mul(samples);
        sum.saturating_add(size)
    })
}
