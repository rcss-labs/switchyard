import Foundation

// docs/api.md, "Servers": machines one agent reaches by a name. Every word of the contract stays a string here, so
// that a word from a newer Core is kept and shown, not refused when read. No value of a password is in any of this.

public struct ServerKeyPrint: Codable, Sendable, Equatable {
    public var keyType: String
    public var fingerprint: String
    public var at: Date?
    public init(keyType: String, fingerprint: String, at: Date? = nil) { self.keyType = keyType; self.fingerprint = fingerprint; self.at = at }
    enum CodingKeys: String, CodingKey { case keyType = "key_type", fingerprint, at }

    /// The fingerprint in lines that fit a narrow sheet: a sheet breaks a long word itself, with a hyphen that reads
    /// as part of the key.
    public var fingerprintLines: String {
        var rest = Substring(CopyText.visible(fingerprint)), lines: [Substring] = []
        if rest.hasPrefix("SHA256:") { lines.append(rest.prefix(7)); rest = rest.dropFirst(7) }
        while !rest.isEmpty { lines.append(rest.prefix(22)); rest = rest.dropFirst(22) }
        return lines.joined(separator: "\n")
    }

    public var typeWord: String {
        switch keyType {
        case "ssh-ed25519": "ED25519"
        case "ssh-rsa": "RSA"
        case "x509": "Certificate"
        case let t where t.hasPrefix("ecdsa-sha2-"): "ECDSA"
        default: CopyText.visible(keyType)
        }
    }
}

public struct ServerHostKey: Codable, Sendable, Equatable {
    /// `none`, `offered`, `accepted` or `changed`.
    public var state: String
    public var accepted: ServerKeyPrint?
    public var offered: ServerKeyPrint?
    public init(state: String = "none", accepted: ServerKeyPrint? = nil, offered: ServerKeyPrint? = nil) {
        self.state = state; self.accepted = accepted; self.offered = offered
    }
}

public struct ServerProblem: Codable, Sendable, Equatable {
    public var kind: String
    /// Core's own sentence, shown as it is.
    public var text: String
    public init(kind: String, text: String) { self.kind = kind; self.text = text }
}

public struct AgentServer: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var proto: String
    public var address: String
    public var port: Int?
    public var user: String?
    public var auth: String
    public var keyFile: String?
    public var hasSecret: Bool
    public var hostKey: ServerHostKey
    public var state: String
    public var problem: ServerProblem?
    public var workedAt: Date?

    public init(id: String, name: String, proto: String, address: String, port: Int? = nil, user: String? = nil, auth: String,
                keyFile: String? = nil, hasSecret: Bool = false, hostKey: ServerHostKey = ServerHostKey(), state: String = "new",
                problem: ServerProblem? = nil, workedAt: Date? = nil) {
        self.id = id; self.name = name; self.proto = proto; self.address = address; self.port = port; self.user = user
        self.auth = auth; self.keyFile = keyFile; self.hasSecret = hasSecret; self.hostKey = hostKey; self.state = state
        self.problem = problem; self.workedAt = workedAt
    }

    enum CodingKeys: String, CodingKey {
        case id, name, proto = "protocol", address, port, user, auth, keyFile = "key_file", hasSecret = "has_secret"
        case hostKey = "host_key", state, problem, workedAt = "worked_at"
    }

    public var protocolWord: String {
        switch proto {
        case "ssh": "SSH"
        case "rdp": "RDP"
        default: CopyText.visible(proto)
        }
    }

    /// `user@address`, and the port when one is set.
    public var destination: String {
        let who = user.map { "\(CopyText.visible($0))@" } ?? ""
        return who + CopyText.visible(address) + (port.map { ", port \($0)" } ?? "")
    }

    /// The state in a few words, as all three apps write it.
    public var stateWords: String {
        if keyChanged { return "Key changed" }
        switch state {
        case "new": return "Not tried yet"
        case "ready":
            guard let at = workedAt else { return "Ready" }
            let when = Calendar.current.isDateInToday(at) ? at.formatted(date: .omitted, time: .shortened) : at.formatted(.dateTime.day().month())
            return "Ready · \(when)"
        case "needs_you": return "Needs you"
        case "unreachable": return "Not reachable"
        default: return CopyText.visible(state)
        }
    }

    public var stateTone: ItemTone? {
        if keyChanged { return .bad }
        switch state {
        case "ready": return .good
        case "needs_you", "unreachable": return .attention
        default: return nil
        }
    }

    /// Core's sentence about the server, and for a changed key one of the app's own when Core sends none.
    public var detail: String? {
        if let problem { return CopyText.visible(problem.text) }
        guard keyChanged else { return nil }
        let what = hostKey.offered?.keyType == "x509" ? "certificate" : "key"
        return "The server's \(what) has changed. Nothing is sent to it until you accept the new \(what)."
    }

    /// The key or certificate the owner is asked about; nil when there is nothing to accept.
    public var keyToAccept: ServerKeyPrint? { hostKey.state == "offered" || hostKey.state == "changed" ? hostKey.offered : nil }
    public var keyChanged: Bool { hostKey.state == "changed" }

    /// A finished agent's list has no buttons. A protocol this app or this Core does not know is not tried or opened.
    public func actions(in view: AgentServers, finished: Bool) -> ServerActions {
        guard !finished else { return ServerActions() }
        let known = (proto == "ssh" || proto == "rdp") && view.protocols.contains(proto)
        return ServerActions(edit: true, remove: true, test: known && view.usable, open: known && proto == "rdp" && view.usable)
    }

    /// Why "Open" waits, for a row that has the button.
    public func openBlocked(in view: AgentServers) -> String? {
        proto == "rdp" && view.rdpProgram == nil ? "No RDP program was found. Install FreeRDP." : nil
    }
}

/// The buttons of one row, besides the key to accept.
public struct ServerActions: Equatable, Sendable {
    public var edit = false, remove = false, test = false, open = false
    public init(edit: Bool = false, remove: Bool = false, test: Bool = false, open: Bool = false) {
        self.edit = edit; self.remove = remove; self.test = test; self.open = open
    }
}

public struct RdpProgram: Codable, Sendable, Equatable {
    public var name: String
    /// false: that program asks for the password itself.
    public var takesPassword: Bool
    public init(name: String, takesPassword: Bool) { self.name = name; self.takesPassword = takesPassword }
    enum CodingKeys: String, CodingKey { case name, takesPassword = "takes_password" }
}

public struct AgentServers: Codable, Sendable, Equatable {
    public var servers: [AgentServer]
    /// What this Core can do.
    public var protocols: [String]
    /// Where the agent runs: "this computer" or the host's name.
    public var computer: String
    public var secretStore: String
    public var usable: Bool
    public var note: String?
    public var rdpProgram: RdpProgram?

    public init(servers: [AgentServer] = [], protocols: [String] = ["ssh", "rdp"], computer: String = "this computer",
                secretStore: String = "Keychain", usable: Bool = true, note: String? = nil, rdpProgram: RdpProgram? = nil) {
        self.servers = servers; self.protocols = protocols; self.computer = computer; self.secretStore = secretStore
        self.usable = usable; self.note = note; self.rdpProgram = rdpProgram
    }

    enum CodingKeys: String, CodingKey {
        case servers, protocols, computer, secretStore = "secret_store", usable, note, rdpProgram = "rdp_program"
    }

    /// What Core can do and this app knows.
    public var offeredProtocols: [String] { protocols.filter { $0 == "ssh" || $0 == "rdp" } }

    public static let installFreeRDP = "brew install freerdp"

    /// What updates the Runner of the host the agent is on, when that is what keeps the servers from use: the host
    /// answers and the list cannot be used. `host` is nil for an agent of this computer.
    public func updateCommand(for host: AgentHost?) -> String? {
        guard !usable, let host, !host.sshTarget.isEmpty, host.status == .connected || host.status == .needsUpdate else { return nil }
        return host.updateCommand ?? "yard host add \(Self.shellWord(host.name)) \(Self.shellWord(host.sshTarget))"
    }

    private static func shellWord(_ word: String) -> String {
        let plain = !word.isEmpty && word.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "@._-:/".contains($0)) }
        return plain ? word : "'" + word.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }
}

/// What `servers.save` takes of a server. The secret goes beside it, never in it.
public struct ServerInput: Equatable, Sendable {
    public var id: String?
    public var name: String
    public var proto: String
    public var address: String
    public var port: Int?
    public var user: String?
    public var auth: String
    public var keyFile: String?

    public init(id: String? = nil, name: String, proto: String, address: String, port: Int? = nil, user: String? = nil, auth: String, keyFile: String? = nil) {
        self.id = id; self.name = name; self.proto = proto; self.address = address; self.port = port; self.user = user
        self.auth = auth; self.keyFile = keyFile
    }

    var params: JSONValue {
        var p: [String: JSONValue] = ["name": .string(name), "protocol": .string(proto), "address": .string(address), "auth": .string(auth)]
        if let id { p["id"] = .string(id) }
        if let port { p["port"] = .number(Double(port)) }
        if let user { p["user"] = .string(user) }
        if let keyFile { p["key_file"] = .string(keyFile) }
        return .object(p)
    }
}

/// The field of the form a refusal of Core's is about, as its `data.field` names it.
public enum ServerField: String, Hashable, Sendable {
    case name, protocolField = "protocol", address, port, user, auth, keyFile = "key_file", secret
}

/// What is typed into "Add server" and "Edit".
public struct ServerDraft: Equatable, Sendable {
    public struct Choice: Equatable, Sendable, Identifiable {
        public var id: String
        public var label: String
    }

    public var id: String?
    public var name = ""
    public private(set) var proto = "ssh"
    public var address = ""
    public var port = ""
    public var user = ""
    public var auth = "password" {
        // What was typed for one way of signing in is not the secret of another.
        didSet { if auth != oldValue { secret = ""; replacing = false; forgets = false } }
    }
    public var keyFile = ""
    /// Only what is typed here now: Core never gives a stored one back.
    public var secret = ""
    /// The way of signing in for which Core holds one.
    private var savedFor: String?
    private var replacing = false
    public private(set) var forgets = false

    public init() {}

    public init(_ server: AgentServer) {
        id = server.id; name = server.name; proto = server.proto; address = server.address
        port = server.port.map(String.init) ?? ""; user = server.user ?? ""; auth = server.auth; keyFile = server.keyFile ?? ""
        savedFor = server.hasSecret ? server.auth : nil
    }

    public mutating func setProtocol(_ new: String) {
        proto = new
        if !authChoices.contains(where: { $0.id == auth }) { auth = "password" }
    }

    public var authChoices: [Choice] {
        switch proto {
        case "ssh": [Choice(id: "password", label: "Password"), Choice(id: "key_file", label: "Key file"), Choice(id: "own", label: "My own SSH setup")]
        case "rdp": [Choice(id: "password", label: "Password"), Choice(id: "own", label: "The RDP program asks")]
        default: [Choice(id: auth, label: CopyText.visible(auth))]
        }
    }

    private var takesSecret: Bool { auth == "password" || auth == "key_file" }
    public var secretLabel: String { auth == "key_file" ? "Passphrase" : "Password" }
    public var showsKeyFile: Bool { auth == "key_file" }
    /// "Saved", with "Replace" and "Forget". Another way of signing in deletes it by itself.
    public var showsSaved: Bool { takesSecret && savedFor == auth && !replacing && !forgets }
    public var showsSecretField: Bool { takesSecret && !showsSaved && !(forgets && savedFor == auth) }
    public mutating func replaceSecret() { replacing = true; forgets = false }
    public mutating func forgetSecret() { forgets = true; replacing = false; secret = "" }
    /// Back to the saved one, from "Forget" and from "Replace".
    public mutating func keepSecret() { forgets = false; replacing = false; secret = "" }
    /// A new one is being typed over a saved one.
    public var isReplacing: Bool { replacing && savedFor == auth }

    public var secretToSend: String? { takesSecret && !secret.isEmpty ? secret : nil }

    public var portHint: String { proto == "rdp" ? "Empty: 3389" : "Empty: 22, or what your SSH configuration says." }

    private static func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var portNumber: Int? { Int(Self.trimmed(port)).flatMap { (1...65535).contains($0) ? $0 : nil } }
    public var portProblem: String? {
        Self.trimmed(port).isEmpty || portNumber != nil ? nil : "A port is a number from 1 to 65535."
    }

    /// Enough to send: Core has the rules for the rest.
    public var complete: Bool {
        !Self.trimmed(name).isEmpty && !Self.trimmed(address).isEmpty && portProblem == nil
            && (!showsKeyFile || !Self.trimmed(keyFile).isEmpty)
    }

    public var input: ServerInput {
        let who = Self.trimmed(user), file = Self.trimmed(keyFile)
        return ServerInput(id: id, name: Self.trimmed(name), proto: proto, address: Self.trimmed(address), port: portNumber,
                           user: who.isEmpty ? nil : who, auth: auth, keyFile: showsKeyFile && !file.isEmpty ? file : nil)
    }
}

/// The typed password is in no description, debug text or dump of a draft.
extension ServerDraft: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "ServerDraft(\(name), \(proto) \(address), \(auth), secret \(secret.isEmpty ? "empty" : "typed"))" }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: ["name": name, "protocol": proto, "address": address, "auth": auth, "secret": secret.isEmpty ? "" : "<hidden>"])
    }
}
