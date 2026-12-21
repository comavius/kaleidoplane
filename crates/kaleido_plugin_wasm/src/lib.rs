//! Guest API for Rust operators running in Kaleido.
//!
//! Implement [`Operator`] and register it once with [`export_operator!`] in a
//! `cdylib` built for `wasm32-wasip1`.

#[doc(hidden)]
pub mod __bindings {
    wit_bindgen::generate!({
        world: "operator",
        pub_export_macro: true,
        export_macro_name: "__export_operator",
        default_bindings_module: "$crate::__bindings",
        with: { "wasi:webgpu/webgpu@0.3.0-rc.2": wasdk::webgpu },
    });
}

/// An operator invoked by Kaleido once per evaluation.
#[doc(inline)]
pub use __bindings::Guest as Operator;

/// Standard WASI WebGPU bindings used by the graph GPU resources.
pub use wasdk::webgpu;

/// Input and output values. Handles refer to resources in the current evaluation.
///
/// Write every required output on each successful evaluation. To produce `None`
/// on an optional output port, leave it unwritten for that evaluation. The host
/// declares which ports are optional.
pub mod data {
    pub use crate::__bindings::kaleido::plugin::data::{
        BufferShape, Handle, MidiMessage, OscArgument, OscMessage, TextureShape, Value, buffer,
        input, output, output_buffer, output_texture, read, texture, write,
    };

    /// Reads an input value. An optional port without a value returns `None`.
    pub fn input_value(index: u32) -> Option<Value> {
        input(index).map(read)
    }

    /// Writes a value to an output port. To omit an optional output, leave it unwritten.
    pub fn output_value(index: u32, value: &Value) {
        output(index, write(value));
    }
}

/// Exports a type implementing [`Operator`] as the entry point of the Wasm plugin.
#[macro_export]
macro_rules! export_operator {
    ($operator:ty $(,)?) => {
        const _: () = {
            type OperatorImpl = $operator;
            $crate::__bindings::__export_operator!(OperatorImpl);
        };
    };
}
