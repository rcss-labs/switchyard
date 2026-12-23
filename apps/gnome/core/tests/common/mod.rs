#![allow(dead_code)]
use app_core::client::ClientConfig;
use app_core::controller::{Change, Controller};
use app_core::state::{AppState, Connection};
use app_core::testing::{FakeCore, FakeData};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub core: FakeCore,
    pub controller: Controller,
}

pub fn rig(data: FakeData) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("core.sock"), data);
    let mut config = ClientConfig::new(core.path());
    config.initial_delay = Duration::from_millis(30);
    config.max_delay = Duration::from_millis(100);
    let controller = Controller::new(config);
    Rig {
        dir,
        core,
        controller,
    }
}

pub fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

pub fn wait_for_state(c: &Controller, what: &str, mut f: impl FnMut(&AppState) -> bool) {
    wait_until(what, || f(&c.snapshot()));
}

pub fn connected(c: &Controller) -> bool {
    matches!(c.snapshot().connection, Connection::Connected { .. })
}

/// Waits until the first full load finished.
pub fn start_and_load(rig: &Rig) {
    rig.controller.start();
    wait_for_state(&rig.controller, "initial load", |s| {
        s.is_connected()
            && s.loaded_once
            && s.settings.is_some()
            && s.usage.is_some()
            && !s.hosts.is_empty()
    });
}

pub fn collect_changes(c: &Controller) -> mpsc::Receiver<Change> {
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    c.set_listener(Arc::new(move |change| {
        let _ = tx.lock().unwrap().send(change);
    }));
    rx
}

pub fn blocking<T: Send + 'static>(
    start: impl FnOnce(Box<dyn FnOnce(app_core::RpcResult<T>) + Send>),
) -> app_core::RpcResult<T> {
    let (tx, rx) = mpsc::channel();
    start(Box::new(move |r| {
        let _ = tx.send(r);
    }));
    rx.recv_timeout(Duration::from_secs(5))
        .expect("call finished")
}
