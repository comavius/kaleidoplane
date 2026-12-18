//! Values passed between nodes.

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
    cpu_f32::CpuF32Data,
    cpu_midi::{CpuMidiData, CpuMidiVectorData},
    cpu_osc::{CpuOscData, CpuOscVectorData},
    cpu_string::CpuStringData,
    gpu_buffer::GpuBufferData,
    gpu_f32::GpuF32Data,
    gpu_texture_2d::GpuTexture2DData,
    gpu_texture_3d::GpuTexture3DData,
    vector::VectorData,
};

/// A value held on the CPU or GPU.
#[derive(Debug, Clone)]
pub enum Data {
    CpuF32(CpuF32Data),
    CpuMidi(CpuMidiData),
    /// A variable-length vector of MIDI messages.
    CpuMidiVector(CpuMidiVectorData),
    CpuOsc(CpuOscData),
    /// A variable-length vector of OSC messages.
    CpuOscVector(CpuOscVectorData),
    CpuString(CpuStringData),
    Vector(VectorData<Data>),
    GpuF32(GpuF32Data),
    GpuBuffer(GpuBufferData),
    GpuTexture2D(GpuTexture2DData),
    GpuTexture3D(GpuTexture3DData),
}
