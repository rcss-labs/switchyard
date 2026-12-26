import CryptoKit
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

    /// A drop is different in one thing: a picture dragged from a browser comes with its address, and is the picture.
    public static func of(files: [URL], text: String?, dropped: Bool = false, picture: () -> Data?) -> PasteContent {
        let paths = files.filter(\.isFileURL).map(\.path)
        if !paths.isEmpty { return .files(paths) }
        if let text, !text.isEmpty {
            if dropped, isAddress(text), let data = picture() { return .picture(data) }
            return .text
        }
        return picture().map(PasteContent.picture) ?? .nothing
    }

    private static func isAddress(_ text: String) -> Bool {
        let one = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return ["http://", "https://", "data:", "blob:"].contains { one.hasPrefix($0) } && !one.contains(where: \.isWhitespace)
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
        /// An archive that Core unpacks, not a file that is copied.
        public var isBundle = false
    }

    public static let maxFiles = 20
    public static let maxBundleBytes = 1_073_741_824
    public static let maxFileBytes = 25 * 1_048_576
    public static let maxTotalBytes = 200 * 1_048_576

    public private(set) var chips: [Chip] = []
    /// Core can unpack log bundles: archives and logs go that way.
    public var takesBundles = false {
        didSet {
            guard takesBundles != oldValue else { return }
            // What was added before Core said so is looked at again: an archive is not a file that is copied.
            let paths = chips.map(\.path)
            chips = []
            add(paths)
        }
    }
    /// Core asks: this computer's Core cannot take files. The words to show with "Start without the files".
    public var askWithoutFiles: String?

    private var sizes: [String: Int] = [:]
    /// The pictures this app wrote, in a folder of their own.
    @ObservationIgnored private var written: Set<String> = []
    @ObservationIgnored private let folder: URL
    @ObservationIgnored private var inFlight = 0
    @ObservationIgnored private var isDiscarded = false

    public static var caches: URL { FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0] }
    private static let pasted = "Switchyard-pasted"

    public init(cache: URL = AttachedFiles.caches) {
        folder = cache.appendingPathComponent("\(Self.pasted)/\(UUID().uuidString)", isDirectory: true)
    }

    /// At launch: what an app that did not end properly left. Only what is in this folder, and no link is followed.
    public static func emptyPasted(cache: URL = AttachedFiles.caches) {
        let root = cache.appendingPathComponent(pasted)
        var info = stat()
        guard lstat(root.path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR else { return }
        for name in (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? [] {
            try? FileManager.default.removeItem(at: root.appendingPathComponent(name))
        }
    }

    public var paths: [String] { chips.filter { $0.problem == nil && !$0.isBundle }.map(\.path) }
    public var bundlePaths: [String] { chips.filter { $0.problem == nil && $0.isBundle }.map(\.path) }

    public func add(_ paths: [String]) {
        for path in paths where !chips.contains(where: { $0.path == path }) {
            let url = URL(fileURLWithPath: path)
            var isFolder: ObjCBool = false
            let exists = FileManager.default.fileExists(atPath: path, isDirectory: &isFolder)
            let bytes = (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? Int) ?? 0
            let bundle = takesBundles && exists && !isFolder.boolValue
                && (LogBundle.takes(path) || bytes > Self.maxFileBytes && LogBundle.isArchive(path))
            let taken = chips.filter { $0.problem == nil && !$0.isBundle }
            let total = taken.reduce(0) { $0 + (sizes[$1.path] ?? 0) }
            let problem: String? = if !exists { "There is no such file." }
                else if isFolder.boolValue { "A folder cannot be attached." }
                else if bundle { bytes > Self.maxBundleBytes ? "Larger than 1 GB." : nil }
                else if bytes > Self.maxFileBytes { "Larger than 25 MB." }
                else if taken.count >= Self.maxFiles { "At most 20 files with a message." }
                else if total + bytes > Self.maxTotalBytes { "Over 200 MB together." }
                else { nil }
            sizes[path] = bytes
            chips.append(Chip(path: path, name: url.lastPathComponent, detail: isFolder.boolValue ? "folder" : bundle ? "bundle, \(CopyFigures.size(bytes))" : Self.detail(url, bytes: bytes), problem: problem, isBundle: bundle))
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
        written = []
        try? FileManager.default.removeItem(at: folder)
    }
}

extension AppStore {
    public func newFiles() -> AttachedFiles {
        let files = AttachedFiles()
        files.takesBundles = bundles.supported
        return files
    }

    /// Kept per computer: the OpenCode notice of the first start is said once.
    static let openCodeNoticeKey = "switchyard.openCodeNoticeShown"

    /// "Start agent" with files. True when the agent was made.
    public func startAgent(_ request: CreateSession, with files: AttachedFiles, withoutThem: Bool = false) async -> Bool {
        var request = request
        // The form may have been made before Core said what it can.
        if instrumentsKnown { files.takesBundles = bundles.supported }
        request.attachments = withoutThem || !attachmentsSupported || files.paths.isEmpty ? nil : files.paths
        request.bundles = withoutThem || !bundles.supported || files.bundlePaths.isEmpty ? nil : files.bundlePaths
        files.askWithoutFiles = nil
        return await files.sending {
            do {
                let made = try await client.createSession(request)
                upsert(made)
                open(agent: made.id)
                // OpenCode runs without asking: its notice is said at the first start only.
                let defaults = UserDefaults.standard
                if let note = agentKinds.firstStartNotice(for: made.agent, alreadyShown: defaults.bool(forKey: AppStore.openCodeNoticeKey)) {
                    defaults.set(true, forKey: AppStore.openCodeNoticeKey)
                    showToast(note, isError: false)
                }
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
        files.takesBundles = bundles.supported
        switch content {
        case .files(let paths): files.add(paths)
        case .picture(let png): files.addPicture(png)
        case .text, .nothing: return
        }
        if let chip = files.chips.first(where: { $0.problem != nil }), let problem = chip.problem {
            showToast("\(chip.name): \(problem)", isError: true)
        }
        await bundles.add(files.bundlePaths, to: id)
        await files.sending { await attach(files.paths, to: id) }
        files.discard()
    }

    /// Files dropped or pasted on a running agent: copied, their paths pasted into its input, nothing sent.
    /// A file whose path could not be pasted is not copied a second time.
    public func attach(_ paths: [String], to id: String) async {
        guard attachmentsSupported, !paths.isEmpty, let terminal = questions.terminal?(id), let session = session(id) else { return }
        let keys = paths.map { Self.copyKey(id, $0) }
        let known = keys.map { key in key.flatMap { copiedNotPasted[$0] } }
        let fresh = zip(paths, known).filter { $0.1 == nil }.map(\.0)
        // Nothing is pasted into a dialog, so nothing is copied for one.
        if !fresh.isEmpty, session.question?.kind.isDialog == true {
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
            var steps: [TerminalStep] = []
            var made: [String] = []
            if !fresh.isEmpty {
                let answer = try await client.attach(id, paths: fresh)
                steps = answer.type.filter { if case .paste = $0 { true } else { false } }
                made = answer.files.map(\.path)
            }
            var next = made.makeIterator()
            let copies = known.map { $0 ?? next.next() }
            let there = copies.compactMap { $0 }
            // Core's own paste, unless some of the files were there already.
            if fresh.count < paths.count { steps = [.paste(Self.quoted(there))] }
            if let why = await type(steps, into: terminal, session: id) {
                for (key, copy) in zip(keys, copies) { if let key, let copy { copiedNotPasted[key] = copy } }
                let one = there.count == 1
                showToast("\(title(for: session)): \(one ? "the file was" : "the files were") copied to the agent, but not pasted. \(why)",
                          isError: true, copy: Self.quoted(there))
            } else {
                for case let key? in keys { copiedNotPasted[key] = nil }
            }
        } catch CoreError.rpc(_, let message) {
            // Core's own words: "Update Switchyard on HOST", the session is over.
            showToast(message, isError: true)
        } catch {
            showToast(error.localizedDescription, isError: true)
        }
    }

    /// The same file for the same agent: its name and what is in it, so that a picture pasted again is one.
    private static func copyKey(_ id: String, _ path: String) -> String? {
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path), options: .mappedIfSafe) else { return nil }
        let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        return "\(id)\n\((path as NSString).lastPathComponent)\n\(digest)"
    }

    /// As Core quotes the paths it pastes.
    private static func quoted(_ paths: [String]) -> String {
        paths.map { "'" + $0.replacingOccurrences(of: "'", with: "'\\''") + "'" }.joined(separator: " ")
    }
}
