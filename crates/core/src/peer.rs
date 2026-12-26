//! Who is at the other end of the call being served: the process the kernel names for its
//! connection. A call that does not come from a connection of this Core is `Inside`.

use std::future::Future;

tokio::task_local! {
    static PEER: Peer;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// Core itself, outside any served connection.
    Inside,
    /// A local connection whose process the kernel named.
    Process(u32),
    /// A local connection whose process could not be named.
    Unknown,
}

/// Serves `call` for a caller that is `pid` (`None` when the kernel did not say).
pub async fn serve<F: Future>(pid: Option<u32>, call: F) -> F::Output {
    let peer = match pid {
        Some(pid) => Peer::Process(pid),
        None => Peer::Unknown,
    };
    PEER.scope(peer, call).await
}

pub fn current() -> Peer {
    PEER.try_with(|peer| *peer).unwrap_or(Peer::Inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn outside_a_connection_the_peer_is_inside() {
        assert_eq!(current(), Peer::Inside);
    }

    #[tokio::test]
    async fn a_connection_gives_its_process() {
        assert_eq!(serve(Some(7), async { current() }).await, Peer::Process(7));
    }
}
