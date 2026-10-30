// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! A real TcpListener driven at the agent, and the config-target test.

use tokio::sync::mpsc;

use crate::{configured_target, Aes70Agent, SessionEnd};

// ------------------------------------------------- the agent reconnects
//
// These three drive a REAL TcpListener rather than a mock, because what is
// being asserted is that a socket which ends comes back — and a mock of a
// socket is a mock of exactly the thing in question. The listener binds
// port 0 and asks the kernel which port it got, so the suite never collides
// with the bench fixture on 50014 and never needs one running.

/// The close condition of PLAN-836.01.
///
/// A listener accepts, sends one byte that can never begin a frame, and
/// closes. `Aes70Agent::start` returned `Ok(())` at exactly that point
/// before this plan and the bridge was silent for the life of the process,
/// so a SECOND accept is the whole assertion. The malformed byte is `0xFF`
/// because `frame_status` refuses a SyncVal that is not `0x3B` on sight —
/// one byte, with nothing to wait for.
#[tokio::test]
async fn a_malformed_frame_drops_the_connection_and_the_agent_comes_back() {
    use tokio::io::AsyncWriteExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    // `_rx` is BOUND, not dropped into `_`: the supervisor stops when the
    // channel has no receiver, so a dropped one would end the test by
    // passing it for the wrong reason.
    let (tx, _rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port);
    let supervisor = tokio::spawn(async move { agent.start(tx).await });

    for attempt in ["first", "second"] {
        let accepted =
            tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                .await
                .unwrap_or_else(|_| {
                    panic!("the agent did not connect a {attempt} time — nothing reconnects it")
                });
        let (mut socket, _) = accepted.unwrap();
        socket.write_all(&[0xFF]).await.unwrap();
        socket.shutdown().await.unwrap();
    }

    supervisor.abort();
}

/// THE FIFTH ENDING, WHICH IS NOT AN ENDING: a peer that accepts and then
/// says nothing at all.
///
/// The listener below accepts and holds the socket — it does not write, and
/// it does not close. Before PLAN-836.02 `read` never resolved against
/// that, so the session stayed open for ever, the supervisor stayed parked
/// on the await, and the bridge published nothing while `start` was doing
/// exactly what it had been asked to do. The assertion is that the session
/// ENDS, and ends as `Idle` rather than as a transport error — the socket
/// is fine, which is the whole finding.
///
/// ITS OWN OUTER TIMEOUT, and that is not belt-and-braces: a regression
/// here does not fail, it HANGS, and a suite that wedges is worse than one
/// that goes red. The outer bound is twenty times the inner deadline.
#[tokio::test]
async fn a_peer_that_accepts_and_says_nothing_ends_the_session_as_idle() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let idle = std::time::Duration::from_millis(150);
    // The accepted socket is HELD by the spawned task rather than returned
    // and dropped: dropping it would close the connection, which is the
    // case the test above already covers and the opposite of this one.
    let held = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        drop(socket);
    });

    let (tx, _rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port).with_idle_timeout(idle);
    let session = tokio::time::timeout(idle * 20, agent.session(&tx))
        .await
        .expect("the session never ended — a silent peer still holds the bridge open")
        .expect("the connect itself failed");

    assert!(
        matches!(session.end, SessionEnd::Idle(after) if after == idle),
        "a silent peer was reported as {:?} rather than as Idle",
        session.end,
    );
    assert_eq!(session.delivered, 0, "nothing was ever sent, so nothing may be delivered");

    held.abort();
}

/// And the supervisor treats it as a reason to reconnect, like the other
/// four — a wedged device must be dropped AND picked up again, or the fix
/// trades a hang for a silence.
#[tokio::test]
async fn a_silent_peer_is_dropped_and_reconnected_to() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (tx, _rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port)
        .with_idle_timeout(std::time::Duration::from_millis(100));
    let supervisor = tokio::spawn(async move { agent.start(tx).await });

    // Every accepted socket is kept, so the agent is never given an ending
    // it already handles: each connection stays open and silent until the
    // deadline drops it.
    let mut open = Vec::new();
    for attempt in ["first", "second"] {
        let accepted =
            tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                .await
                .unwrap_or_else(|_| {
                    panic!("the agent did not connect a {attempt} time — a silent peer still \
                            holds it")
                });
        open.push(accepted.unwrap().0);
    }

    supervisor.abort();
}

/// A remote that closes cleanly is the other permanent exit, and the
/// ordinary one: a device reboots and sends `read` a zero.
#[tokio::test]
async fn a_remote_that_closes_cleanly_is_reconnected_to() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (tx, _rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port);
    let supervisor = tokio::spawn(async move { agent.start(tx).await });

    for attempt in ["first", "second"] {
        let accepted =
            tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                .await
                .unwrap_or_else(|_| {
                    panic!("the agent did not connect a {attempt} time after a clean close")
                });
        // Dropping the accepted socket IS the clean close.
        drop(accepted.unwrap());
    }

    supervisor.abort();
}

/// The one ending that must NOT reconnect: nobody is listening.
///
/// Without this the supervisor is an infinite loop against a dead consumer,
/// which is a worse defect than the one it was written to fix — the process
/// would beat on the device for ever after the bridge that wanted the
/// events had gone.
#[tokio::test]
async fn a_dropped_receiver_stops_the_supervisor_rather_than_reconnecting() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (tx, rx) = mpsc::channel(16);
    drop(rx);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port);

    tokio::time::timeout(std::time::Duration::from_secs(5), agent.start(tx))
        .await
        .expect("start must return when the event channel has no receiver");
}

/// The close condition of PLAN-1019.01: a paced async retry YIELDS THE
/// WORKER rather than blocking it.
///
/// It is filed here and not in `apkaudio-contracts` because that crate's
/// Cargo.toml bans `tokio`, so it cannot host a test that awaits — which is
/// the same rule that made `broker_backoff::wait_out` take its timer as an
/// argument instead of naming one.
///
/// TWO TASKS ON A SINGLE-THREADED RUNTIME, which `#[tokio::test]` is by
/// default. One backs off through the shared driver; the other must still
/// be making progress while it does. With `broker_backoff::step`'s
/// `std::thread::sleep` in that position the ticker below is never polled
/// at all — the worker is held — and the count is zero. That is the defect
/// this driver exists to make unrepeatable, and it is why an agent must not
/// reach for `step` or `drain` from a `tokio::spawn`.
#[tokio::test]
async fn a_paced_async_retry_yields_the_worker_instead_of_blocking_it() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let ticks = Arc::new(AtomicUsize::new(0));
    let counter = ticks.clone();
    let ticker = tokio::spawn(async move {
        loop {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    });

    let mut backoff = apkaudio_contracts::broker_backoff::Backoff::new();
    // The transient curve, not the refusal one: 250 ms of real time is
    // enough to prove the point and 2 s is not worth spending on it.
    let retry = backoff.on_failure(false);
    assert_eq!(retry.wait, apkaudio_contracts::broker_backoff::TRANSIENT_FIRST);

    let started = std::time::Instant::now();
    apkaudio_contracts::broker_backoff::wait_out(&retry, tokio::time::sleep).await;
    assert!(
        started.elapsed() >= retry.wait,
        "the driver returned in {:?} — it did not pace the retry at all",
        started.elapsed()
    );

    let seen = ticks.load(Ordering::SeqCst);
    ticker.abort();
    assert!(
        seen > 1,
        "the paced retry blocked the worker: the other task on this runtime ran {seen} time(s)"
    );
}

/// The address the agent runs at and the address its Device self test
/// grades it at are one string, and it is in `config.ini`.
///
/// The orchestrator carried `"127.0.0.1"` and `50014` as literals at the
/// call site; this is the assertion that nobody puts them back.
#[test]
fn the_agent_takes_its_target_from_config_ini() {
    let (host, port) = configured_target().expect("config.ini declares host and port");
    let agent = Aes70Agent::from_config().expect("the agent builds from config.ini");
    assert_eq!(agent.target_ip, host);
    assert_eq!(agent.target_port, port);
}

// ------------------------------------------- the session opens a conversation
//
// LOOSE-aes70-agent: the bridge only listened, so a device that speaks only
// after negotiation said nothing and the idle deadline dropped it every 30 s.

/// Read exactly `n` bytes from the peer side, or fail the test after 5 s.
async fn read_exactly(socket: &mut tokio::net::TcpStream, n: usize) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut got = vec![0u8; n];
    tokio::time::timeout(std::time::Duration::from_secs(5), socket.read_exact(&mut got))
        .await
        .expect("the agent did not send what it should have")
        .expect("read failed");
    got
}

/// On connect the agent announces its heartbeat, then asks for
/// AddSubscription2 on every configured object, handles from 1 — the exact
/// bytes upstream aes70py would send.
#[tokio::test]
async fn the_session_opens_with_a_keepalive_and_subscriptions() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, _rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port)
        .with_negotiation(Some(std::time::Duration::from_secs(5)), vec![1, 100]);
    let session = tokio::spawn(async move { agent.session(&tx).await });

    let (mut socket, _) = listener.accept().await.unwrap();
    let keepalive = crate::encode_keepalive(std::time::Duration::from_secs(5));
    assert_eq!(read_exactly(&mut socket, keepalive.len()).await, keepalive);
    for (handle, ono) in [(1, 1), (2, 100)] {
        let want = crate::encode_add_subscription2(handle, ono);
        assert_eq!(read_exactly(&mut socket, want.len()).await, want, "subscription to ONo {ono}");
    }
    session.abort();
}

/// A device that refuses AddSubscription2 (an AES70-2015 device answers
/// NotImplemented) is asked once more in the older AddSubscription form.
#[tokio::test]
async fn a_refused_subscription2_is_retried_as_addsubscription() {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = mpsc::channel(16);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port).with_negotiation(None, vec![100]);
    let session = tokio::spawn(async move { agent.session(&tx).await });

    let (mut socket, _) = listener.accept().await.unwrap();
    let v2 = crate::encode_add_subscription2(1, 100);
    assert_eq!(read_exactly(&mut socket, v2.len()).await, v2);
    // Response, handle 1, status 8 (NotImplemented), no parameters.
    let refusal = [
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x13, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0a,
        0x00, 0x00, 0x00, 0x01, 0x08, 0x00,
    ];
    socket.write_all(&refusal).await.unwrap();
    let v1 = crate::encode_add_subscription(2, 100);
    assert_eq!(read_exactly(&mut socket, v1.len()).await, v1);
    // The refusal still reaches the bus as the Response it was.
    let event = rx.recv().await.unwrap();
    assert_eq!(event.address, "Handle/1/Status/8");
    session.abort();
}

/// A device that only answers KeepAlives — the negotiated-but-quiet case —
/// keeps the session alive well past the idle deadline, because the agent's
/// own heartbeat draws one out of it each interval.
#[tokio::test]
async fn a_device_that_only_echoes_keepalives_is_not_idle() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let idle = std::time::Duration::from_millis(300);
    let (tx, _rx) = mpsc::channel(64);
    let agent = Aes70Agent::new("127.0.0.1".to_string(), port)
        .with_idle_timeout(idle)
        .with_negotiation(Some(std::time::Duration::from_millis(100)), vec![]);
    let session = tokio::spawn(async move { agent.session(&tx).await });

    let (mut socket, _) = listener.accept().await.unwrap();
    // Echo every KeepAlive (14 bytes: 100 ms is not whole seconds) — what
    // aes70_device.py does — for five idle windows.
    let echo = tokio::spawn(async move {
        let mut frame = [0u8; 14];
        loop {
            if socket.read_exact(&mut frame).await.is_err() {
                return;
            }
            if socket.write_all(&frame).await.is_err() {
                return;
            }
        }
    });
    tokio::time::sleep(idle * 5).await;
    assert!(!session.is_finished(), "the session ended although the device answered every KeepAlive");
    session.abort();
    echo.abort();
}
