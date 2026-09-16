// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The Python door onto this crate's OCP.1 reader.
//!
//! Owns: the pyo3 wrapper, and nothing about the wire. It parses no bytes of
//! its own — `crate::parse_pdu` is the one reader, and this hands its output
//! to an interpreter.
//!
//! IT USED TO CARRY ITS OWN COPY OF THE PARSER, AND THAT IS THE POINT. Two
//! `parse_pdu`s lived in this crate, byte-identical and both wrong: an
//! eight-byte header with no SyncVal and no PduType, and a message body that
//! was Command-shaped whatever the PduType said. Fixing one would have left
//! the other, and the copy behind a feature flag is the one nobody runs. There
//! is now one parser and this module calls it. PLAN-662.01.

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use crate::{OcaMessage, PduType};

#[pyclass]
struct OcaParser;

#[pymethods]
impl OcaParser {
    #[new]
    fn new() -> Self {
        OcaParser
    }

    /// One OCP.1 PDU as a dict, or `None` when the bytes are not one.
    ///
    /// Each message dict carries a `type` key naming its PduType, because the
    /// other keys depend on it: a Response has `handle` and `status_code` and
    /// no `target_ono`, and a caller that reads `target_ono` off every message
    /// is making the mistake this crate just stopped making.
    fn decode<'py>(
        &self,
        py: Python<'py>,
        data: &'py [u8],
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Ok((_, pdu)) = crate::parse_pdu(data) else {
            return Ok(None);
        };

        let dict = PyDict::new_bound(py);
        dict.set_item("version", pdu.version)?;
        dict.set_item("pdu_size", pdu.size)?;
        dict.set_item("pdu_type", pdu.pdu_type.as_str())?;
        dict.set_item("message_count", pdu.message_count)?;

        let messages = PyList::empty_bound(py);
        for message in &pdu.messages {
            messages.append(message_dict(py, message)?)?;
        }
        dict.set_item("messages", messages)?;

        Ok(Some(dict))
    }
}

/// One message, in the shape its PduType actually has.
fn message_dict<'py>(py: Python<'py>, message: &OcaMessage<'_>) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new_bound(py);
    match message {
        OcaMessage::Command {
            size,
            handle,
            target_ono,
            method_id,
            parameter_count,
            parameters,
            response_required,
        } => {
            d.set_item(
                "type",
                if *response_required {
                    PduType::CommandRrq.as_str()
                } else {
                    PduType::Command.as_str()
                },
            )?;
            d.set_item("size", size)?;
            d.set_item("handle", handle)?;
            d.set_item("target_ono", target_ono)?;
            d.set_item("method_id", method_id)?;
            d.set_item("parameter_count", parameter_count)?;
            d.set_item("parameters", PyBytes::new_bound(py, parameters))?;
        }
        OcaMessage::Notification {
            size,
            target_ono,
            method_id,
            parameter_count,
            context,
            emitter_ono,
            event_id,
            parameters,
        } => {
            d.set_item("type", PduType::Notification.as_str())?;
            d.set_item("size", size)?;
            d.set_item("target_ono", target_ono)?;
            d.set_item("method_id", method_id)?;
            d.set_item("parameter_count", parameter_count)?;
            d.set_item("context", PyBytes::new_bound(py, context))?;
            d.set_item("emitter_ono", emitter_ono)?;
            d.set_item("event_id", event_id)?;
            d.set_item("parameters", PyBytes::new_bound(py, parameters))?;
        }
        OcaMessage::Response {
            size,
            handle,
            status_code,
            parameter_count,
            parameters,
        } => {
            d.set_item("type", PduType::Response.as_str())?;
            d.set_item("size", size)?;
            d.set_item("handle", handle)?;
            d.set_item("status_code", status_code)?;
            d.set_item("parameter_count", parameter_count)?;
            d.set_item("parameters", PyBytes::new_bound(py, parameters))?;
        }
        OcaMessage::KeepAlive { heartbeat_ms } => {
            d.set_item("type", PduType::KeepAlive.as_str())?;
            d.set_item("heartbeat_ms", heartbeat_ms)?;
        }
    }
    Ok(d)
}

#[pymodule]
// Inline comment: Logic for oaaes70core_rs
pub fn oaaes70core_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<OcaParser>()?;
    Ok(())
}
