import Foundation
import SwitchyardKit

/// docs/api.md, "Telemetry", in the fake Core: the answers of a Core that has not sent anything yet. The setting is kept
/// with the other settings. A test sets what another answer should be.
public final class FakeTelemetry: @unchecked Sendable {
    private let lock = NSLock()
    /// false: a Core without the capability.
    private var _offered = false
    private var _tested = TelemetryTested(ok: true, answer: "200 {}")
    private var _body = "{\"resourceMetrics\":[]}"
    private var _status: JSONValue?

    var offered: Bool {
        get { lock.withLock { _offered } }
        set { lock.withLock { _offered = newValue } }
    }
    public var tested: TelemetryTested {
        get { lock.withLock { _tested } }
        set { lock.withLock { _tested = newValue } }
    }
    public var body: String {
        get { lock.withLock { _body } }
        set { lock.withLock { _body = newValue } }
    }
    /// The whole answer of `telemetry.status`; nil: off or ok, as the switch is.
    public var status: JSONValue? {
        get { lock.withLock { _status } }
        set { lock.withLock { _status = newValue } }
    }

    /// The answer, or nil for what the rest of the fake handles.
    func handle(_ method: String, _ params: JSONValue, _ state: FakeCoreState) throws -> JSONValue? {
        guard offered else { return nil }
        switch method {
        case "system.ping":
            guard case .object(var answer) = try state.handle(method: method, params: params) else { return nil }
            var capabilities: [JSONValue] = []
            if case .array(let others)? = answer["capabilities"] { capabilities = others }
            answer["capabilities"] = .array(capabilities + [.string(Capabilities.telemetry)])
            return .object(answer)
        case "settings.save":
            // Like Core: an address is `https` or `http` to this computer. One that is stored already does not keep
            // telemetry from being switched off. What passes is saved with the other settings.
            guard let sent = params["settings"]?["telemetry"] else { return nil }
            let new = try CoreJSON.decoder.decode(TelemetrySettings.self, from: try CoreJSON.encoder.encode(sent))
            let kept = !new.on && new.endpoint == state.lock.withLock({ state.settings.telemetry?.endpoint })
            if !kept, !Self.allowed(new.endpoint) { throw RPCFailure(-32602, "Use https, or http to this computer.") }
            return nil
        case "telemetry.status":
            if let status { return status }
            let on = state.lock.withLock { state.settings.telemetry?.on ?? false }
            return ["state": on ? "ok" : "off", "figures": 0, "without_names": false, "tools": [
                ["agent": "claude", "sends_itself": true, "why": "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY", "leaves": ["tokens", "cost"]],
                ["agent": "codex", "sends_itself": false, "why": "", "leaves": []],
            ]]
        case "telemetry.preview": return ["path": "/v1/metrics", "body": .string(body)]
        case "telemetry.test": return try JSONValue(encoding: tested)
        default: return nil
        }
    }

    private static func allowed(_ address: String) -> Bool {
        guard let url = URLComponents(string: address), let scheme = url.scheme?.lowercased(), let host = url.host?.lowercased(),
              !host.isEmpty, url.user == nil, url.password == nil, url.query == nil, url.fragment == nil else { return false }
        return scheme == "https" || (scheme == "http" && ["localhost", "127.0.0.1", "[::1]", "::1"].contains(host))
    }
}

extension FakeCoreServer {
    /// Turns telemetry on in this fake: the capability, the three methods and the setting.
    public func offerTelemetry(_ settings: TelemetrySettings = TelemetrySettings()) {
        telemetry.offered = true
        state.lock.withLock { state.settings.telemetry = settings }
    }
}
