// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Split, coalesced, short-versus-wrong and stalled reads.

use super::frame_status::{FRAME_HEADER, MAX_BUFFERED_BYTES};
use super::*;
use crate::test_fixtures::*;
use crate::wire::SYNC_VAL;
use crate::Aes70Event;

/// Drive the reader the way `Aes70Agent::start` does.
fn drain(reader: &mut Ocp1Reader, chunk: &[u8]) -> Result<Vec<Aes70Event>, ReaderFault> {
    let mut out = Vec::new();
    reader.push(chunk, &mut out).map(|()| out)
}

#[test]
fn a_frame_split_across_reads_arrives_whole() {
    // One byte per read is the worst thing TCP is allowed to do, and it is
    // what `start` used to log-and-discard 53 times over, losing the whole
    // answer rather than any part of it.
    let mut reader = Ocp1Reader::new();
    let mut events = Vec::new();

    for (i, byte) in RSP_MODEL_DESCRIPTION.iter().enumerate() {
        reader
            .push(&[*byte], &mut events)
            .expect("a fragment is incomplete, not a fault");
        let done = usize::from(i + 1 == RSP_MODEL_DESCRIPTION.len());
        assert_eq!(
            events.len(),
            done,
            "after {} of {} bytes",
            i + 1,
            RSP_MODEL_DESCRIPTION.len()
        );
    }

    assert_eq!(events[0].address, "Handle/7/Status/0");
    assert_eq!(reader.buffered(), 0, "a drained frame leaves nothing behind");
}

#[test]
fn two_frames_in_one_read_are_two_events() {
    // `parse_pdu` returns the remainder and `start` used to bind it to `_`,
    // so the second answer went out silently — the first parse succeeded,
    // so nothing was even logged.
    let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
    both.extend_from_slice(RSP_MODEL_DESCRIPTION);

    let events = drain(&mut Ocp1Reader::new(), &both).expect("two whole frames");

    assert_eq!(events.len(), 2, "the second frame was dropped with the remainder");
    assert_eq!(events[0].address, "ONO/1/Method/196614");
    assert_eq!(events[1].address, "Handle/7/Status/0");
}

#[test]
fn a_read_that_ends_mid_frame_keeps_the_bytes_it_could_not_use() {
    // The realistic shape: a read carries one whole frame and the front of
    // the next one.
    let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
    both.extend_from_slice(RSP_MODEL_DESCRIPTION);
    let cut = CMD_GET_MODEL_DESCRIPTION.len() + 20;

    let mut reader = Ocp1Reader::new();
    let first = drain(&mut reader, &both[..cut]).expect("one whole frame and a fragment");
    assert_eq!(first.len(), 1);
    assert_eq!(reader.buffered(), 20, "the fragment is held, not logged and thrown away");

    let second = drain(&mut reader, &both[cut..]).expect("the rest completes it");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].address, "Handle/7/Status/0");
    assert_eq!(reader.buffered(), 0);
}

#[test]
fn short_is_not_the_same_answer_as_wrong() {
    // The distinction `parse_pdu`'s single `Err` cannot make, and the one
    // that decides between waiting and dropping the connection.
    assert_eq!(
        frame_status(&RSP_MODEL_DESCRIPTION[..20]),
        FrameStatus::Incomplete,
        "a short frame must be waited on"
    );
    assert_eq!(
        frame_status(RSP_MODEL_DESCRIPTION),
        FrameStatus::Complete(RSP_MODEL_DESCRIPTION.len())
    );
    assert_eq!(frame_status(&[]), FrameStatus::Incomplete);

    let mut bad_sync = RSP_MODEL_DESCRIPTION.to_vec();
    bad_sync[0] = 0x3c;
    assert!(matches!(frame_status(&bad_sync), FrameStatus::Malformed(_)));
    assert!(
        matches!(frame_status(&bad_sync[..1]), FrameStatus::Malformed(_)),
        "one wrong byte is enough; it never becomes right"
    );

    let mut bad_type = RSP_MODEL_DESCRIPTION.to_vec();
    bad_type[7] = 0x09; // AES70-3 defines 0..=4
    assert!(matches!(frame_status(&bad_type), FrameStatus::Malformed(_)));

    let mut bad_size = RSP_MODEL_DESCRIPTION.to_vec();
    bad_size[3..7].copy_from_slice(&4u32.to_be_bytes()); // below the 9 it must be
    assert!(matches!(frame_status(&bad_size), FrameStatus::Malformed(_)));
}

#[test]
fn a_malformed_frame_does_not_swallow_the_good_one_ahead_of_it() {
    let mut stream = CMD_GET_MODEL_DESCRIPTION.to_vec();
    let mut bad = RSP_MODEL_DESCRIPTION.to_vec();
    bad[0] = 0x00; // not the SyncVal
    stream.extend_from_slice(&bad);

    let mut reader = Ocp1Reader::new();
    let mut events = Vec::new();
    let fault = reader.push(&stream, &mut events).expect_err("the second frame is refused");

    assert!(matches!(fault, ReaderFault::Malformed(_)));
    assert_eq!(events.len(), 1, "the frame that parsed is reported before the fault");
    assert_eq!(events[0].address, "ONO/1/Method/196614");
}

#[test]
fn a_peer_that_never_completes_a_frame_is_stalled_rather_than_unbounded() {
    // A legal `u32` PduSize announces sixteen mebibytes and the peer then
    // trickles. Nothing here is malformed, which is exactly why a cap and
    // not a validity check is what stops it.
    let mut header = vec![SYNC_VAL, 0x00, 0x01];
    header.extend_from_slice(&(16u32 * 1024 * 1024).to_be_bytes());
    header.push(0x03); // Response
    header.extend_from_slice(&1u16.to_be_bytes());
    assert_eq!(header.len(), FRAME_HEADER);

    let mut reader = Ocp1Reader::new();
    let mut events = Vec::new();
    reader
        .push(&header, &mut events)
        .expect("a header alone is merely incomplete");
    assert_eq!(reader.buffered(), FRAME_HEADER);

    let filler = vec![0u8; MAX_BUFFERED_BYTES];
    let fault = reader.push(&filler, &mut events).expect_err("the cap holds");

    assert!(matches!(fault, ReaderFault::Stalled(_)));
    assert!(events.is_empty(), "nothing was ever a whole frame");
}
