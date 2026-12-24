import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Account".
@MainActor @Suite(.serialized) struct AccountTests {
    private func account(at minute: Int, aws: String = #"{"state":"not_asked","profile":"ops","region":"eu-west-1"}"#) -> JSONValue {
        FakeInstruments.json(#"{"read_at":"2026-12-24T09:\#(minute < 10 ? "0" : "")\#(minute):00Z","aws":\#(aws),"computer":"this computer"}"#)
    }

    @Test func theLineNamesWhatIsMarkedAndSaysWhatIsNotKnown() throws {
        let account: Account = try contract("account")
        let marks = [AccountMark(kind: .awsAccount, value: "123456789012", name: "production", colour: .pink),
                     AccountMark(kind: .githubLogin, value: "someone-else", name: "work", colour: .blue)]
        let parts = account.parts(marks)
        #expect(parts.map(\.text) == ["production · ops-readonly", "staging / shop", "sam-example"])
        #expect(parts.map(\.colour) == [.pink, nil, nil])
        #expect(account.parts([]).first?.text == "AWS 123456789012 · ops-readonly")
        func aws(_ state: String) throws -> String? {
            try CoreJSON.decoder.decode(Account.self, from: CoreJSON.encoder.encode(self.account(at: 1, aws: #"{"state":"\#(state)","profile":"ops"}"#))).parts([]).first?.text
        }
        #expect(try aws("expired") == "AWS not known: the login has expired")
        #expect(try aws("not_asked") == "AWS profile ops, account not asked")
        #expect(try aws("no_answer") == "AWS not known: no answer")
        #expect(try aws("something new") == "AWS not known")
        #expect(account.aws?.hint == nil)
    }

    @Test func openingAsksNoAwsQuestionAndTheNewerReadingWins() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.account["s1"] = self.account(at: 30) } }
        defer { server.stop(); store.stop() }
        var session = try #require(store.session("s1"))
        await store.accounts.read("s1")
        #expect(server.calls("sessions.account") == ["sessions.account id=s1 refresh=true ask_aws=false"])
        #expect(store.accounts.account(of: session)?.aws?.state == "not_asked")
        session.account = try CoreJSON.decoder.decode(Account.self, from: CoreJSON.encoder.encode(self.account(at: 10, aws: #"{"state":"known"}"#)))
        #expect(store.accounts.account(of: session)?.aws?.state == "not_asked")
        session.account = try CoreJSON.decoder.decode(Account.self, from: CoreJSON.encoder.encode(self.account(at: 40, aws: #"{"state":"known"}"#)))
        #expect(store.accounts.account(of: session)?.aws?.state == "known")
        await store.accounts.read("s1", askAws: true)
        #expect(server.calls("sessions.account").last == "sessions.account id=s1 refresh=true ask_aws=true")
    }

    @Test func whenAwsAnsweredIsSaidApartFromTheCard() throws {
        let account = try CoreJSON.decoder.decode(Account.self, from: Data(
            #"{"read_at":"2026-12-24T09:14:00Z","computer":"this computer","aws":{"state":"known","account":"1","asked_at":"2026-12-24T09:00:00Z"}}"#.utf8))
        let asked = try #require(account.aws?.askedAt)
        #expect(asked < account.readAt)
        #expect(account.aws?.askedWords(now: account.readAt)?.hasPrefix("asked at ") == true)
        var never = account; never.aws?.askedAt = nil
        #expect(never.aws?.askedWords(now: account.readAt) == nil)
    }

    @Test func aPreviewIsKeptForItsOwnChoiceAndAnOlderAnswerDoesNotReplaceANewer() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.preview = self.account(at: 1) } }
        defer { server.stop(); store.stop() }
        server.lateDelays = ["accounts.preview": .milliseconds(300)]
        let slow = Task { await store.accounts.preview(repo: "/p/a", host: nil) }
        #expect(await waitUntil { server.calls("accounts.preview").count == 1 })
        server.lateDelays = [:]
        await store.accounts.preview(repo: "/p/a", host: nil, askAws: true)
        await store.accounts.preview(repo: "/p/b", host: "box")
        await slow.value
        #expect(store.accounts.previewed(repo: "/p/a", host: nil)?.aws?.state == "known")
        #expect(store.accounts.previewed(repo: "/p/b", host: "box")?.aws?.state == "not_asked")
        #expect(store.accounts.previewed(repo: "/p/b", host: nil) == nil)
        #expect(server.calls("accounts.preview").filter { $0.contains("ask_aws=true") }.count == 1)
    }

    @Test func severalTicketsAreSaidOnceForEveryChoiceOfRepositoryAndComputer() async throws {
        let (server, store) = try await insightStore(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { !store.repos.isEmpty && !store.inbox.isEmpty })
        let plan = store.makeStartPlan(["i1", "i2"])
        plan.setIncluded(true, for: "i1")
        plan.setIncluded(true, for: "i2")
        #expect(plan.accountChoices.map(\.lines) == [["i1", "i2"]])
        #expect(plan.accountChoices.first?.repo == store.repos.first?.path)
        #expect(plan.accountChoices.first?.host == nil)
        plan.setHost("box", for: "i2")
        #expect(plan.accountChoices.map(\.host) == [nil, "box"])
        plan.setIncluded(false, for: "i1")
        #expect(plan.accountChoices.map(\.lines) == [["i2"]])
    }
}
