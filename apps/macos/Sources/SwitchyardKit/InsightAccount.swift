import Foundation
import Observation

// docs/api.md, "Account": what an agent works as. It is what the agent starts with; nothing is checked or held back.

public struct AccountPart: Equatable, Sendable, Identifiable {
    public init(id: String, text: String, colour: ProjectColor?) { self.id = id; self.text = text; self.colour = colour }
    public var id: String
    public var text: String
    public var colour: ProjectColor?
}

extension Account.Aws {
    public func askedWords(now: Date) -> String? { askedAt.map { "asked at \(LimitClock.text($0, now: now))" } }

    public var hint: String? {
        guard state == "expired" else { return nil }
        return profile.map { "Run `aws sso login --profile \(CopyText.visible($0))`." } ?? "Log in to AWS again."
    }
}

extension Account {
    /// The small marks: what the agent has, with the owner's name and colour where one was given.
    public func parts(_ marks: [AccountMark]) -> [AccountPart] {
        func mark(_ kind: MarkKind, _ value: String?) -> AccountMark? { marks.first { $0.kind == kind && $0.value == value } }
        var parts: [AccountPart] = []
        if let aws {
            let owner = mark(.awsAccount, aws.account)
            let known = owner.map { CopyText.visible($0.name) } ?? aws.account.map { "AWS \(CopyText.visible($0))" }
            let text = switch aws.state {
            case "known": known.map { "\($0)\(aws.principal.map { " · \(CopyText.visible($0))" } ?? "")" } ?? "AWS not known"
            case "expired": "AWS not known: the login has expired"
            case "not_asked": "AWS\(aws.profile.map { " profile \(CopyText.visible($0))," } ?? "") account not asked"
            case "no_credentials": "AWS not known: no credentials"
            case "no_answer": "AWS not known: no answer"
            case "no_tool": "AWS not known: the aws program is not found"
            default: "AWS not known"
            }
            parts.append(AccountPart(id: "aws", text: text, colour: owner?.colour))
        }
        if let kube {
            let owner = mark(.kubeContext, kube.context)
            let text = CopyText.visible(owner?.name ?? kube.context) + (kube.namespace.map { " / \(CopyText.visible($0))" } ?? "")
            parts.append(AccountPart(id: "kube", text: text, colour: owner?.colour))
        }
        if let github {
            let owner = mark(.githubLogin, github.login)
            parts.append(AccountPart(id: "github", text: CopyText.visible(owner?.name ?? github.login), colour: owner?.colour))
        }
        if computer != "this computer" { parts.append(AccountPart(id: "computer", text: "on \(CopyText.visible(computer))", colour: nil)) }
        return parts
    }
}

@MainActor @Observable public final class AccountsModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    private var fetched: [String: Account] = [:]
    public private(set) var errors: [String: String] = [:]
    private var reading: Set<String> = []
    private var asking: Set<String> = []
    /// What the sheets that start agents show, by repository and computer.
    private var previews: [String: Account] = [:]
    private var asksAws: Set<String> = []
    @ObservationIgnored private var previewNumbers: [String: Int] = [:]

    private static func previewKey(_ repo: String?, _ host: String?) -> String { "\(repo ?? "")\n\(host ?? "")" }

    /// The newer of what the session carries and what was read here.
    public func account(of session: Session) -> Account? {
        guard let mine = fetched[session.id] else { return session.account }
        guard let theirs = session.account else { return mine }
        return mine.readAt >= theirs.readAt ? mine : theirs
    }

    public func isAsking(_ id: String) -> Bool { asking.contains(id) }

    /// `askAws`: the one question to AWS, only on the owner's click.
    public func read(_ id: String, askAws: Bool = false) async {
        guard supported, let store else { return }
        if askAws { guard asking.insert(id).inserted else { return } }
        else { guard reading.insert(id).inserted else { return } }
        defer { if askAws { asking.remove(id) } else { reading.remove(id) } }
        do {
            let new = try await store.client.account(id, refresh: true, askAws: askAws)
            if fetched[id].map({ new.readAt >= $0.readAt }) ?? true { fetched[id] = new }
            errors[id] = nil
        } catch {
            errors[id] = error.localizedDescription
        }
    }

    public func previewed(repo: String?, host: String?) -> Account? { previews[Self.previewKey(repo, host)] }
    public func isAskingPreview(repo: String?, host: String?) -> Bool { asksAws.contains(Self.previewKey(repo, host)) }

    public func preview(repo: String?, host: String?, askAws: Bool = false) async {
        guard supported, let store else { return }
        let key = Self.previewKey(repo, host)
        if askAws { guard asksAws.insert(key).inserted else { return } }
        defer { if askAws { asksAws.remove(key) } }
        previewNumbers[key, default: 0] += 1
        let number = previewNumbers[key, default: 0]
        let new = try? await store.client.accountPreview(repo: repo, host: host, askAws: askAws)
        guard number == previewNumbers[key] else { return }
        previews[key] = new
    }

    /// The panel was closed or another one opened: what went wrong there is over.
    func forgetProblems() { if !errors.isEmpty { errors = [:] } }
}
