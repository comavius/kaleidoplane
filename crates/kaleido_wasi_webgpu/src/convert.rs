use crate::webgpu::*;

macro_rules! convert {
    ($name:ident, $from:ident => $to:ident { $($guest:ident => $native:ident),+ $(,)? }) => {
        pub(crate) fn $name(value: $from) -> wgpu::$to { match value { $($from::$guest => wgpu::$to::$native,)+ } }
    };
}

convert!(address_mode, GpuAddressMode => AddressMode {
    ClampToEdge => ClampToEdge,
    Repeat => Repeat,
    MirrorRepeat => MirrorRepeat,
});

convert!(filter_mode, GpuFilterMode => FilterMode {
    Nearest => Nearest,
    Linear => Linear,
});

convert!(mipmap_filter_mode, GpuMipmapFilterMode => MipmapFilterMode {
    Nearest => Nearest,
    Linear => Linear,
});

convert!(compare_function, GpuCompareFunction => CompareFunction {
    Never => Never,
    Less => Less,
    Equal => Equal,
    LessEqual => LessEqual,
    Greater => Greater,
    NotEqual => NotEqual,
    GreaterEqual => GreaterEqual,
    Always => Always,
});

convert!(primitive_topology, GpuPrimitiveTopology => PrimitiveTopology {
    PointList => PointList,
    LineList => LineList,
    LineStrip => LineStrip,
    TriangleList => TriangleList,
    TriangleStrip => TriangleStrip,
});

convert!(front_face, GpuFrontFace => FrontFace {
    Ccw => Ccw,
    Cw => Cw,
});

convert!(vertex_step_mode, GpuVertexStepMode => VertexStepMode {
    Vertex => Vertex,
    Instance => Instance,
});

convert!(vertex_format, GpuVertexFormat => VertexFormat {
    Uint8 => Uint8,
    Uint8x2 => Uint8x2,
    Uint8x4 => Uint8x4,
    Sint8 => Sint8,
    Sint8x2 => Sint8x2,
    Sint8x4 => Sint8x4,
    Unorm8 => Unorm8,
    Unorm8x2 => Unorm8x2,
    Unorm8x4 => Unorm8x4,
    Snorm8 => Snorm8,
    Snorm8x2 => Snorm8x2,
    Snorm8x4 => Snorm8x4,
    Uint16 => Uint16,
    Uint16x2 => Uint16x2,
    Uint16x4 => Uint16x4,
    Sint16 => Sint16,
    Sint16x2 => Sint16x2,
    Sint16x4 => Sint16x4,
    Unorm16 => Unorm16,
    Unorm16x2 => Unorm16x2,
    Unorm16x4 => Unorm16x4,
    Snorm16 => Snorm16,
    Snorm16x2 => Snorm16x2,
    Snorm16x4 => Snorm16x4,
    Float16 => Float16,
    Float16x2 => Float16x2,
    Float16x4 => Float16x4,
    Float32 => Float32,
    Float32x2 => Float32x2,
    Float32x3 => Float32x3,
    Float32x4 => Float32x4,
    Uint32 => Uint32,
    Uint32x2 => Uint32x2,
    Uint32x3 => Uint32x3,
    Uint32x4 => Uint32x4,
    Sint32 => Sint32,
    Sint32x2 => Sint32x2,
    Sint32x3 => Sint32x3,
    Sint32x4 => Sint32x4,
    Unorm1010102 => Unorm10_10_10_2,
    Unorm8x4Bgra => Unorm8x4Bgra,
});

convert!(blend_factor, GpuBlendFactor => BlendFactor {
    Zero => Zero,
    One => One,
    Src => Src,
    OneMinusSrc => OneMinusSrc,
    SrcAlpha => SrcAlpha,
    OneMinusSrcAlpha => OneMinusSrcAlpha,
    Dst => Dst,
    OneMinusDst => OneMinusDst,
    DstAlpha => DstAlpha,
    OneMinusDstAlpha => OneMinusDstAlpha,
    SrcAlphaSaturated => SrcAlphaSaturated,
    Constant => Constant,
    OneMinusConstant => OneMinusConstant,
    Src1 => Src1,
    OneMinusSrc1 => OneMinusSrc1,
    Src1Alpha => Src1Alpha,
    OneMinusSrc1Alpha => OneMinusSrc1Alpha,
});

convert!(blend_operation, GpuBlendOperation => BlendOperation {
    Add => Add,
    Subtract => Subtract,
    ReverseSubtract => ReverseSubtract,
    Min => Min,
    Max => Max,
});

convert!(stencil_operation, GpuStencilOperation => StencilOperation {
    Keep => Keep,
    Zero => Zero,
    Replace => Replace,
    Invert => Invert,
    IncrementClamp => IncrementClamp,
    DecrementClamp => DecrementClamp,
    IncrementWrap => IncrementWrap,
    DecrementWrap => DecrementWrap,
});

convert!(sampler_binding_type, GpuSamplerBindingType => SamplerBindingType {
    Filtering => Filtering,
    NonFiltering => NonFiltering,
    Comparison => Comparison,
});

convert!(storage_texture_access, GpuStorageTextureAccess => StorageTextureAccess {
    WriteOnly => WriteOnly,
    ReadOnly => ReadOnly,
    ReadWrite => ReadWrite,
});
