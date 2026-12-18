//! Types of values passed between nodes.

pub mod cpu_f32;
pub mod cpu_midi;
pub mod cpu_osc;
pub mod cpu_string;
pub mod gpu_buffer;
pub mod gpu_f32;
pub mod gpu_texture_2d;
pub mod gpu_texture_3d;
pub mod vector;

use self::{
    cpu_f32::CpuF32DataType,
    cpu_midi::{CpuMidiDataType, CpuMidiVectorDataType},
    cpu_osc::{CpuOscDataType, CpuOscVectorDataType},
    cpu_string::CpuStringDataType,
    gpu_buffer::GpuBufferDataType,
    gpu_f32::GpuF32DataType,
    gpu_texture_2d::GpuTexture2DDataType,
    gpu_texture_3d::GpuTexture3DDataType,
    vector::VectorDataType,
};

/// The type of a value held on the CPU or GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataType {
    Cpu(CpuDataType),
    Gpu(GpuDataType),
}

/// The type of a value held on the CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuDataType {
    F32(CpuF32DataType),
    Midi(CpuMidiDataType),
    MidiVector(CpuMidiVectorDataType),
    Osc(CpuOscDataType),
    OscVector(CpuOscVectorDataType),
    String(CpuStringDataType),
    Vector(VectorDataType),
}

/// The type of a value held on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuDataType {
    F32(GpuF32DataType),
    Buffer(GpuBufferDataType),
    Texture2D(GpuTexture2DDataType),
    Texture3D(GpuTexture3DDataType),
}
