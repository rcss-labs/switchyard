import Foundation
import ImageIO
import Observation

// docs/api.md, "Attachments".

public enum AttachedKind: String, Codable, Sendable {
    case image, text, other
    public init(from d: Decoder) throws { self = AttachedKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .other }
}

public struct AttachedFile: Codable, Sendable, Equatable {
    public var name: String
    public var path: String
    public var bytes: Int
    public var kind: AttachedKind
    public init(name: String, path: String, bytes: Int, kind: AttachedKind) { self.name = name; self.path = path; self.bytes = bytes; self.kind = kind }
}

public struct Attached: Decodable, Sendable {
    public var files: [AttachedFile]
    public var type: [TerminalStep]
}

extension CoreClient {
    public func attach(_ session: String, paths: [String]) async throws -> Attached {
        try await call("sessions.attach", params: ["id": .string(session), "paths": .array(paths.map(JSONValue.string))])
    }
}

/// What a paste or a drop holds, in the order that decides: files, else text, else a picture. A paste of text
/// is never taken from where it was going.
public enum PasteContent: Equatable, Sendable {
    case files([String])
    case text
    case picture(Data)
    case nothing

    public static func of(files: [URL], text: String?, picture: () -> Data?) -> PasteContent {
        let paths = files.filter(\.isFileURL).map(\.path)
        if !paths.isEmpty { return .files(paths) }
        if text?.isEmpty == false { return .text }
        return picture().map(PasteContent.picture) ?? .nothing
    }
}

/// The files that go to an agent with a message: what the chips show, and what is sent.
@MainActor @Observable
public final class AttachedFiles {
    public struct Chip: Identifiable, Equatable, Sendable {
        public var id: String { path }
        public var path: String
        public var name: String
        public var detail: String
        /// Why it is not sent.
        public var problem: String?
    }

    public static let maxFiles = 20
    public static let maxFileBytes = 25 * 1_048_576
    public static let maxTotalBytes = 200 * 1_048_576

    public private(set) var chips: [Chip] = []
    /// Core asks: this computer's Core cannot take files. The words to show with "Start without the files".
    public var askWithoutFiles: String?

    private var sizes: [String: Int] = [:]
    /// The pictures this app wrote, in a folder of their own.
    @ObservationIgnored private var written: Set<String> = []
    @ObservationIgnored private let folder: URL
    @ObservationIgnored private var inFlight = 0
    @ObservationIgnored private var isDiscarded = false

    public init(cache: URL = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]) {
        folder = cache.appendingPathComponent("Switchyard-pasted/\(UUID().uuidString)", isDirectory: true)
    }

    public var paths: [String] { chips.filter { $0.problem == nil }.map(\.path) }

    public func add(_ paths: [String]) {
        for path in paths where !chips.contains(where: { $0.path == path }) {
            let url = URL(fileURLWithPath: path)
            var isFolder: ObjCBool = false
            let exists = FileManager.default.fileExists(atPath: path, isDirectory: &isFolder)
            let bytes = (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? Int) ?? 0
            let taken = chips.filter { $0.problem == nil }
            let total = taken.reduce(0) { $0 + (sizes[$1.path] ?? 0) }
            let problem: String? = if !exists { "There is no such file." }
                else if isFolder.boolValue { "A folder cannot be attached." }
                else if bytes > Self.maxFileBytes { "Larger than 25 MB." }
                else if taken.count >= Self.maxFiles { "At most 20 files with a message." }
                else if total + bytes > Self.maxTotalBytes { "Over 200 MB together." }
                else { nil }
            sizes[path] = bytes
            chips.append(Chip(path: path, name: url.lastPathComponent, detail: isFolder.boolValue ? "folder" : Self.detail(url, bytes: bytes), problem: problem))
        }
    }

    /// "390 × 844", "212 lines", or the size.
    private static func detail(_ url: URL, bytes: Int) -> String {
        if let image = CGImageSourceCreateWithURL(url as CFURL, nil),
           let facts = CGImageSourceCopyPropertiesAtIndex(image, 0, nil) as? [CFString: Any],
           let width = facts[kCGImagePropertyPixelWidth] as? Int, let height = facts[kCGImagePropertyPixelHeight] as? Int {
            return "\(width) × \(height)"
        }
        if bytes <= 1_048_576, let data = try? Data(contentsOf: url), !data.contains(0), let text = String(data: data, encoding: .utf8), !text.isEmpty {
            let lines = text.split(separator: "\n", omittingEmptySubsequences: false).count - (text.hasSuffix("\n") ? 1 : 0)
            return lines == 1 ? "1 line" : "\(lines) lines"
        }
        return ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }

    /// A picture of the clipboard is written as a PNG of the app's own.
    public func addPicture(_ png: Data) {
        var number = written.count + 1
        var url = folder.appendingPathComponent("Picture \(number).png")
        while written.contains(url.path) { number += 1; url = folder.appendingPathComponent("Picture \(number).png") }
        guard (try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)) != nil,
              (try? png.write(to: url)) != nil else { return }
        written.insert(url.path)
        add([url.path])
    }

    public func remove(_ id: String) {
        chips.removeAll { $0.path == id }
        if inFlight == 0, written.remove(id) != nil { try? FileManager.default.removeItem(atPath: id) }
    }

    public func refused(_ path: String, _ reason: String) {
        if let i = chips.firstIndex(where: { $0.path == path }) { chips[i].problem = reason }
    }

    /// The pictures this app wrote are removed once no call reads them.
    public func discard() {
        isDiscarded = true
        if inFlight == 0 { removeWritten() }
    }

    public func sending<T>(_ call: () async -> T) async -> T {
        inFlight += 1
        let result = await call()
        inFlight -= 1
        if isDiscarded, inFlight == 0 { removeWritten() }
        return result
    }

    private func removeWritten() {
        guard !written.isEmpty else { return }
        written = []
        try? FileManager.default.removeItem(at: folder)
    }
}

extension AppStore {
    /// "Start agent" with files. True when the agent was made.
    public func startAgent(_ request: CreateSession, with files: AttachedFiles, withoutThem: Bool = false) async -> Bool {
        var request = request
        request.attachments = withoutThem || !attachmentsSupported || files.paths.isEmpty ? nil : files.paths
        files.askWithoutFiles = nil
        return await files.sending {
            do {
                let made = try await client.createSession(request)
                upsert(made)
                open(agent: made.id)
                files.discard()
                return true
            } catch CoreError.rpc(let code, let message) where code == CoreError.conflictCode && request.attachments != nil && message.contains("Update Switchyard") {
                files.askWithoutFiles = message
            } catch let error as CoreError {
                if case .fileRefused(let path, let reason) = error { files.refused(path, reason) }
                if error != .cancelledByUser { showToast(error.localizedDescription, isError: true) }
            } catch {
                showToast(error.localizedDescription, isError: true)
            }
            return false
        }
    }

    /// What was dropped or pasted on an agent's terminal. A pasted picture is written for this call only.
    public func give(_ content: PasteContent, to id: String, cache: URL? = nil) async {
        let files = cache.map { AttachedFiles(cache: $0) } ?? AttachedFiles()
        switch content {
        case .files(let paths): files.add(paths)
        case .picture(let png): files.addPicture(png)
        case .text, .nothing: return
        }
        if let chip = files.chips.first(where: { $0.problem != nil }), let problem = chip.problem {
            showToast("\(chip.name): \(problem)", isError: true)
        }
        await files.sending { await attach(files.paths, to: id) }
        files.discard()
    }

    /// Files dropped or pasted on a running agent: copied, their paths pasted into its input, nothing sent.
    public func attach(_ paths: [String], to id: String) async {
        guard attachmentsSupported, !paths.isEmpty, let terminal = questions.terminal?(id), let session = session(id) else { return }
        // Nothing is pasted into a dialog, so nothing is copied for one.
        if session.question?.kind.isDialog == true {
            return showToast("The files were not copied: answer the agent's question first.", isError: true)
        }
        let call = "\(id)\n\(paths.joined(separator: "\n"))"
        guard attachingNow.insert(call).inserted else { return }
        attaching.insert(id)
        defer {
            attachingNow.remove(call)
            if !attachingNow.contains(where: { $0.hasPrefix("\(id)\n") }) { attaching.remove(id) }
        }
        do {
            let answer = try await client.attach(id, paths: paths)
            let steps = answer.type.filter { if case .paste = $0 { true } else { false } }
            if let why = await type(steps, into: terminal, session: id) {
                showToast("\(title(for: session)): the paths were not pasted. \(why)", isError: true)
            }
        } catch CoreError.rpc(_, let message) {
            // Core's own words: "Update Switchyard on HOST", the session is over.
            showToast(message, isError: true)
        } catch {
            showToast(error.localizedDescription, isError: true)
        }
    }
}
