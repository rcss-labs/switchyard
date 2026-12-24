import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The fixtures that Core's own tests use.
func contract<T: Decodable>(_ name: String, as type: T.Type = T.self, file: String = #filePath) throws -> T {
    var repo = URL(fileURLWithPath: file)
    for _ in 0..<5 { repo.deleteLastPathComponent() }
    return try CoreJSON.decoder.decode(T.self, from: Data(contentsOf: repo.appendingPathComponent("crates/core/tests/fixtures/\(name).json")))
}

/// A connected store against a fake Core with these instruments.
@MainActor func insightStore(_ offered: Set<String> = FakeInstruments.all, _ setUp: (FakeCoreServer) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
    let server = FakeCoreServer(socketPath: tempSocketPath())
    server.state.editInstruments { $0.offered = offered }
    server.state.directTerminalEnabled = true
    setUp(server)
    try server.start()
    let store = makeStore(server: server)
    store.start()
    #expect(await waitUntil { store.hasLoaded && store.instrumentsKnown })
    return (server, store)
}

extension FakeCoreServer {
    func calls(_ method: String) -> [String] { state.instrumentCalls.filter { $0 == method || $0.hasPrefix(method + " ") } }
}
