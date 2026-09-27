// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Reading: bytes to `OcaPdu`, refusing what AES70-3 does not allow.

use nom::{
    bytes::complete::{tag, take},
    error::{Error, ErrorKind},
    number::complete::{be_u16, be_u32, be_u8},
    IResult,
};

use super::constants::{COMMAND_HEADER, HEADER_AFTER_SYNC, NOTIFICATION_HEADER, RESPONSE_HEADER, SYNC_VAL};
use super::pdu::{OcaMessage, OcaPdu, PduType};

/// A nom error that names this parser's own refusal rather than a byte count.
fn refuse(input: &[u8]) -> nom::Err<Error<&[u8]>> {
    nom::Err::Error(Error::new(input, ErrorKind::Verify))
}

/// `size` minus the fixed header it includes, clamped at zero.
///
/// A device that sends a size smaller than its own header must not underflow a
/// `u32` into a 4-gigabyte `take`; it gets an empty parameter block instead.
fn parameter_span(size: u32, header: u32) -> usize {
    size.saturating_sub(header) as usize
}

/// The Command / CommandRrq body.
fn parse_command(input: &[u8], response_required: bool) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, handle) = be_u32(input)?;
    let (input, target_ono) = be_u32(input)?;
    let (input, method_id) = be_u32(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, parameters) = take(parameter_span(size, COMMAND_HEADER))(input)?;

    Ok((
        input,
        OcaMessage::Command {
            size,
            handle,
            target_ono,
            method_id,
            parameter_count,
            parameters,
            response_required,
        },
    ))
}

/// The Notification body.
fn parse_notification(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, target_ono) = be_u32(input)?;
    let (input, method_id) = be_u32(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, context_length) = be_u16(input)?;
    let (input, context) = take(context_length as usize)(input)?;
    let (input, emitter_ono) = be_u32(input)?;
    let (input, event_id) = be_u32(input)?;

    // The context bytes are counted on top of the fixed header, so what is
    // left for parameters is size - 23 - contextLength.
    let fixed = NOTIFICATION_HEADER.saturating_add(context_length as u32);
    let (input, parameters) = take(parameter_span(size, fixed))(input)?;

    Ok((
        input,
        OcaMessage::Notification {
            size,
            target_ono,
            method_id,
            parameter_count,
            context,
            emitter_ono,
            event_id,
            parameters,
        },
    ))
}

/// The Response body.
fn parse_response(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, handle) = be_u32(input)?;
    let (input, status_code) = be_u8(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, parameters) = take(parameter_span(size, RESPONSE_HEADER))(input)?;

    Ok((
        input,
        OcaMessage::Response {
            size,
            handle,
            status_code,
            parameter_count,
            parameters,
        },
    ))
}

/// The KeepAlive body: the whole remaining body, two bytes or four.
fn parse_keepalive(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    match input.len() {
        2 => {
            let (input, seconds) = be_u16(input)?;
            Ok((
                input,
                OcaMessage::KeepAlive {
                    heartbeat_ms: seconds as u32 * 1000,
                },
            ))
        }
        4 => {
            let (input, millis) = be_u32(input)?;
            Ok((input, OcaMessage::KeepAlive {
                heartbeat_ms: millis,
            }))
        }
        _ => Err(refuse(input)),
    }
}

/// Read one OCP.1 PDU, and hand back whatever followed it in the buffer.
///
/// The remainder is returned rather than ignored because PduSize delimits the
/// frame exactly, so two PDUs arriving in one TCP read are two parses and not
/// one truncated one.
pub fn parse_pdu(input: &[u8]) -> IResult<&[u8], OcaPdu<'_>> {
    let (input, _) = tag([SYNC_VAL])(input)?;
    let (input, version) = be_u16(input)?;
    let (input, size) = be_u32(input)?;
    let (input, type_byte) = be_u8(input)?;
    let pdu_type = PduType::from_wire(type_byte).ok_or_else(|| refuse(input))?;
    let (input, message_count) = be_u16(input)?;

    // PduSize counts the nine header bytes after the sync byte; a frame that
    // claims less than its own header is refused rather than clamped, because
    // clamping would turn a corrupt length into a successful short read.
    let body_len = size
        .checked_sub(HEADER_AFTER_SYNC)
        .ok_or_else(|| refuse(input))? as usize;
    let (rest, body) = take(body_len)(input)?;

    let mut messages = Vec::with_capacity(message_count as usize);
    let mut cursor = body;

    if pdu_type == PduType::KeepAlive {
        // AES70-3 allows exactly one heartbeat per KeepAlive PDU.
        if message_count != 1 {
            return Err(refuse(body));
        }
        let (next, message) = parse_keepalive(cursor)?;
        cursor = next;
        messages.push(message);
    } else {
        for _ in 0..message_count {
            let (next, message) = match pdu_type {
                PduType::Command => parse_command(cursor, false)?,
                PduType::CommandRrq => parse_command(cursor, true)?,
                PduType::Notification => parse_notification(cursor)?,
                PduType::Response => parse_response(cursor)?,
                PduType::KeepAlive => unreachable!("handled above"),
            };
            cursor = next;
            messages.push(message);
        }
    }

    // The body is exactly as long as the header said. Leftovers mean the
    // messages disagree with the count or the sizes, and a parser that
    // returned anyway would hand a partial reading upward as a whole PDU.
    if !cursor.is_empty() {
        return Err(refuse(cursor));
    }

    Ok((
        rest,
        OcaPdu {
            version,
            size,
            pdu_type,
            message_count,
            messages,
        },
    ))
}

#[cfg(test)]
mod tests;
