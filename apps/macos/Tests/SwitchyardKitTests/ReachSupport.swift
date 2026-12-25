import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// A connected store whose Core has the timeline, tunnels and the log reader.
@MainActor func reachStore(_ offered: Set<String> = ["timeline", "tunnels", "logs"],
                           _ prepare: (FakeCoreServer) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore, RecordingTerminal) {
    let server = FakeCoreServer(socketPath: tempSocketPath())
    server.state.reach.offered = offered
    prepare(server)
    try server.start()
    let store = makeStore(server: server)
    let terminal = RecordingTerminal()
    store.questions.terminal = { _ in terminal }
    store.start()
    #expect(await waitUntil { store.hasLoaded })
    if !offered.isEmpty { #expect(await waitUntil { store.timeline.supported || store.tunnels.supported || store.logReader.supported }) }
    return (server, store, terminal)
}
