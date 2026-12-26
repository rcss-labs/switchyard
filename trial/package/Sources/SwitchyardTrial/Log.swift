import Foundation

/// Lines go to app.log in the result folder named in Info.plist, also when
/// Spotlight and not run.sh starts the app.
enum TrialLog {
    static let directory: URL = {
        let path = Bundle.main.object(forInfoDictionaryKey: "SwitchyardTrialLogDir") as? String
        return URL(fileURLWithPath: path ?? NSTemporaryDirectory(), isDirectory: true)
    }()

    static func write(_ message: String) {
        let stamp = ISO8601DateFormatter().string(from: Date())
        let line = "\(stamp) pid=\(ProcessInfo.processInfo.processIdentifier) \(message)\n"
        let url = directory.appendingPathComponent("app.log")
        if !FileManager.default.fileExists(atPath: url.path) {
            FileManager.default.createFile(atPath: url.path, contents: nil)
        }
        guard let handle = try? FileHandle(forWritingTo: url) else {
            NSLog("SwitchyardTrial cannot write %@: %@", url.path, line)
            return
        }
        handle.seekToEndOfFile()
        handle.write(Data(line.utf8))
        try? handle.close()
    }

    /// The answer of a one-shot command; its first line is "ok" or "error ...".
    static func finish(_ command: String, _ text: String) -> Never {
        write("COMMAND \(command): \(text)")
        let url = directory.appendingPathComponent("app-\(command).txt")
        try? Data((text + "\n").utf8).write(to: url)
        exit(0)
    }
}
