use std::net::TcpListener;
use switchyard_workspace::running::listeners;

#[test]
fn a_listening_socket_of_a_process_is_found() {
    let local = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = TcpListener::bind("0.0.0.0:0").unwrap();
    let six = TcpListener::bind("[::1]:0").unwrap();
    let _connected = std::net::TcpStream::connect(local.local_addr().unwrap()).unwrap();
    let found = listeners(std::process::id());
    let of = |listener: &TcpListener| {
        let port = listener.local_addr().unwrap().port();
        found
            .iter()
            .filter(|p| p.port == port)
            .map(|p| (p.address.as_str(), p.open_to_network))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&local), [("127.0.0.1", false)], "{found:?}");
    assert_eq!(of(&open), [("0.0.0.0", true)], "{found:?}");
    assert_eq!(of(&six), [("::1", false)], "{found:?}");
    // The other end of the connection does not listen.
    assert_eq!(found.len(), 3, "{found:?}");
}
