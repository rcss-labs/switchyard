import Foundation
import SwitchyardKit

/// docs/api.md, "Templates", with the five that Core starts with.
extension FakeCoreState {
    static let firstTemplates: [AgentTemplate] = [
        AgentTemplate(id: "review-pull-request", name: "Review a pull request", color: .blue,
                      firstPrompt: "Review the pull request {pull request}. Read the changed code and what it touches, run the tests, and report the problems you find, the worst first, with the file and line of each. Do not push or comment anywhere."),
        AgentTemplate(id: "find-bug", name: "Find a bug", color: .pink,
                      firstPrompt: "Find the cause of this bug: {bug}\n\nFirst write a test that fails because of it, then fix it, and show that the test passes."),
        AgentTemplate(id: "upgrade-dependencies", name: "Upgrade dependencies", color: .yellow,
                      firstPrompt: "Upgrade the dependencies of this repository. Read the release notes of the major versions, adapt the code, run the tests, and list what you upgraded and what you left, with the reason."),
        AgentTemplate(id: "explain-repository", name: "Explain this repository", color: .purple,
                      firstPrompt: "Explain this repository to somebody new: what it does, how it is laid out, how to build and test it, and where to start reading. Do not change anything."),
        AgentTemplate(id: "write-tests", name: "Write tests", color: .green,
                      firstPrompt: "Write tests for {what to test}. Test what can be observed from outside, look at the existing tests first, and run them all."),
    ]

    /// Saved, not only listed: for pictures of templates that name a repository and a branch.
    public func addTemplate(_ template: AgentTemplate) { lock.withLock { templates.append(template) }; emit?(.templatesChanged) }

    func handleTemplates(method: String, params: JSONValue) throws -> JSONValue {
        guard lock.withLock({ templatesSupported }) else { throw RPCFailure(-32601, "method not found: \(method)") }
        func id() throws -> String {
            guard let v = params["id"]?.stringValue else { throw RPCFailure(-32602, "missing id") }
            return v
        }
        switch method {
        case "templates.list":
            return try JSONValue(encoding: lock.withLock { templates })
        case "templates.save":
            guard let value = params["template"], let data = try? CoreJSON.encoder.encode(value),
                  var template = try? CoreJSON.decoder.decode(AgentTemplate.self, from: data) else { throw RPCFailure(-32602, "missing template") }
            guard (1...100).contains(template.name.count) else { throw RPCFailure(-32602, "name: a template needs a name of 1 to 100 characters") }
            guard template.firstPrompt.utf8.count <= 32 * 1024 else { throw RPCFailure(-32602, "first_prompt is longer than 32 KiB") }
            if template.id.isEmpty { template.id = UUID().uuidString.lowercased() }
            lock.withLock {
                if let i = templates.firstIndex(where: { $0.id == template.id }) { templates[i] = template } else { templates.append(template) }
            }
            emit?(.templatesChanged)
            return try JSONValue(encoding: template)
        case "templates.delete":
            let gone = try id()
            lock.withLock { templates.removeAll { $0.id == gone } }
            emit?(.templatesChanged)
            return .object([:])
        case "templates.sort":
            guard case .array(let values)? = params["ids"] else { throw RPCFailure(-32602, "missing ids") }
            let ids = values.compactMap(\.stringValue)
            let sorted = lock.withLock { () -> [AgentTemplate] in
                templates = templates.enumerated().sorted {
                    (ids.firstIndex(of: $0.element.id) ?? ids.count, $0.offset) < (ids.firstIndex(of: $1.element.id) ?? ids.count, $1.offset)
                }.map(\.element)
                return templates
            }
            emit?(.templatesChanged)
            return try JSONValue(encoding: sorted)
        default:
            let wanted = try id()
            guard let session = lock.withLock({ sessions.first { $0.id == wanted } }) else { throw RPCFailure(CoreError.notFoundCode, "no such session") }
            return try JSONValue(encoding: AgentTemplate(
                name: String(session.name.prefix(100)), agent: session.agent, host: session.host == localHostName ? nil : session.host,
                workspace: session.workspaceKind, repoPath: session.repoPath ?? (session.workspaceKind == .folder ? session.path : nil),
                baseBranch: session.baseBranch, firstPrompt: "Continue the work on \(session.name)."))
        }
    }
}
