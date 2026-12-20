use wasmtime::{Result, ensure, format_err};
use wgpu::util::DeviceExt;

use crate::webgpu::{
    GpuExtent3D, GpuTexelCopyBufferLayout, GpuTexelCopyTextureInfo, GpuTextureAspect,
};

pub(crate) fn record(
    device: &wgpu::Device,
    frame: &mut crate::Frame,
    texture: &wgpu::Texture,
    destination: GpuTexelCopyTextureInfo,
    data: &[u8],
    layout: GpuTexelCopyBufferLayout,
    size: GpuExtent3D,
) -> Result<Option<wgpu::CommandBuffer>> {
    ensure!(
        texture.usage().contains(wgpu::TextureUsages::COPY_DST),
        "texture needs COPY_DST usage"
    );
    let extent = wgpu::Extent3d {
        width: size.width,
        height: size.height.unwrap_or(1),
        depth_or_array_layers: size.depth_or_array_layers.unwrap_or(1),
    };
    let aspect = match destination.aspect.unwrap_or(GpuTextureAspect::All) {
        GpuTextureAspect::All => wgpu::TextureAspect::All,
        GpuTextureAspect::StencilOnly => wgpu::TextureAspect::StencilOnly,
        GpuTextureAspect::DepthOnly => wgpu::TextureAspect::DepthOnly,
    };
    let origin = destination
        .origin
        .map_or(wgpu::Origin3d::ZERO, |origin| wgpu::Origin3d {
            x: origin.x.unwrap_or_default(),
            y: origin.y.unwrap_or_default(),
            z: origin.z.unwrap_or_default(),
        });
    if extent.width == 0 || extent.height == 0 || extent.depth_or_array_layers == 0 {
        return Ok(None);
    }

    let (block_width, block_height) = texture.format().block_dimensions();
    let block_size = texture
        .format()
        .block_copy_size(Some(aspect))
        .ok_or_else(|| format_err!("texture format does not support copying this aspect"))?;
    ensure!(
        extent.width.is_multiple_of(block_width) && extent.height.is_multiple_of(block_height),
        "texture copy extent is not block aligned"
    );
    let row_bytes = u64::from(extent.width / block_width) * u64::from(block_size);
    let rows = u64::from(extent.height / block_height);
    let layers = u64::from(extent.depth_or_array_layers);
    let src_stride = layout.bytes_per_row.map_or(row_bytes, u64::from);
    let src_rows = layout.rows_per_image.map_or(rows, u64::from);
    ensure!(
        src_stride >= row_bytes
            && src_rows >= rows
            && (layout.bytes_per_row.is_some() || (rows == 1 && layers == 1))
            && (layout.rows_per_image.is_some() || layers == 1),
        "invalid source texture layout"
    );
    let offset = layout.offset.unwrap_or_default();
    let overflow = || format_err!("texture upload layout overflow");
    let layer_stride = src_stride.checked_mul(src_rows).ok_or_else(overflow)?;
    let last_row = src_stride.checked_mul(rows - 1).ok_or_else(overflow)?;
    let end = layer_stride
        .checked_mul(layers - 1)
        .and_then(|n| n.checked_add(last_row))
        .and_then(|n| n.checked_add(row_bytes))
        .and_then(|n| n.checked_add(offset))
        .ok_or_else(overflow)?;
    ensure!(
        end <= data.len() as u64,
        "texture upload exceeds source data"
    );

    let aligned_stride =
        u32::try_from(row_bytes.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)))?;
    let packed_len = u64::from(aligned_stride)
        .checked_mul(rows)
        .and_then(|n| n.checked_mul(layers))
        .ok_or_else(overflow)?;
    ensure!(
        packed_len <= device.limits().max_buffer_size,
        "texture upload exceeds GPU buffer size limit"
    );
    frame.charge_upload(packed_len)?;
    let mut packed = Vec::new();
    packed.try_reserve_exact(usize::try_from(packed_len)?)?;
    packed.resize(packed_len as usize, 0);
    for layer in 0..layers {
        for row in 0..rows {
            let start = (offset + layer * layer_stride + row * src_stride) as usize;
            let target = ((layer * rows + row) * u64::from(aligned_stride)) as usize;
            packed[target..target + row_bytes as usize]
                .copy_from_slice(&data[start..start + row_bytes as usize]);
        }
    }

    let staging = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &packed,
        usage: wgpu::BufferUsages::COPY_SRC,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(aligned_stride),
                rows_per_image: Some(rows as u32),
            },
        },
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: destination.mip_level.unwrap_or_default(),
            origin,
            aspect,
        },
        extent,
    );
    Ok(Some(encoder.finish()))
}
