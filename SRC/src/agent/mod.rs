// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The agent value: where it points and how long a peer may be silent.

use std::time::Duration;

use crate::{configured_idle_timeout, configured_keepalive, configured_subscriptions, target};

mod session;
mod supervisor;

#[cfg(test)]
mod tests;

pub use session::{Session, SessionEnd};

pub struct Aes70Agent {
    pub target_ip: String,
    pub target_port: u16,
    /// How long the peer may be silent before `session` ends as `Idle` — see
    /// `configured_idle_timeout`. A field rather than a call inside the read
    /// loop so a test can stand up a silent listener and not wait 30 s for it.
    pub idle_timeout: Duration,
    /// The KeepAlive heartbeat announced on connect and re-sent on that
    /// interval (`configured_keepalive`); `None` sends none.
    pub keepalive: Option<Duration>,
    /// The ONos whose PropertyChanged event is subscribed to on connect
    /// (`configured_subscriptions`).
    pub subscribe: Vec<u32>,
}

impl Aes70Agent {
    pub fn new(target_ip: String, target_port: u16) -> Self {
        Self {
            target_ip,
            target_port,
            idle_timeout: configured_idle_timeout(),
            keepalive: configured_keepalive(),
            subscribe: configured_subscriptions(),
        }
    }

    /// The same agent, with the silence deadline overridden.
    ///
    /// For tests and for nothing else so far: a silent-peer case that waited
    /// the configured 30 s would be a suite nobody runs. The configured value
    /// stays the only one any caller in the tree uses.
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    /// The same agent, with the session's opening overridden — for tests.
    pub fn with_negotiation(mut self, keepalive: Option<Duration>, subscribe: Vec<u32>) -> Self {
        self.keepalive = keepalive;
        self.subscribe = subscribe;
        self
    }

    /// The agent pointed at `target()`: `config.ini`, with the environment's
    /// `APK_AES70_HOST` / `APK_AES70_PORT` applied.
    pub fn from_config() -> Result<Self, String> {
        let (host, port) = target()?;
        Ok(Self::new(host, port))
    }
}
