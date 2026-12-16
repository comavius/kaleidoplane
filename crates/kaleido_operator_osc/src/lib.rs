//! Receives OSC input for Kaleidoplane graphs.

use std::{
    io,
    net::{SocketAddr, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use kaleido_core::{
    data::{Data, cpu_osc::CpuOscData, vector::VectorData},
    data_spec::{CpuDataSpec, DataSpec, cpu_osc::CpuOscVectorDataSpec},
    operator::{Operator, PortSpecs},
};

mod decode;

#[derive(Default)]
struct ReceiverState {
    pending: Mutex<Vec<CpuOscData>>,
    stopping: AtomicBool,
}

/// Receives OSC over UDP and emits one vector of messages per evaluation.
///
/// Each evaluation drains the received messages in order. An empty interval
/// produces an empty vector. Bundle members are emitted in packet order as
/// soon as the bundle is received.
pub struct OscInputOperator {
    address: SocketAddr,
    state: Arc<ReceiverState>,
    worker: Option<JoinHandle<()>>,
}

impl OscInputOperator {
    /// Binds a UDP socket and starts receiving messages.
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        let address = socket.local_addr()?;
        socket.set_read_timeout(Some(Duration::from_millis(25)))?;

        let state = Arc::new(ReceiverState::default());
        let receiver = Arc::clone(&state);
        let worker = thread::Builder::new()
            .name("kaleido-osc".into())
            .spawn(move || receive(socket, &receiver))?;

        Ok(Self {
            address,
            state,
            worker: Some(worker),
        })
    }

    /// Returns the bound address, including the selected port when binding to port zero.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    fn drain(&self) -> Data {
        let messages = std::mem::take(&mut *self.state.pending.lock().unwrap());
        let elements = messages.into_iter().map(Data::CpuOsc).collect();
        Data::Vector(VectorData { elements })
    }
}

impl Operator for OscInputOperator {
    fn display_name(&self) -> &str {
        "OSC Input"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: Vec::new(),
            outputs: vec![DataSpec::Cpu(CpuDataSpec::OscVector(CpuOscVectorDataSpec))],
        }
    }

    fn evaluate(
        &self,
        _encoder: &mut wgpu::CommandEncoder,
        _inputs: Vec<Option<Data>>,
    ) -> Vec<Data> {
        vec![self.drain()]
    }
}

impl Drop for OscInputOperator {
    fn drop(&mut self) {
        self.state.stopping.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn receive(socket: UdpSocket, state: &ReceiverState) {
    let mut datagram = vec![0; usize::from(u16::MAX)];
    while !state.stopping.load(Ordering::Relaxed) {
        match socket.recv_from(&mut datagram) {
            Ok((len, _)) => {
                if let Some(messages) = decode::datagram(&datagram[..len]) {
                    state.pending.lock().unwrap().extend(messages);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) => {}
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn drains_new_udp_messages_once_with_a_stable_port_spec() -> io::Result<()> {
        let input = OscInputOperator::bind("127.0.0.1:0")?;
        let sender = UdpSocket::bind("127.0.0.1:0")?;
        let spec = input.port_specs();
        assert!(spec.inputs.is_empty());
        assert_eq!(
            spec.outputs,
            [DataSpec::Cpu(CpuDataSpec::OscVector(CpuOscVectorDataSpec))]
        );

        let Data::Vector(initial) = input.drain() else {
            panic!("expected a vector");
        };
        assert!(initial.elements.is_empty());

        sender.send_to(b"/first\0\0,\0\0\0", input.local_addr())?;
        sender.send_to(b"/second\0,\0\0\0", input.local_addr())?;

        let deadline = Instant::now() + Duration::from_secs(2);
        while input.state.pending.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "OSC messages did not arrive");
            thread::sleep(Duration::from_millis(1));
        }

        let Data::Vector(batch) = input.drain() else {
            panic!("expected a vector");
        };
        let [Data::CpuOsc(first), Data::CpuOsc(second)] = batch.elements.as_slice() else {
            panic!("expected two OSC messages");
        };
        assert_eq!(first.address, "/first");
        assert_eq!(second.address, "/second");
        let Data::Vector(next) = input.drain() else {
            panic!("expected a vector");
        };
        assert!(next.elements.is_empty());
        assert_eq!(input.port_specs(), spec);
        Ok(())
    }
}
