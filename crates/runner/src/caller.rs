//! Whether whoever made the call that is being served still waits for its answer. A call that is
//! held until something happens ends when nobody does, on a local socket and across a link alike.

use std::future::Future;
use tokio::sync::watch;

tokio::task_local! {
    static HERE: watch::Receiver<()>;
}

/// Serves `call` for a caller who is there as long as the sender of `here` is.
pub async fn serve<F: Future>(here: watch::Receiver<()>, call: F) -> F::Output {
    HERE.scope(here, call).await
}

/// Resolves when the caller of the current call is gone; never, outside [`serve`].
pub async fn gone() {
    match HERE.try_with(Clone::clone) {
        Ok(mut here) => while here.changed().await.is_ok() {},
        Err(_) => std::future::pending().await,
    }
}

pub fn is_gone() -> bool {
    HERE.try_with(|here| here.has_changed().is_err())
        .unwrap_or(false)
}
