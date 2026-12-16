use fastosc::{OscArg, OscPacket};
use kaleido_core::data::cpu_osc::{CpuOscData, OscArgument};

// Bound the depth of the owned arrays created from incoming packets.
const MAX_ARRAY_DEPTH: usize = 64;

pub(crate) fn datagram(bytes: &[u8]) -> Option<Vec<CpuOscData>> {
    let packet = fastosc::decode_udp(bytes).ok()?;
    let mut messages = Vec::new();
    collect_messages(packet, &mut messages)?;
    Some(messages)
}

fn collect_messages(packet: OscPacket<'_>, messages: &mut Vec<CpuOscData>) -> Option<()> {
    match packet {
        OscPacket::Message(message) => {
            let arguments = message
                .args()
                .map(|argument| to_owned_argument(argument, MAX_ARRAY_DEPTH))
                .collect::<Option<Vec<_>>>()?;
            messages.push(CpuOscData {
                address: message.addr().to_owned(),
                arguments,
            });
        }
        OscPacket::Bundle(bundle) => {
            for packet in bundle.packets() {
                collect_messages(packet, messages)?;
            }
        }
    }
    Some(())
}

fn to_owned_argument(argument: OscArg<'_>, array_depth_left: usize) -> Option<OscArgument> {
    let argument = match argument {
        OscArg::Int(value) => OscArgument::I32(value),
        OscArg::Float(value) => OscArgument::F32(value),
        OscArg::String(value) => OscArgument::String(value.to_owned()),
        OscArg::Blob(value) => OscArgument::Blob(value.to_vec()),
        OscArg::Long(value) => OscArgument::I64(value),
        OscArg::Time(value) => OscArgument::Timetag {
            seconds: value.seconds,
            fractional: value.fractional,
        },
        OscArg::Double(value) => OscArgument::F64(value),
        OscArg::Symbol(value) => OscArgument::Symbol(value.to_owned()),
        OscArg::Char(value) => OscArgument::Char(value),
        OscArg::Color(value) => OscArgument::Rgba {
            red: value.red,
            green: value.green,
            blue: value.blue,
            alpha: value.alpha,
        },
        OscArg::Midi(value) => OscArgument::Midi {
            port: value.port,
            status: value.status,
            data1: value.data1,
            data2: value.data2,
        },
        OscArg::Bool(value) => OscArgument::Bool(value),
        OscArg::Nil => OscArgument::Nil,
        OscArg::Inf => OscArgument::Infinitum,
        OscArg::Array(value) => {
            let remaining_depth = array_depth_left.checked_sub(1)?;
            OscArgument::Array(
                value
                    .iter()
                    .map(|argument| to_owned_argument(argument, remaining_depth))
                    .collect::<Option<Vec<_>>>()?,
            )
        }
    };
    Some(argument)
}
