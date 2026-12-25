import Foundation
import Observation

public enum ConnectorFailure: Equatable, Sendable {
    /// Under that field.
    case field(ConnectorField, String)
    /// Only then is "Save without checking" offered.
    case unreachable(String)
    case other(String)
}

/// One opening of the form. It goes away with the sheet, and with it everything typed.
@MainActor @Observable
public final class ConnectorFormModel: Identifiable {
    /// Nothing changes while a check runs: its answer is about what was sent.
    public var form: ConnectorForm {
        get { typed }
        set {
            guard !checking, newValue != typed else { return }
            // What Core took stands only for the same address and the same token of that login.
            if (ConnectorInput.server(newValue.site) ?? newValue.site) != (ConnectorInput.server(typed.site) ?? typed.site) { taken = [:] }
            if newValue.token != typed.token { taken[ConnectorService.yumdrake.rawValue] = nil }
            if newValue.agentsToken != typed.agentsToken { taken[ConnectorService.yumdrakeAgents.rawValue] = nil }
            typed = newValue
            // What Core said was about what was sent then.
            failure = nil
        }
    }
    private var typed: ConnectorForm
    public private(set) var checking = false
    public private(set) var failure: ConnectorFailure?
    /// Counts the refusals of a field, so that the form can go there again for the same one.
    public private(set) var refusals = 0
    public private(set) var finished = false
    /// Cancelled or gone: an answer that still arrives changes nothing.
    @ObservationIgnored private var closed = false
    /// The check that runs. Cancelling it closes its connection, and Core saves nothing.
    @ObservationIgnored private var sending: Task<ConnectorStatus, Error>?
    private let store: AppStore
    /// The last request Core has taken of each login, so that another try after the second of two calls failed does
    /// not send the first again. It holds tokens, and goes with the form.
    @ObservationIgnored private(set) var taken: [String: ConnectorRequest] = [:]

    init(_ form: ConnectorForm, store: AppStore) { typed = form; self.store = store }

    public var offersUnchecked: Bool {
        if case .unreachable = failure { return form.checks }
        return false
    }

    public func submit(unchecked: Bool = false) async {
        guard !closed, !checking, form.canSubmit else { return }
        form.normalizeSite()
        failure = nil
        if form.service.isYumdrake && ConnectorInput.server(form.site) == nil {
            failure = .field(.site, "Use an https address. http works only for localhost.")
            refusals += 1
            return
        }
        checking = true
        let store = store
        for request in form.requests(unchecked: unchecked) {
            var checked = request
            checked.unchecked = false
            if taken[request.name] == checked { continue }
            let sending = Task { try await store.sendConnect(request) }
            self.sending = sending
            do {
                let entry = try await sending.value
                guard !closed else { return }
                taken[request.name] = checked
                if typed.service.isYumdrake { typed.took(request) }
                await store.tookConnector(entry)
                guard !closed else { return }
            } catch {
                guard !closed else { return }
                checking = false
                fail(error, on: request)
                return
            }
        }
        checking = false
        // Not done while a saved login still has no token for the new server.
        if let field = form.missingAtNewServer {
            let login = field == .token ? "Inbox: " : "Agents: "
            failure = .field(field, login + ConnectorForm.enterAgainWords)
            refusals += 1
            return
        }
        form.token = ""
        form.agentsToken = ""
        taken = [:]
        finished = true
    }

    private func fail(_ error: Error, on request: ConnectorRequest) {
        var words = form.masked(error.localizedDescription)
        // Two logins in one form: what was refused says which.
        if form.service.isYumdrake { words = (request.name == ConnectorService.yumdrake.rawValue ? "Inbox: " : "Agents: ") + words }
        switch error {
        case CoreError.refused(let field, _):
            failure = .field(form.field(of: field, login: request.name), words)
            refusals += 1
        case CoreError.rpc(CoreError.unreachableCode, _): failure = .unreachable(words)
        default: failure = .other(words)
        }
    }

    public func close() {
        closed = true
        sending?.cancel()
        checking = false
        form.token = ""
        form.agentsToken = ""
        taken = [:]
    }
}

/// The "Test" button next to Jira's query.
@MainActor @Observable
public final class JqlTest {
    public enum Result: Equatable, Sendable { case count(String), failed(String) }
    public private(set) var running = false
    public private(set) var result: Result?
    /// An answer counts only while the query it was asked for is still the one shown.
    @ObservationIgnored private var asked = 0
    private let client: CoreClient

    init(client: CoreClient) { self.client = client }

    public func run(_ jql: String) async {
        asked += 1
        let mine = asked
        running = true
        result = nil
        let answer: Result
        do { answer = .count(ConnectorInput.ticketCount(try await client.testQuery(ConnectorInput.jql(jql)))) }
        catch { answer = .failed(error.localizedDescription) }
        guard mine == asked else { return }
        running = false
        result = answer
    }

    public func edited() {
        asked += 1
        running = false
        result = nil
    }
}
