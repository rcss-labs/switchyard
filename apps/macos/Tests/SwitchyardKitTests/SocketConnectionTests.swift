import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

struct SocketConnectionTests {
    /// The system gives the number of a closed descriptor to the next socket at once. A thread that still
    /// used the old number took the new connection's bytes, and its request was never answered.
    @Test func aClosedConnectionTakesNothingFromTheNextOne() async {
        let unanswered = await withTaskGroup(of: Int.self) { group in
            for _ in 0..<4 {
                group.addTask {
                    var unanswered = 0
                    for _ in 0..<100 {
                        let old = FakeCoreServer(socketPath: tempSocketPath()); try? old.start()
                        let closed = try? SocketConnection.connect(path: old.socketPath)
                        old.stop(); closed?.close()
                        let server = FakeCoreServer(socketPath: tempSocketPath()); try? server.start()
                        defer { server.stop() }
                        guard let connection = try? SocketConnection.connect(path: server.socketPath) else { unanswered += 1; continue }
                        try? connection.send(Data(#"{"jsonrpc":"2.0","id":1,"method":"system.ping"}"#.utf8))
                        if await connection.lines.first(timeout: .seconds(2), where: { _ in true }) == nil { unanswered += 1 }
                        connection.close()
                    }
                    return unanswered
                }
            }
            return await group.reduce(0, +)
        }
        #expect(unanswered == 0)
    }
}
