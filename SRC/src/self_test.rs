// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! aes70's self test — the OCP.1 reader still reads frames off a real wire.
//!
//! Owns: the checks THIS crate can make about itself, and nothing about how
//! they are asked for. The contract in `apkaudio_contracts::self_test` owns the
//! two inputs, the withdrawal they perform and the words the answer may carry;
//! this file owns what is actually true.
//!
//! THE FRAMES HERE ARE CAPTURED, AND THAT IS THE WHOLE POINT. This file used
//! to build its own PDU by hand, to the same eight-byte header the parser
//! read, so the check passed for the crate's life while the parser could not
//! read a conformant device — a codec bug shared by both ends cancels out. Do
//! not replace a captured frame with a hand-written one. PLAN-662.01.
//!
//! WHY IT IS A PLAIN FUNCTION AND NOT A BUS LOOP
//!
//! The check does not own the bus: since PLAN-3316.01 the plugin's own
//! container answers `selftest_run` for this module through apk-plugin-runner
//! (DISCOVERY.Engine/SRC/RUNNER), which calls the door below. A function over
//! the crate's own machinery is runnable by that runner, by `cargo test`, and
//! by a person at a terminal, and none of the three needs a broker to be up.
//! PLAN-459.01.
//!
//! WHAT A CHECK HERE MAY DO
//!
//! At [`Depth::Own`], nothing that leaves the process: no socket, no file
//! outside what is baked in at compile time, no clock it does not control.
//! Anything that reaches the host or the network is [`Depth::Device`], and the
//! contract records it as `skipped` when the run did not ask for it — so a
//! check filed at the wrong depth is caught rather than quietly performed.

use apkaudio_contracts::self_test::{Check, Depth, Report};

pub(crate) mod wire_checks;

/// The topic segment this crate owns — the `{proto}` in
/// `APK.audio/System/Protocols/{proto}/…`, and the name its report is filed
/// under. It must match the section in `config.ini`, which is what
/// `config_section_still_names_this_module` below asserts.
pub const MODULE: &str = "aes70";

/// This crate's `config.ini`, baked in at compile time — the crate's one copy.
///
/// Read from the binary rather than from disk because a self test must not
/// depend on the working directory it was launched from — the plugin image
/// holds binaries, not this source tree, and a check that passed at a terminal
/// and failed in the container would be worse than no check.
///
/// It was a second `include_str!` of the same file until PLAN-836.01 gave the
/// running agent the address this file grades it at. One include, one parse
/// (`crate::configured_target`), one address.
const CONFIG_INI: &str = crate::CONFIG_INI;

/// Everything this crate can prove about itself at `depth`.
pub fn self_test(depth: Depth) -> Report {
    let mut report = Report::new(MODULE, depth);

    // Every crate answers these two. The first proves this crate can address
    // its own mailbox at all; the second proves the name it addresses it with
    // is the one the config walk publishes it under.
    report.record(Check::from_result(
        "landing_spots_build",
        Depth::Own,
        "both inputs and all three readbacks address a legal topic",
        landing_spots(),
    ));
    report.record(Check::from_result(
        "config_section_still_names_this_module",
        Depth::Own,
        "config.ini declares this module under the name the bus knows it by",
        config_declares_module(),
    ));

    // THREE OCP.1 FRAMES, AND NOT ONE OF THEM WAS WRITTEN BY HAND.
    //
    // The constant this replaced was built here, in this file, to the same
    // eight-byte header `parse_pdu` read -- no SyncVal, no PduType -- so the
    // check was green for the crate's whole life while the parser could not
    // read a conformant device. A codec bug shared by both ends cancels out.
    // PLAN-662.01, and the provenance of every byte is in `crate::test_fixtures`.

    // CommandRrq, GetModelDescription on OcaDeviceManager (ONo 1), methodID
    // {3, 6}, handle 7. Encoded by the vendored upstream aes70py.
    const COMMAND: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x11, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x01, 0x00, 0x03,
        0x00, 0x06, 0x00,
    ];

    // The answer to it, off a TCP socket from aes70_device.py: handle 7,
    // OCASTATUS_OK, one parameter of 33 bytes holding three OcaStrings.
    const RESPONSE: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x34, 0x03, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x2b, 0x00, 0x00, 0x00, 0x07, 0x00, 0x01, 0x00, 0x09, 0x41, 0x50,
        0x4b, 0x2e, 0x61, 0x75, 0x64, 0x69, 0x6f, 0x00, 0x0d, 0x42, 0x65, 0x6e,
        0x63, 0x68, 0x20, 0x46, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x00, 0x05,
        0x31, 0x2e, 0x30, 0x2e, 0x30,
    ];

    report.record(Check::from_result(
        "an_ocp1_command_frame_round_trips_to_its_object_and_method",
        Depth::Own,
        "object 1, method 0x00030006, read out of a 27-byte captured CommandRrq",
        wire_checks::parse_command(COMMAND, 1, 0x0003_0006),
    ));
    report.record(Check::from_result(
        "an_ocp1_response_frame_round_trips_to_its_handle_and_status",
        Depth::Own,
        "handle 7, status 0, 33 parameter bytes, out of a 53-byte captured Response",
        wire_checks::parse_response(RESPONSE, 7, 0, 33),
    ));
    report.record(Check::from_result(
        "a_frame_whose_sync_byte_is_wrong_is_refused",
        Depth::Own,
        "the same two frames, with byte 0 corrupted, are rejected rather than parsed",
        sync_byte_is_enforced(COMMAND, RESPONSE),
    ));

    // Depth::Device. The tier this crate declared and never used: every check
    // above grades the reader against bytes that are already in the binary, so
    // none of them can notice the day a device stops agreeing with them. This
    // one asks. `report.record` files it as `skipped` when the run did not ask
    // for Device depth, so it costs a self-depth run nothing. PLAN-662.01.
    report.record(Check::from_result(
        "a_live_device_answers_and_this_crate_reads_the_answer",
        Depth::Device,
        "GetModelDescription round-tripped against the configured OCP.1 target",
        if depth.covers(Depth::Device) {
            device_answers_ocp1()
        } else {
            Ok(())
        },
    ));

    report
}

/// Ask the configured device for its model description, and read what it says.
///
/// A `Depth::Device` check, so it opens a socket -- which is exactly why it is
/// filed at that depth and never runs at `Depth::Own`. It uses this crate's own
/// reader on the answer: nothing here re-implements the parse, because a check
/// that decoded the response by hand would grade a second parser and not this
/// one.
///
/// It fails when the device is absent rather than skipping. Depth::Device was
/// ASKED for; "nothing answered" is the finding, not a reason to be quiet.
fn device_answers_ocp1() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;

    // The address the bridge actually dials — `config.ini` with the
    // APK_AES70_HOST / APK_AES70_PORT override applied, through the same
    // `crate::target` the binary calls. A Device check aimed anywhere else
    // would certify something nobody is talking to. LOOSE-aes70-self-test.
    let (host, port) = crate::target()?;
    let address = format!("{host}:{port}");
    let resolved = address
        .to_socket_addrs()
        .map_err(|e| format!("{address} does not resolve: {e}"))?
        .next()
        .ok_or_else(|| format!("{address} resolved to nothing"))?;

    let timeout = Duration::from_secs(2);
    let mut stream = TcpStream::connect_timeout(&resolved, timeout)
        .map_err(|e| format!("nothing answered OCP.1 at {address}: {e}"))?;
    stream.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(timeout)).map_err(|e| e.to_string())?;

    // GetModelDescription on OcaDeviceManager (ONo 1), methodID {3, 6}.
    let handle = 0x7A5E_0001;
    stream
        .write_all(&crate::encode_command_rrq(handle, 1, 0x0003_0006, &[]))
        .map_err(|e| format!("could not send a command to {address}: {e}"))?;

    let mut buf = [0u8; 4096];
    let read = stream
        .read(&mut buf)
        .map_err(|e| format!("{address} accepted a command and answered nothing: {e}"))?;
    if read == 0 {
        return Err(format!("{address} closed the connection without answering"));
    }

    let (_, pdu) = crate::parse_pdu(&buf[..read])
        .map_err(|e| format!("{address} answered {read} bytes this crate cannot read: {e:?}"))?;

    match pdu.messages.first() {
        Some(crate::OcaMessage::Response { handle: got, .. }) if *got == handle => Ok(()),
        Some(crate::OcaMessage::Response { handle: got, .. }) => Err(format!(
            "the response carried handle {got:#x}, not the {handle:#x} that was asked"
        )),
        Some(_) => Err(format!(
            "{address} answered with a {} rather than a response",
            pdu.pdu_type.as_str()
        )),
        None => Err(format!("{address} answered an empty {} PDU", pdu.pdu_type.as_str())),
    }
}

/// Neither frame parses once its SyncVal is gone.
///
/// Checked against frames this crate DOES parse, so the corrupted byte is the
/// only thing that can account for the refusal. "Rejected" would otherwise be
/// satisfied by a parser that merely ran off the end of the buffer -- which is
/// exactly what the eight-byte reader did, and why it looked like it was
/// checking something.
fn sync_byte_is_enforced(command: &[u8], response: &[u8]) -> Result<(), String> {
    wire_checks::sync_is_enforced(command)?;
    wire_checks::sync_is_enforced(response)
}

/// The four self-test topics, built. An error here is a module name that
/// stopped being a legal topic segment — which would silently detach this
/// crate from its own mailbox rather than fail anywhere visible.
fn landing_spots() -> Result<(), String> {
    use apkaudio_contracts::self_test as st;
    st::engage_topic(MODULE).map_err(|e| format!("{e:?}"))?;
    st::run_topic(MODULE).map_err(|e| format!("{e:?}"))?;
    apkaudio_contracts::baremetal_io::module_incoming(MODULE, st::LEAF_RESULT)
        .map_err(|e| format!("{e:?}"))?;
    apkaudio_contracts::baremetal_io::module_incoming(MODULE, st::LEAF_REPORT)
        .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Does `config.ini` open with `[aes70]`?
///
/// The drift this catches is quiet and total: apk-plugin-runner publishes this
/// crate's compiled-in `config.ini` retained under the section's own name
/// (`publish_config` in DISCOVERY.Engine/SRC/RUNNER/src/lib.rs). A section renamed without its crate puts this agent's
/// configuration on the bus under a name nothing reads, and every display goes
/// on showing the last good copy.
fn config_declares_module() -> Result<(), String> {
    let wanted = format!("[{MODULE}]");
    if CONFIG_INI.lines().any(|line| line.trim() == wanted) {
        Ok(())
    } else {
        Err(format!("config.ini does not declare {wanted}"))
    }
}

/// The same self test, across a workspace boundary.
///
/// The supervisor that collects these lives in the `Core` workspace, which has
/// its OWN lockfile and shares one `target/` with this one. A `Report` handed
/// across that line is only the same type while the two locks agree everywhere
/// below `apkaudio-contracts`, and when they stop agreeing the compiler says so
/// in a message that names neither the lockfile nor the workspace. So the
/// boundary is a serialization boundary and this is the only door through it:
/// a depth word in, JSON out, nothing but `&str` and `String` crossing.
pub fn self_test_json(depth_word: &str) -> String {
    apkaudio_contracts::self_test::run_as_json(MODULE, depth_word, self_test)
}

#[cfg(test)]
mod tests {
    use super::*;
    use apkaudio_contracts::self_test::Verdict;

    /// The self test passes against the crate it is part of. If this fails,
    /// the crate is broken — which is the entire point of it existing.
    #[test]
    fn the_self_test_passes_against_this_build() {
        let report = self_test(Depth::Own);
        assert_eq!(report.verdict(), Verdict::Pass, "{}", report.headline());
    }

    /// A run that did not ask for the hardware does not touch it. Every check
    /// filed at `Depth::Device` comes back `skipped`, by the contract rather
    /// than by this crate remembering to skip it.
    #[test]
    fn a_self_depth_run_reaches_no_hardware() {
        let report = self_test(Depth::Own);
        for check in report.checks() {
            if check.depth == Depth::Device {
                assert_eq!(
                    check.outcome,
                    apkaudio_contracts::self_test::Outcome::Skipped,
                    "{} ran at self depth",
                    check.name
                );
            }
        }
    }

    /// The Device check aims at the address `config.ini` declares, and that
    /// address is the one the orchestrator launches the agent on. Two numbers
    /// here would mean a self test certifying something nobody is talking to.
    ///
    /// It says "the one the orchestrator launches the agent on" and that only
    /// became true in PLAN-836.01, when `bridges.rs` stopped carrying the pair
    /// as literals. `crate::configured_target` is now the single parse both
    /// sides read, which is why this asserts against it rather than a local one.
    #[test]
    fn the_device_check_reads_its_target_out_of_the_config() {
        assert_eq!(
            crate::configured_target(),
            Ok(("127.0.0.1".to_string(), 50014))
        );
    }

    /// The name this crate files its report under is the name the bus knows it
    /// by. A crate reporting under a name nothing subscribes to is a self test
    /// that passes into the void.
    #[test]
    fn the_module_name_is_a_legal_topic_segment() {
        assert!(apkaudio_contracts::topics::is_segment(MODULE));
        assert_eq!(landing_spots(), Ok(()));
    }

    /// The door the supervisor uses answers the same thing the typed function
    /// does. Two answers to one question is the failure a second entry point
    /// invites, so the two are tied together here rather than trusted.
    #[test]
    fn the_json_door_answers_what_the_typed_one_does() {
        let typed = self_test(Depth::Own);
        let parsed = apkaudio_contracts::self_test::Report::from_json(&self_test_json("self"))
            .expect("the door emits a report this crate can read back");
        assert_eq!(parsed.verdict(), typed.verdict());
        assert_eq!(parsed.counts(), typed.counts());
        assert_eq!(parsed.headline(), typed.headline());
    }
}

