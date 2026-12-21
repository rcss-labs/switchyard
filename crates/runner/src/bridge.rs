//! `switchyard-runner bridge`: copies stdin/stdout to the Runner's control socket so an
//! `ssh host switchyard-runner bridge` channel becomes the Core link.

use std::path::Path;
use tokio::io::{self, AsyncWriteExt};
use tokio::net::UnixStream;

pub async fn run(control_socket: &Path) -> std::io::Result<()> {
    let stream = UnixStream::connect(control_socket).await?;
    let (mut sock_r, mut sock_w) = stream.into_split();
    let mut stdin = io::stdin();
    let mut stdout = io::stdout();
    let up = async {
        let r = io::copy(&mut stdin, &mut sock_w).await;
        let _ = sock_w.shutdown().await;
        r
    };
    let down = async {
        let r = io::copy(&mut sock_r, &mut stdout).await;
        let _ = stdout.flush().await;
        r
    };
    // Either direction ending ends the bridge; the link is useless half-open.
    tokio::select! {
        r = up => r.map(|_| ()),
        r = down => r.map(|_| ()),
    }
}
