import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Files".
@MainActor @Suite(.serialized) struct SeenFilesTests {
    private func files(_ read: String, tool: String = "claude") -> JSONValue {
        FakeInstruments.json(#"{"tool":"\#(tool)","reads_known":\#(tool == "claude"),"read":[\#(read)],"changed":[],"created":[],"unread_changed":[],"never":[],"never_total":0}"#)
    }

    @Test func theListsOfTheContractAndWhatARowSays() throws {
        let seen: SeenFiles = try contract("files_seen")
        #expect(seen.read[0].detail == "3 times")
        #expect(seen.read[1].detail == "once · in part · by Explore")
        #expect(seen.read[1].isOutside)
        #expect(!seen.read[0].isOutside)
        #expect(seen.changed[1].detail == "changed by a command")
        #expect(seen.more?.read == 12)
        // Codex: nothing read is not the same as nothing known.
        let codex = try CoreJSON.decoder.decode(SeenFiles.self, from: CoreJSON.encoder.encode(files("", tool: "codex")))
        #expect(codex.noReadList == "Codex reads through shell commands; Switchyard cannot see which files.")
        #expect(seen.noReadList == nil)
    }

    @Test func anAnswerForAnotherChoiceIsDroppedAndTheTypedWordsStay() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.files["s1"] = self.files(#"{"path":"near.rs","times":1}"#) } }
        defer { server.stop(); store.stop() }
        server.lateDelays = ["sessions.files": .milliseconds(300)]
        let slow = Task { await store.seen.load("s1") }
        #expect(await waitUntil { server.calls("sessions.files").count == 1 })
        server.lateDelays = [:]
        server.state.editInstruments { $0.files["s1"] = self.files(#"{"path":"all.rs","times":1}"#) }
        store.seen.setAgainst(.all, for: "s1")
        store.seen.setQuery("retry", for: "s1")
        await slow.value
        #expect(await waitUntil { store.seen.shown("s1")?.read.first?.path == "all.rs" })
        #expect(store.seen.query("s1") == "retry")
        #expect(server.calls("sessions.files").last == "sessions.files id=s1 against=all query=retry")
    }

    @Test func whatCannotBeToldIsSaidAndANoteStaysWhileThePanelIsOpen() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.files["s1"] = self.files(#"{"path":"a.rs","times":1}"#) } }
        defer { server.stop(); store.stop() }
        store.open(agent: "s1", panel: .files)
        await store.seen.load("s1")
        #expect(store.seen.shown("s1")?.neverIsKnown == true)
        guard case .object(var answer) = files(#"{"path":"a.rs","times":1}"#) else { return }
        answer["never_known"] = false
        answer["notes"] = .array(["The kept list was set aside."])
        server.state.editInstruments { [answer] in $0.files["s1"] = .object(answer) }
        await store.seen.load("s1")
        #expect(store.seen.shown("s1")?.neverIsKnown == false)
        // Core says it once: the next answer does not have it.
        server.state.editInstruments { $0.files["s1"] = self.files(#"{"path":"a.rs","times":2}"#) }
        await store.seen.load("s1")
        #expect(store.seen.notes("s1") == ["The kept list was set aside."])
        store.closePanel()
        #expect(store.seen.notes("s1").isEmpty)
    }

    @Test func closingThePanelOrGoingElsewhereClearsTheSearch() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.files["s1"] = self.files(#"{"path":"a.rs","times":1}"#) } }
        defer { server.stop(); store.stop() }
        store.open(agent: "s1", panel: .files)
        store.seen.setQuery("retry", for: "s1")
        #expect(await waitUntil { store.seen.shown("s1") != nil })
        store.closePanel()
        #expect(store.seen.query("s1") == "")
        // What was filtered is not shown as the whole list.
        #expect(store.seen.shown("s1") == nil)
        store.open(agent: "s1", panel: .files)
        store.seen.setQuery("again", for: "s1")
        store.open(agent: "s2", panel: .files)
        #expect(store.seen.query("s1") == "")
    }

    @Test func manyChangesOfTheAgentMakeOneMoreReadNotFifty() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.files["s1"] = self.files("") } }
        defer { server.stop(); store.stop() }
        server.lateDelays = ["sessions.files": .milliseconds(200)]
        let first = Task { await store.seen.load("s1") }
        #expect(await waitUntil { server.calls("sessions.files").count == 1 })
        for _ in 0..<50 { Task { await store.seen.load("s1") } }
        await first.value
        try await Task.sleep(for: .milliseconds(600))
        #expect(server.calls("sessions.files").count == 2)
    }

    @Test func tellTheAgentPastesTheSentenceWithoutReturn() async throws {
        let (server, store) = try await insightStore(); defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        await store.seen.tell("s1", toRead: "src/refund.rs")
        #expect(terminal.typed == [.paste("Read src/refund.rs before you go on.")])
        // A path with a newline would send itself.
        // The owner sent that line.
        terminal.typed = []
        terminal.lineClear = true
        await store.seen.tell("s1", toRead: "a\nrm -rf x")
        #expect(terminal.typed == [.paste("Read a\\nrm -rf x before you go on.")])
    }
}
