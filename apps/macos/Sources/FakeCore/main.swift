import FakeCoreKit
import Foundation
import SwitchyardKit

// Fake Switchyard Core for UI development. Usage: FakeCore [--socket PATH] [--empty]
let usage = "usage: FakeCore [--socket PATH] [--empty] [--machine normal|collecting|sparse] [--docker running|empty|not-installed|not-running|no-access|absent] [--no-remote-control] [--no-insight] [--basic] [--many N] [--update none|available|blocked|cancelled] [--no-claude] [--no-codex] [--no-programs] [--direct] [--questions] [--next] [--watch] [--copies] [--instruments] [--timeline] [--servers] [--routines] [--calendar SCENE] [--samples FOLDER]\n  Serves sample agents, inbox items and hosts over the Core socket."
var socketPath = CoreClient.defaultSocketPath()
var empty = false
var missing: [AgentKind] = []
var programsEnabled = true
var machine = FakeCoreState.MachineScenario.normal
var insight = true
var basic = false
var many = 0
var docker = FakeCoreState.DockerScenario.running
var remoteControlSetting: Bool? = true
var direct = false
var questions = false
var next = false
var watch = false
var copies = false
var instruments = false
var timeline = false
var servers = false
var routines = false
var calendarScene: FakeCalendar.Scene?
var samples: String?
var update = FakeCoreState.UpdateScenario.available
var args = CommandLine.arguments.dropFirst()
while let arg = args.popFirst() {
    switch arg {
    case "--socket":
        guard let value = args.popFirst() else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        socketPath = value
    case "--empty": empty = true
    case "--no-claude": missing.append(.claude)
    case "--no-codex": missing.append(.codex)
    case "--no-programs": programsEnabled = false
    case "--no-insight": insight = false
    case "--basic": basic = true
    case "--direct": direct = true
    case "--questions": questions = true
    case "--next": next = true
    case "--watch": watch = true
    case "--copies": copies = true
    case "--instruments": instruments = true
    case "--timeline": timeline = true
    case "--servers": servers = true
    case "--routines": routines = true
    case "--calendar":
        guard let name = args.popFirst(), let chosen = FakeCalendar.Scene(rawValue: name) else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        calendarScene = chosen
    case "--samples":
        guard let folder = args.popFirst() else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        samples = folder
    case "--many":
        guard let n = args.popFirst().flatMap({ Int($0) }), n >= 0 else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        many = n
    case "--machine":
        let scenarios: [String: FakeCoreState.MachineScenario] = ["normal": .normal, "collecting": .justStarted, "sparse": .sparse]
        guard let name = args.popFirst(), let chosen = scenarios[name] else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        machine = chosen
    case "--docker":
        let scenarios: [String: FakeCoreState.DockerScenario] = ["running": .running, "empty": .empty, "not-installed": .notInstalled, "not-running": .notRunning,
                                                                 "no-access": .noAccess, "absent": .absent]
        guard let name = args.popFirst(), let chosen = scenarios[name] else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        docker = chosen
    case "--no-remote-control": remoteControlSetting = nil   // a Core that does not know the setting
    case "--update":
        let scenarios: [String: FakeCoreState.UpdateScenario] = ["none": .none, "available": .available, "blocked": .blocked, "cancelled": .cancelsOnInstall]
        guard let name = args.popFirst(), let chosen = scenarios[name] else { FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2) }
        update = chosen
    case "-h", "--help": print(usage); exit(0)
    default: FileHandle.standardError.write(Data((usage + "\n").utf8)); exit(2)
    }
}
try FileManager.default.createDirectory(atPath: (socketPath as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
let server = FakeCoreServer(socketPath: socketPath, state: empty ? .empty() : basic ? .sample() : .sample(moreCases: true, finishedCases: true))
server.state.setUpdateScenario(update)
for agent in missing { server.state.installedPrograms[agent] = nil }
server.state.programsEnabled = programsEnabled
server.state.insightEnabled = insight
if direct { server.state.enableDirectTerminals() }
if questions { server.state.enableQuestions() }
if next { server.state.enableNext() }
if watch { server.state.enableWatch() }
if copies { server.state.enableCopies() }
if instruments { server.state.enableInstruments() }
if servers { server.state.enableServers() }
if routines { server.state.enableRoutines() }
if let calendarScene { server.state.offerCalendar(calendarScene) }
if timeline { server.state.reach.offered.insert("timeline") }
if !empty { server.state.machineScenario = machine }
server.state.extraInsightSessions = many
server.state.dockerScenario = docker
if !empty { server.state.setRemoteControlSetting(remoteControlSetting) }
if let samples {
    do { for item in try InboxSamples.load(folder: samples) { server.state.addInboxItem(item) } } catch {
        FileHandle.standardError.write(Data("FakeCore: cannot read the samples in \(samples): \(error)\n".utf8))
        exit(1)
    }
}
do { try server.start() } catch {
    FileHandle.standardError.write(Data("FakeCore: cannot listen on \(socketPath): \(error)\n".utf8))
    exit(1)
}
print("FakeCore listening on \(socketPath)")
signal(SIGTERM, SIG_IGN)
let term = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
term.setEventHandler { server.stop(); exit(0) }
term.resume()
signal(SIGINT, SIG_IGN)
let intr = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
intr.setEventHandler { server.stop(); exit(0) }
intr.resume()
dispatchMain()
