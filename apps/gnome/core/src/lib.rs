//! GTK-free half of the Switchyard GNOME app: the socket client, the state, the view models and
//! the form rules. Everything here is tested against a fake Core, without a display.

pub mod api_types;
pub mod client;
pub mod controller;
pub mod error;
pub mod extensions;
pub mod forms;
pub mod markdown;
pub mod secret;
pub mod state;
pub mod testing;
pub mod viewmodel;
pub mod viewstate;

pub use error::{RpcError, RpcResult};
pub use secret::Secret;
