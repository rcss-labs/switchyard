//! Serves sample data on a socket so the app can be run and screenshotted without a real Core.
//! usage: switchyard-fake-core SOCKET_PATH [--no-connectors] [--empty]

use app_core::testing::{sample_data, FakeCore, FakeData};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().filter(|a| !a.starts_with('-')) else {
        eprintln!("usage: switchyard-fake-core SOCKET_PATH [--no-connectors] [--empty] [--unpriced MODEL] [--fail METHOD]");
        std::process::exit(2);
    };
    let flags: Vec<String> = args.collect();
    let mut data = if flags.iter().any(|f| f == "--empty") {
        let mut empty = FakeData::default();
        empty.connectors = Some(vec![]);
        empty
    } else {
        sample_data()
    };
    if flags.iter().any(|f| f == "--no-connectors") {
        data.connectors = None;
    }
    if let Some(pos) = flags.iter().position(|f| f == "--unpriced") {
        if let Some(model) = flags.get(pos + 1) {
            data.unpriced_models = Some(vec![model.clone()]);
        }
    }
    if flags.iter().any(|f| f == "--no-extensions") {
        data.extensions_supported = false;
    }
    if let Some(pos) = flags.iter().position(|f| f == "--fail") {
        if let Some(method) = flags.get(pos + 1) {
            data.failing_methods.push(method.clone());
        }
    }
    let core = FakeCore::start(&PathBuf::from(&path), data);
    eprintln!("fake core listening on {}", core.path().display());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
