import Foundation

/// Finds the `yard` CLI: explicit override, then the app bundle's Helpers directory, then PATH.
public enum YardLocator {
    public static func locate(helpersDirectory: String? = Bundle.main.bundlePath.isEmpty ? nil : Bundle.main.bundlePath + "/Contents/Helpers",
                              environment: [String: String] = ProcessInfo.processInfo.environment) -> String? {
        let fm = FileManager.default
        func executable(_ path: String) -> Bool { fm.isExecutableFile(atPath: path) }
        if let o = environment["SWITCHYARD_YARD"], executable(o) { return o }
        if let dir = helpersDirectory, executable(dir + "/yard") { return dir + "/yard" }
        for dir in (environment["PATH"] ?? "").split(separator: ":") where !dir.isEmpty {
            let candidate = dir + "/yard"
            if executable(String(candidate)) { return String(candidate) }
        }
        return nil
    }
}
