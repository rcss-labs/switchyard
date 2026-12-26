import Foundation
import SwitchyardKit

/// The AWS source of the fake Core (docs/api.md, "AWS"), with invented accounts only.
public struct FakeAws: Sendable {
    /// false: a Core without `aws_inbox`.
    var offered = false
    var profiles: [AwsProfile] = [
        AwsProfile(name: "production", accountId: "111111111111", region: "eu-west-1", on: true),
        AwsProfile(name: "staging", accountId: "222222222222", region: "eu-central-1", on: true),
        AwsProfile(name: "production-admin", accountId: "111111111111", region: "us-east-1", on: false),
        AwsProfile(name: "sandbox", accountId: "333333333333", on: false),
    ]
    /// The profiles whose login is expired.
    var expired: Set<String> = []
    /// `aws.profiles` answers with an error.
    var failing = false
}

extension FakeCoreState {
    /// Turns the source on in this fake: the capability, the card and the setting.
    public func offerAws(connected: Bool = false, expired: Set<String> = [], state: ConnectorState? = nil) {
        lock.withLock {
            aws.offered = true
            aws.expired = expired
            var saved = AwsSettings()
            saved.tagKey = "switchyard"
            settings.aws = saved
            if connected, !settings.enabledSources.contains(.aws) { settings.enabledSources.append(.aws) }
        }
        setConnector(Self.entry("aws", state ?? (connected ? .connected : .notSet)))
    }

    /// These logins expire while the app runs.
    public func expireAws(_ names: Set<String>) {
        lock.withLock { aws.expired = names }
        emit?(.connectorsChanged)
    }

    public func failAwsProfiles(_ failing: Bool) { lock.withLock { aws.failing = failing } }

    /// The profiles as Core lists them: the owner's choices applied, and one profile of an account on.
    private var awsAnswer: AwsProfiles {
        let (all, expired, saved) = lock.withLock { (aws.profiles, aws.expired, settings.aws ?? AwsSettings()) }
        var taken: [String: String] = [:]
        for p in all where (saved.choices[p.name] ?? p.on) && taken[p.accountId] == nil { taken[p.accountId] = p.name }
        let listed = all.map { p in
            var out = p
            out.on = taken[p.accountId] == p.name
            out.sameAs = out.on ? nil : taken[p.accountId]
            if expired.contains(p.name) {
                out.problem = "The SSO login is expired."
                out.command = "aws sso login --profile \(p.name)"
            }
            return out
        }
        let asked = listed.filter { $0.on && (saved.costProfiles.isEmpty || saved.costProfiles.contains($0.name)) }.count
        // Tomorrow at ten past nine, here.
        let calendar = Calendar.current
        let tomorrow = calendar.date(byAdding: .day, value: 1, to: Date())!
        return AwsProfiles(profiles: listed, regions: saved.regions.isEmpty ? ["eu-west-1", "eu-central-1", "us-east-1"] : saved.regions,
                           roundSeconds: 120, nextCostCheck: calendar.date(bySettingHour: 9, minute: 10, second: 0, of: tomorrow),
                           costPerMonthUsd: 0.3 * Double(asked))
    }

    func handleAwsProfiles() throws -> JSONValue {
        guard lock.withLock({ aws.offered }) else { throw RPCFailure(-32601, "method not found: aws.profiles") }
        if lock.withLock({ aws.failing }) { throw RPCFailure(-32603, "the AWS configuration cannot be read") }
        return try JSONValue(encoding: awsAnswer)
    }

    /// `connectors.connect` and `connectors.check` for `aws`: no token, and one login that works is enough.
    func connectAws() throws -> ConnectorStatus {
        let on = awsAnswer.profiles.filter(\.on)
        if let first = on.first, on.allSatisfy({ $0.command != nil }) {
            throw RPCFailure(CoreError.refusedCode, first.problem ?? "", data: ["reason": .string(first.problem ?? ""), "command": .string(first.command ?? "")])
        }
        if on.isEmpty { throw RPCFailure(CoreError.refusedCode, AwsWords.noProfile, data: ["reason": .string(AwsWords.noProfile)]) }
        lock.withLock { if !settings.enabledSources.contains(.aws) { settings.enabledSources.append(.aws) } }
        let entry = Self.entry("aws", .connected)
        setConnector(entry)
        return entry
    }
}
