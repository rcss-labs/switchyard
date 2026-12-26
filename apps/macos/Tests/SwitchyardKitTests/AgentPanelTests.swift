import Foundation
import Testing
@testable import SwitchyardKit

/// The panel laid over an agent's terminal.
@MainActor @Suite struct AgentPanelTests {
    private func store() -> AppStore {
        AppStore(client: CoreClient(socketPath: tempSocketPath()), notifier: RecordingNotifier())
    }

    @Test func togglingOpensSwitchesAndCloses() {
        let store = store()
        store.open(agent: "s1")
        #expect(store.panel == nil)
        store.toggle(.diff)
        #expect(store.panel == .diff)
        store.toggle(.rules)
        #expect(store.panel == .rules)
        store.toggle(.rules)
        #expect(store.panel == nil)
        store.toggle(.info)
        store.closePanel()
        #expect(store.panel == nil)
    }

    @Test func anotherAgentStartsAtItsTerminal() {
        let store = store()
        store.open(agent: "s1", panel: .diff)
        #expect(store.panel == .diff)
        store.route = .agent("s2")  // the sidebar
        #expect(store.panel == nil)
        store.toggle(.info)
        store.route = .inbox
        store.route = .agent("s2")
        #expect(store.panel == nil)
    }

    /// The sidebar can write the selection it already has.
    @Test func choosingTheSameAgentAgainKeepsThePanel() {
        let store = store()
        store.open(agent: "s1", panel: .brief)
        store.route = .agent("s1")
        #expect(store.panel == .brief)
    }

    @Test func aPanelIsNeverWiderThanTheTerminalArea() {
        for panel in AgentPanel.allCases {
            #expect(AgentPanel.width(for: panel, available: 1200) == (panel == .diff || panel == .workers ? 720 : panel == .pull || panel == .files || panel == .environment || panel == .servers ? 560 : 440))
            #expect(AgentPanel.width(for: panel, available: 300) == 300)
        }
        #expect(AgentPanel.width(for: .diff, available: 600) == 600)
    }

    /// A card (Continue, Start, …) moves beside the panel, so that its button stays usable. The terminal never moves.
    @Test func aCardMovesBesideThePanelWhereThereIsRoom() {
        #expect(AgentPanel.cardInset(for: nil, available: 1080) == 0)
        #expect(AgentPanel.cardInset(for: .info, available: 1080) == 440)
        #expect(AgentPanel.cardInset(for: .info, available: 641) == 440)
        #expect(AgentPanel.cardInset(for: .diff, available: 1080) == 720)
        #expect(AgentPanel.cardInset(for: .diff, available: 800) == 0)  // nothing readable would fit
    }

    @Test func theWorkersPanelCanFillTheTerminalArea() {
        #expect(AgentPanel.width(for: .workers, available: 1200, filled: true) == 1200)
        #expect(AgentPanel.cardInset(for: .workers, available: 1200, filled: true) == 0)
        let store = store()
        store.open(agent: "s1", panel: .workers)
        #expect(!store.panelFilled)
        store.toggleFill()
        #expect(store.panelFilled)
        // Closed, switched or on another agent: it starts at its own width again.
        store.toggle(.info)
        #expect(!store.panelFilled)
        store.toggle(.workers)
        store.toggleFill()
        store.route = .agent("s2")
        store.toggle(.workers)
        #expect(!store.panelFilled)
    }

    /// Details opened in the diagram are gone once it is closed.
    @Test func closingTheWorkersPanelClosesItsDetails() {
        let store = store()
        store.open(agent: "s1", panel: .workers)
        store.workers.select("a1")
        store.closePanel()
        #expect(store.workers.selected == nil)
    }
}
