#if TRIAL_INTENTS
import AppIntents
import CoreSpotlight

struct TrialAgent: AppEntity, IndexedEntity {
    static var typeDisplayRepresentation: TypeDisplayRepresentation = "Trial Agent"
    static var defaultQuery = TrialAgentQuery()

    var id: String
    var name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)", subtitle: "made-up entity of the trial")
    }

    static let all = [
        TrialAgent(id: "e1", name: "qvxintent-login-fix"),
        TrialAgent(id: "e2", name: "qvxintent-mongo-move"),
    ]
}

struct TrialAgentQuery: EntityQuery {
    func entities(for identifiers: [String]) async throws -> [TrialAgent] {
        TrialLog.write("ENTITYQUERY ids=\(identifiers)")
        return TrialAgent.all.filter { identifiers.contains($0.id) }
    }

    func suggestedEntities() async throws -> [TrialAgent] {
        TrialLog.write("ENTITYQUERY suggested")
        return TrialAgent.all
    }
}

struct OpenTrialAgentIntent: OpenIntent {
    static var title: LocalizedStringResource = "Open Trial Agent"

    @Parameter(title: "Agent")
    var target: TrialAgent

    @MainActor
    func perform() async throws -> some IntentResult {
        TrialLog.write("INTENT open id=\(target.id)")
        return .result()
    }
}

struct NewTrialAgentIntent: AppIntent {
    static var title: LocalizedStringResource = "New Trial Agent"
    static var openAppWhenRun: Bool = true

    @Parameter(title: "Task")
    var task: String

    @MainActor
    func perform() async throws -> some IntentResult {
        TrialLog.write("INTENT new task=\(task)")
        return .result()
    }
}

struct TrialShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: NewTrialAgentIntent(),
            phrases: ["New \(.applicationName) agent"],
            shortTitle: "New Trial Agent",
            systemImageName: "plus"
        )
        AppShortcut(
            intent: OpenTrialAgentIntent(),
            phrases: ["Open \(.applicationName) agent"],
            shortTitle: "Open Trial Agent",
            systemImageName: "arrow.right"
        )
    }
}

enum TrialIntents {
    static func announce() {
        TrialShortcuts.updateAppShortcutParameters()
        TrialLog.write("updateAppShortcutParameters called")
    }

    static func indexEntities() async -> String {
        announce()
        do {
            try await CSSearchableIndex(name: TrialIndex.entities).indexAppEntities(TrialAgent.all)
            return "ok"
        } catch {
            return TrialIndex.describe(error)
        }
    }

    static func deleteEntities() async {
        do {
            try await CSSearchableIndex(name: TrialIndex.entities).deleteAppEntities(ofType: TrialAgent.self)
        } catch {
            TrialLog.write("deleteAppEntities \(TrialIndex.describe(error))")
        }
    }
}
#endif
