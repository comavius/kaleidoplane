//! Values passed between nodes.

pub mod cpu_f32;
pub mod cpu_string;
pub mod cpu_vector;
pub mod gpu_buffer;
pub mod gpu_f32;
pub mod gpu_texture_2d;
pub mod gpu_texture_3d;

use self::{
    cpu_f32::CpuF32Data, cpu_string::CpuStringData, cpu_vector::CpuVectorData,
    gpu_buffer::GpuBufferData, gpu_f32::GpuF32Data, gpu_texture_2d::GpuTexture2DData,
    gpu_texture_3d::GpuTexture3DData,
};

/// A value held on the CPU or GPU.
#[derive(Debug, Clone)]
pub enum Data {
    Cpu(CpuData),
    Gpu(GpuData),
}

/// A value held on the CPU.
#[derive(Debug, Clone, PartialEq)]
pub enum CpuData {
    F32(CpuF32Data),
    String(CpuStringData),
    Vector(CpuVectorData<CpuData>),
}

/// A value held on the GPU.
#[derive(Debug, Clone)]
pub enum GpuData {
    F32(GpuF32Data),
    Buffer(GpuBufferData),
    Texture2D(GpuTexture2DData),
    Texture3D(GpuTexture3DData),
}
