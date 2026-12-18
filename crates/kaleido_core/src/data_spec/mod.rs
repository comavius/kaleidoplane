//! Data types with their runtime sizes determined.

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
    cpu_f32::CpuF32DataSpec,
    cpu_midi::{CpuMidiDataSpec, CpuMidiVectorDataSpec},
    cpu_osc::{CpuOscDataSpec, CpuOscVectorDataSpec},
    cpu_string::CpuStringDataSpec,
    gpu_buffer::GpuBufferDataSpec,
    gpu_f32::GpuF32DataSpec,
    gpu_texture_2d::GpuTexture2DDataSpec,
    gpu_texture_3d::GpuTexture3DDataSpec,
    vector::VectorDataSpec,
};

/// The specification of a CPU or GPU value with a known size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataSpec {
    Cpu(CpuDataSpec),
    Gpu(GpuDataSpec),
}

/// The specification of a CPU value with a known size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuDataSpec {
    F32(CpuF32DataSpec),
    Midi(CpuMidiDataSpec),
    MidiVector(CpuMidiVectorDataSpec),
    Osc(CpuOscDataSpec),
    OscVector(CpuOscVectorDataSpec),
    String(CpuStringDataSpec),
    Vector(VectorDataSpec),
}

/// The specification of a GPU value with a known size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuDataSpec {
    F32(GpuF32DataSpec),
    Buffer(GpuBufferDataSpec),
    Texture2D(GpuTexture2DDataSpec),
    Texture3D(GpuTexture3DDataSpec),
}
