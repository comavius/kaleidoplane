#![cfg(target_os = "wasi")]

use kaleido_plugin_wasm::{Operator, data, export_operator, webgpu};

struct GraphTest;

impl Operator for GraphTest {
    async fn evaluate() -> Result<(), String> {
        let first = data::input(0).ok_or("missing source")?;
        if let data::Value::Midi(message) = data::read(first) {
            let Some(data::Value::MidiVector(batch)) = data::input_value(1) else {
                return Err("expected a MIDI batch".into());
            };
            data::output_value(0, &data::Value::Midi(message));
            if let Some(first_message) = batch.first() {
                data::output_value(2, &data::Value::Midi(first_message.clone()));
            }
            data::output_value(1, &data::Value::MidiVector(batch));
            return Ok(());
        }
        let source = data::buffer(first);
        let destination = data::buffer(data::input(1).ok_or("missing destination")?);
        let control = data::input(2).ok_or("missing control input")?;
        let data::Value::Float(control) = data::read(control) else {
            return Err("expected an f32 control input".into());
        };
        let adapter = webgpu::get_gpu()
            .request_adapter(None)
            .await
            .ok_or("no GPU adapter")?;
        let device = adapter
            .request_device(None)
            .await
            .map_err(|error| error.message)?;
        let queue = device.queue();

        let copy = |source_offset, destination_offset, size| {
            let encoder = device.create_command_encoder(None);
            encoder.copy_buffer_to_buffer(
                &source,
                Some(source_offset),
                &destination,
                Some(destination_offset),
                Some(size),
            );
            queue.submit(&[&encoder.finish(None)]);
        };
        if control == 1.0 {
            queue
                .write_buffer_with_copy(&source, 0, &[99, 0, 0, 0], None, None)
                .map_err(|error| error.message)?;
            copy(0, 0, 4);
            loop {
                std::hint::spin_loop();
            }
        }
        if control == 2.0 {
            copy(0, 0, 16);
        }

        copy(0, 0, 4);
        queue
            .write_buffer_with_copy(&source, 0, &[0xa6, 0, 0, 0], None, None)
            .map_err(|error| error.message)?;
        copy(0, 4, 4);
        queue
            .write_buffer_with_copy(&destination, 8, &[0xbb, 0, 0, 0], None, None)
            .map_err(|error| error.message)?;
        data::output_buffer(0, &destination);
        data::output_value(1, &data::Value::Float(control));
        Ok(())
    }
}

export_operator!(GraphTest);
