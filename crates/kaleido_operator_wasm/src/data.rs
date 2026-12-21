use kaleido_core::{
    data::{
        Data,
        cpu_f32::CpuF32Data,
        cpu_midi::{CpuMidiData, CpuMidiVectorData},
        cpu_osc::{CpuOscData, CpuOscVectorData, OscArgument},
        cpu_string::CpuStringData,
        gpu_buffer::GpuBufferData,
        gpu_f32::GpuF32Data,
        gpu_texture_2d::GpuTexture2DData,
        gpu_texture_3d::GpuTexture3DData,
        vector::VectorData,
    },
    data_spec::{CpuDataSpec, DataSpec, GpuDataSpec},
    operator::{InputRequirement, OutputRequirement, PortSpecs},
};
use kaleido_wasi_webgpu::{Buffer as GpuBuffer, Texture as GpuTexture};
use wasmtime::{Result, bail, component::Resource, ensure, format_err};

use crate::{
    MAX_HOST_BYTES, State,
    data_api::{Host, MidiMessage, OscArgument as Argument, OscMessage, TextureShape, Value},
};

const MAX_DEPTH: usize = 64;

impl State {
    pub(crate) fn register_inputs(
        &mut self,
        ports: &PortSpecs,
        inputs: Vec<Option<Data>>,
    ) -> Result<()> {
        ensure!(
            inputs.len() == ports.inputs.len(),
            "wrong number of input ports"
        );
        for (index, (input, (spec, requirement))) in
            inputs.into_iter().zip(&ports.inputs).enumerate()
        {
            if let Some(data) = input {
                ensure!(
                    matches_spec(&data, *spec),
                    "data does not match input port {index}"
                );
                let handle = self.insert_data(data)?;
                self.inputs.push(Some(handle));
            } else {
                ensure!(
                    *requirement == InputRequirement::Optional,
                    "missing input port {index}"
                );
                self.inputs.push(None);
            }
        }
        Ok(())
    }

    pub(crate) fn take_outputs(
        &mut self,
        specs: &[(DataSpec, OutputRequirement)],
    ) -> Result<Vec<Option<Data>>> {
        let slots = std::mem::take(&mut self.outputs);
        slots
            .into_iter()
            .zip(specs)
            .enumerate()
            .map(|(index, (slot, &(spec, requirement)))| {
                let Some(handle) = slot else {
                    ensure!(
                        requirement == OutputRequirement::Optional,
                        "missing output port {index}"
                    );
                    return Ok(None);
                };
                let data = self.data(handle)?;
                ensure!(
                    matches_spec(data, spec),
                    "data does not match output port {index}"
                );
                self.clone_data(handle).map(Some)
            })
            .collect()
    }

    pub(crate) fn insert_data(&mut self, data: Data) -> Result<u32> {
        let size = footprint(&data, 0)?;
        self.charge(size)?;
        self.insert(data)
    }

    fn charge(&mut self, size: usize) -> Result<()> {
        ensure!(
            size <= MAX_HOST_BYTES - self.host_bytes,
            "plugin data exceeds host memory limit"
        );
        self.host_bytes += size;
        Ok(())
    }

    fn clone_data(&mut self, handle: u32) -> Result<Data> {
        let size = footprint(self.data(handle)?, 0)?;
        self.charge(size)?;
        Ok(self.data(handle)?.clone())
    }

    pub(crate) fn native_buffer(&self, handle: u32) -> Result<&wgpu::Buffer> {
        match self.data(handle)? {
            Data::GpuF32(GpuF32Data(buffer))
            | Data::GpuBuffer(GpuBufferData {
                resource: buffer, ..
            }) => Ok(buffer),
            _ => bail!("handle {handle} is not a GPU buffer"),
        }
    }

    pub(crate) fn native_texture(&self, handle: u32) -> Result<&wgpu::Texture> {
        match self.data(handle)? {
            Data::GpuTexture2D(data) => Ok(&data.resource),
            Data::GpuTexture3D(data) => Ok(&data.resource),
            _ => bail!("handle {handle} is not a GPU texture"),
        }
    }
}

impl Host for State {
    fn input(&mut self, index: u32) -> Result<Option<u32>> {
        self.inputs
            .get(index as usize)
            .copied()
            .ok_or_else(|| format_err!("invalid input port {index}"))
    }

    fn read(&mut self, source: u32) -> Result<Value> {
        let value = self.clone_data(source)?;
        Ok(match value {
            Data::CpuF32(value) => Value::Float(value.0),
            Data::CpuString(value) => Value::Text(value.0),
            Data::CpuMidi(message) => Value::Midi(encode_midi(message)),
            Data::CpuMidiVector(value) => {
                Value::MidiVector(value.messages.into_iter().map(encode_midi).collect())
            }
            Data::CpuOsc(message) => Value::Osc(encode_osc(message)),
            Data::CpuOscVector(value) => {
                Value::OscVector(value.messages.into_iter().map(encode_osc).collect())
            }
            Data::Vector(vector) => Value::Vector(
                vector
                    .elements
                    .into_iter()
                    .map(|element| self.insert(element))
                    .collect::<Result<_>>()?,
            ),
            Data::GpuF32(_) => Value::GpuFloat(source),
            Data::GpuBuffer(data) => Value::GpuBuffer((
                source,
                crate::data_api::BufferShape {
                    elements: data.len as u64,
                    element_size: data.element_size as u64,
                },
            )),
            Data::GpuTexture2D(data) => Value::GpuTexture((
                source,
                TextureShape {
                    width: data.resource.width(),
                    height: data.resource.height(),
                    depth: data.resource.depth_or_array_layers(),
                    element_size: data
                        .element_size
                        .try_into()
                        .map_err(|_| format_err!("invalid texel size"))?,
                },
            )),
            Data::GpuTexture3D(data) => Value::GpuTexture((
                source,
                TextureShape {
                    width: data.resource.width(),
                    height: data.resource.height(),
                    depth: data.resource.depth_or_array_layers(),
                    element_size: data
                        .element_size
                        .try_into()
                        .map_err(|_| format_err!("invalid texel size"))?,
                },
            )),
        })
    }

    fn write(&mut self, contents: Value) -> Result<u32> {
        let value = match contents {
            Value::Float(value) => Data::CpuF32(CpuF32Data(value)),
            Value::Text(value) => Data::CpuString(CpuStringData(value)),
            Value::Midi(message) => Data::CpuMidi(decode_midi(message)),
            Value::MidiVector(value) => Data::CpuMidiVector(CpuMidiVectorData {
                messages: value.into_iter().map(decode_midi).collect(),
            }),
            Value::Osc(value) => Data::CpuOsc(decode_osc(value)?),
            Value::OscVector(value) => Data::CpuOscVector(CpuOscVectorData {
                messages: value.into_iter().map(decode_osc).collect::<Result<_>>()?,
            }),
            Value::Vector(handles) => {
                self.charge(size_of::<Data>())?;
                let elements = handles
                    .into_iter()
                    .map(|handle| self.clone_data(handle))
                    .collect::<Result<_>>()?;
                let data = Data::Vector(VectorData { elements });
                footprint(&data, 0)?;
                return self.insert(data);
            }
            Value::GpuFloat(handle) => {
                let buffer = self.native_buffer(handle)?;
                ensure!(
                    buffer.size() == 4,
                    "a GPU float requires a four-byte buffer"
                );
                Data::GpuF32(GpuF32Data(buffer.clone()))
            }
            Value::GpuBuffer((handle, shape)) => {
                let buffer = self.native_buffer(handle)?;
                let size = shape.elements.checked_mul(shape.element_size);
                ensure!(
                    shape.element_size > 0 && size == Some(buffer.size()),
                    "buffer shape does not match the GPU allocation"
                );
                Data::GpuBuffer(GpuBufferData {
                    resource: buffer.clone(),
                    len: shape
                        .elements
                        .try_into()
                        .map_err(|_| format_err!("invalid buffer length"))?,
                    element_size: shape
                        .element_size
                        .try_into()
                        .map_err(|_| format_err!("invalid element size"))?,
                })
            }
            Value::GpuTexture((handle, shape)) => {
                let source = self.data(handle)?;
                let texture = self.native_texture(handle)?;
                let bytes = match source {
                    Data::GpuTexture2D(data) => data.element_size,
                    Data::GpuTexture3D(data) => data.element_size,
                    _ => unreachable!("validated texture handle"),
                };
                ensure!(
                    shape.width == texture.width()
                        && shape.height == texture.height()
                        && shape.depth == texture.depth_or_array_layers()
                        && shape.element_size as usize == bytes,
                    "texture shape does not match the GPU allocation"
                );
                return Ok(handle);
            }
        };
        self.insert_data(value)
    }

    fn output(&mut self, index: u32, source: u32) -> Result<()> {
        self.data(source)?;
        let slot = self
            .outputs
            .get_mut(index as usize)
            .ok_or_else(|| format_err!("invalid output port {index}"))?;
        *slot = Some(source);
        Ok(())
    }

    fn texture(&mut self, source: u32) -> Result<Resource<GpuTexture>> {
        let texture = GpuTexture::borrowed(self.native_texture(source)?.clone());
        Ok(self.table.push(texture)?)
    }

    fn buffer(&mut self, source: u32) -> Result<Resource<GpuBuffer>> {
        let buffer = GpuBuffer::borrowed(self.native_buffer(source)?.clone());
        Ok(self.table.push(buffer)?)
    }

    fn output_texture(&mut self, index: u32, texture: Resource<GpuTexture>) -> Result<()> {
        let resource = self.table.get(&texture)?.export()?;
        let (block_w, block_h) = resource.format().block_dimensions();
        ensure!(
            (block_w, block_h) == (1, 1),
            "output texture format must specify bytes per texel"
        );
        let element_size = resource
            .format()
            .block_copy_size(None)
            .ok_or_else(|| format_err!("unsupported output texture format"))?
            as usize;
        let width = resource.width() as usize;
        let height = resource.height() as usize;
        let depth = resource.depth_or_array_layers() as usize;
        let data = match resource.dimension() {
            wgpu::TextureDimension::D2 if depth == 1 => Data::GpuTexture2D(GpuTexture2DData {
                resource,
                width,
                height,
                element_size,
            }),
            wgpu::TextureDimension::D3 => Data::GpuTexture3D(GpuTexture3DData {
                resource,
                width,
                height,
                depth,
                element_size,
            }),
            _ => bail!("unsupported output texture dimension"),
        };
        let handle = self.insert_data(data)?;
        self.output(index, handle)
    }

    fn output_buffer(&mut self, index: u32, buffer: Resource<GpuBuffer>) -> Result<()> {
        let resource = self.table.get(&buffer)?.export()?;
        let (spec, _) = self
            .ports
            .outputs
            .get(index as usize)
            .ok_or_else(|| format_err!("invalid output port {index}"))?;
        let data = match spec {
            DataSpec::Gpu(GpuDataSpec::F32(_)) if resource.size() == 4 => {
                Data::GpuF32(GpuF32Data(resource))
            }
            DataSpec::Gpu(GpuDataSpec::Buffer(spec)) => {
                ensure!(
                    spec.len.checked_mul(spec.element_size).map(|n| n as u64)
                        == Some(resource.size()),
                    "output buffer does not match the port size"
                );
                Data::GpuBuffer(GpuBufferData {
                    resource,
                    len: spec.len,
                    element_size: spec.element_size,
                })
            }
            _ => bail!("output port {index} does not accept this GPU buffer"),
        };
        let handle = self.insert_data(data)?;
        self.output(index, handle)
    }
}

fn matches_spec(data: &Data, spec: DataSpec) -> bool {
    match (data, spec) {
        (Data::CpuF32(_), DataSpec::Cpu(CpuDataSpec::F32(_)))
        | (Data::CpuMidi(_), DataSpec::Cpu(CpuDataSpec::Midi(_)))
        | (Data::CpuMidiVector(_), DataSpec::Cpu(CpuDataSpec::MidiVector(_)))
        | (Data::CpuOsc(_), DataSpec::Cpu(CpuDataSpec::Osc(_)))
        | (Data::CpuOscVector(_), DataSpec::Cpu(CpuDataSpec::OscVector(_)))
        | (Data::GpuF32(_), DataSpec::Gpu(GpuDataSpec::F32(_))) => true,
        (Data::CpuString(data), DataSpec::Cpu(CpuDataSpec::String(spec))) => {
            data.0.len() == spec.len
        }
        (Data::Vector(data), DataSpec::Cpu(CpuDataSpec::Vector(spec))) => {
            data.elements.len() == spec.len
        }
        (Data::GpuBuffer(data), DataSpec::Gpu(GpuDataSpec::Buffer(spec))) => {
            (data.len, data.element_size) == (spec.len, spec.element_size)
        }
        (Data::GpuTexture2D(data), DataSpec::Gpu(GpuDataSpec::Texture2D(spec))) => {
            (data.width, data.height, data.element_size)
                == (spec.width, spec.height, spec.element_size)
        }
        (Data::GpuTexture3D(data), DataSpec::Gpu(GpuDataSpec::Texture3D(spec))) => {
            (data.width, data.height, data.depth, data.element_size)
                == (spec.width, spec.height, spec.depth, spec.element_size)
        }
        _ => false,
    }
}

fn footprint(data: &Data, depth: usize) -> Result<usize> {
    ensure!(depth <= MAX_DEPTH, "data is nested too deeply");
    let payload = match data {
        Data::CpuMidi(message) => message.bytes.len(),
        Data::CpuMidiVector(vector) => {
            let messages = vector.messages.as_slice();
            messages
                .iter()
                .fold(size_of_val(messages), |size, message| {
                    size.saturating_add(message.bytes.len())
                })
        }
        Data::CpuString(text) => text.0.len(),
        Data::Vector(vector) => vector.elements.iter().try_fold(0usize, |size, element| {
            Ok::<_, wasmtime::Error>(size.saturating_add(footprint(element, depth + 1)?))
        })?,
        Data::CpuOsc(message) => osc_footprint(message)?,
        Data::CpuOscVector(vector) => {
            vector.messages.iter().try_fold(0usize, |size, message| {
                Ok::<_, wasmtime::Error>(size.saturating_add(osc_footprint(message)?))
            })?
        }
        _ => 0,
    };
    Ok(size_of::<Data>().saturating_add(payload))
}

fn osc_footprint(message: &CpuOscData) -> Result<usize> {
    fn arguments(values: &[OscArgument], depth: usize) -> Result<usize> {
        ensure!(depth <= MAX_DEPTH, "OSC array is nested too deeply");
        let mut size = std::mem::size_of_val(values);
        for value in values {
            let bytes = match value {
                OscArgument::Array(inner) => arguments(inner, depth + 1)?,
                OscArgument::String(text) | OscArgument::Symbol(text) => text.len(),
                OscArgument::Blob(bytes) => bytes.len(),
                _ => 0,
            };
            size = size.saturating_add(bytes);
        }
        Ok(size)
    }
    Ok(size_of::<CpuOscData>()
        .saturating_add(message.address.len())
        .saturating_add(arguments(&message.arguments, 0)?))
}

fn encode_midi(message: CpuMidiData) -> MidiMessage {
    MidiMessage {
        timestamp_micros: message.timestamp_micros,
        bytes: message.bytes,
    }
}

fn decode_midi(message: MidiMessage) -> CpuMidiData {
    CpuMidiData {
        timestamp_micros: message.timestamp_micros,
        bytes: message.bytes,
    }
}

fn encode_osc(message: CpuOscData) -> OscMessage {
    fn append(arguments: Vec<OscArgument>, result: &mut Vec<Argument>) {
        for argument in arguments {
            let value = match argument {
                OscArgument::I32(value) => Argument::Int(value),
                OscArgument::F32(value) => Argument::Float(value),
                OscArgument::String(value) => Argument::String(value),
                OscArgument::Blob(value) => Argument::Blob(value),
                OscArgument::I64(value) => Argument::Long(value),
                OscArgument::Timetag {
                    seconds,
                    fractional,
                } => Argument::Timetag((seconds, fractional)),
                OscArgument::F64(value) => Argument::Double(value),
                OscArgument::Symbol(value) => Argument::Symbol(value),
                OscArgument::Char(value) => Argument::Char(value),
                OscArgument::Rgba {
                    red,
                    green,
                    blue,
                    alpha,
                } => Argument::Rgba((red, green, blue, alpha)),
                OscArgument::Midi {
                    port,
                    status,
                    data1,
                    data2,
                } => Argument::Midi((port, status, data1, data2)),
                OscArgument::Bool(value) => Argument::Bool(value),
                OscArgument::Nil => Argument::Nil,
                OscArgument::Infinitum => Argument::Infinitum,
                OscArgument::Array(values) => {
                    result.push(Argument::ArrayStart);
                    append(values, result);
                    Argument::ArrayEnd
                }
            };
            result.push(value);
        }
    }

    let mut arguments = Vec::new();
    append(message.arguments, &mut arguments);
    OscMessage {
        address: message.address,
        arguments,
    }
}

fn decode_osc(message: OscMessage) -> Result<CpuOscData> {
    let mut arguments = Vec::new();
    let mut parents = Vec::new();
    for argument in message.arguments {
        let value = match argument {
            Argument::Int(value) => OscArgument::I32(value),
            Argument::Float(value) => OscArgument::F32(value),
            Argument::String(value) => OscArgument::String(value),
            Argument::Blob(value) => OscArgument::Blob(value),
            Argument::Long(value) => OscArgument::I64(value),
            Argument::Timetag((seconds, fractional)) => OscArgument::Timetag {
                seconds,
                fractional,
            },
            Argument::Double(value) => OscArgument::F64(value),
            Argument::Symbol(value) => OscArgument::Symbol(value),
            Argument::Char(value) => OscArgument::Char(value),
            Argument::Rgba((red, green, blue, alpha)) => OscArgument::Rgba {
                red,
                green,
                blue,
                alpha,
            },
            Argument::Midi((port, status, data1, data2)) => OscArgument::Midi {
                port,
                status,
                data1,
                data2,
            },
            Argument::Bool(value) => OscArgument::Bool(value),
            Argument::Nil => OscArgument::Nil,
            Argument::Infinitum => OscArgument::Infinitum,
            Argument::ArrayStart => {
                ensure!(parents.len() < MAX_DEPTH, "OSC array is nested too deeply");
                parents.push(std::mem::take(&mut arguments));
                continue;
            }
            Argument::ArrayEnd => {
                let parent = parents
                    .pop()
                    .ok_or_else(|| format_err!("unmatched OSC array-end"))?;
                OscArgument::Array(std::mem::replace(&mut arguments, parent))
            }
        };
        arguments.push(value);
    }
    ensure!(parents.is_empty(), "unclosed OSC array");
    Ok(CpuOscData {
        address: message.address,
        arguments,
    })
}
