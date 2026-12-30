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

// "Databases": a database is a server with the protocol `postgres` or `mongodb` and these fields beside.

/// What is shown of a stored CA file; its text is in no answer.
public struct ServerCaPrint: Codable, Sendable, Equatable {
    public var name: String
    public var certificates: Int
    public var sha256: String
    public init(name: String, certificates: Int, sha256: String) { self.name = name; self.certificates = certificates; self.sha256 = sha256 }

    public var words: String {
        let count = "\(certificates) certificate\(certificates == 1 ? "" : "s")"
        return name.isEmpty ? count : "\(CopyText.visible(name)) · \(count)"
    }
}

public struct ServerTls: Codable, Sendable, Equatable {
    /// `public`, `ca`, `pinned` or `none`.
    public var mode: String
    public var ca: ServerCaPrint?
    public init(mode: String, ca: ServerCaPrint? = nil) { self.mode = mode; self.ca = ca }
}

public struct ServerAwsLogin: Codable, Sendable, Equatable {
    public var profile: String
    public var region: String
    public init(profile: String, region: String) { self.profile = profile; self.region = region }
}

public struct ServerLimits: Codable, Sendable, Equatable {
    public var seconds: Int
    public var rows: Int
    public init(seconds: Int = 30, rows: Int = 500) { self.seconds = seconds; self.rows = rows }
}

/// What the last check of a database's login found.
public struct ServerAccess: Codable, Sendable, Equatable {
    public var checkedAt: Date?
    public var readsOnly: Bool
    public var findings: [String]?
    public init(checkedAt: Date? = nil, readsOnly: Bool, findings: [String]? = nil) {
        self.checkedAt = checkedAt; self.readsOnly = readsOnly; self.findings = findings
    }
    enum CodingKeys: String, CodingKey { case checkedAt = "checked_at", readsOnly = "reads_only", findings }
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
    public var database: String?
    public var tls: ServerTls?
    /// The id of the SSH server a database is reached through.
    public var through: String?
    public var aws: ServerAwsLogin?
    public var limits: ServerLimits?
    public var hide: [String]?
    public var access: ServerAccess?
    /// In an agent's list only: it is saved in Settings and lent to the agent.
    public var saved: Bool?

    public init(id: String, name: String, proto: String, address: String, port: Int? = nil, user: String? = nil, auth: String,
                keyFile: String? = nil, hasSecret: Bool = false, hostKey: ServerHostKey = ServerHostKey(), state: String = "new",
                problem: ServerProblem? = nil, workedAt: Date? = nil, database: String? = nil, tls: ServerTls? = nil, through: String? = nil,
                aws: ServerAwsLogin? = nil, limits: ServerLimits? = nil, hide: [String]? = nil, access: ServerAccess? = nil) {
        self.id = id; self.name = name; self.proto = proto; self.address = address; self.port = port; self.user = user
        self.auth = auth; self.keyFile = keyFile; self.hasSecret = hasSecret; self.hostKey = hostKey; self.state = state
        self.problem = problem; self.workedAt = workedAt
        self.database = database; self.tls = tls; self.through = through; self.aws = aws; self.limits = limits
        self.hide = hide; self.access = access
    }

    enum CodingKeys: String, CodingKey {
        case id, name, proto = "protocol", address, port, user, auth, keyFile = "key_file", hasSecret = "has_secret"
        case hostKey = "host_key", state, problem, workedAt = "worked_at"
        case database, tls, through, aws, limits, hide, access, saved
    }

    /// It is changed in Settings, and Core refuses a change from the agent's panel.
    public var isLent: Bool { saved == true }

    public var protocolWord: String {
        switch proto {
        case "ssh": "SSH"
        case "rdp": "RDP"
        case "postgres": "Postgres"
        case "mongodb": "MongoDB"
        default: CopyText.visible(proto)
        }
    }

    /// `user@address`, the port when one is set, and a database's `/ name`.
    public var destination: String {
        let who = user.map { "\(CopyText.visible($0))@" } ?? ""
        let name = database.map { " / \(CopyText.visible($0))" } ?? ""
        return who + CopyText.visible(address) + (port.map { ", port \($0)" } ?? "") + name
    }

    /// A database's second line, "through NAME · N s, N rows"; nil for anything else.
    public func route(in view: AgentServers) -> String? {
        guard view.offeredDatabaseProtocols.contains(proto) else { return nil }
        let limits = limits ?? ServerLimits()
        let way = through.flatMap { id in view.servers.first { $0.id == id } }.map { "through \(CopyText.visible($0.name)) · " } ?? ""
        return way + "\(limits.seconds) s, \(limits.rows) rows"
    }

    /// The state in a few words, as all three apps write it.
    public var stateWords: String {
        if keyChanged { return "Key changed" }
        switch state {
        // It answered, and the password was not tried: `workedAt` is when.
        case "new": return problem?.kind == "reached" ? Self.since("Answers", workedAt) : "Not tried yet"
        case "ready":
            if let access, access.readsOnly { return Self.since("Reads only", workedAt ?? access.checkedAt) }
            return Self.since("Ready", workedAt)
        case "needs_you": return "Needs you"
        case "unreachable": return "Not reachable"
        default: return CopyText.visible(state)
        }
    }

    private static func since(_ word: String, _ at: Date?) -> String {
        guard let at else { return word }
        let when = Calendar.current.isDateInToday(at) ? at.formatted(date: .omitted, time: .shortened) : at.formatted(.dateTime.day().month())
        return "\(word) · \(when)"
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
        guard !finished, !isLent else { return ServerActions() }
        let known = view.offeredProtocols.contains(proto) || view.offeredDatabaseProtocols.contains(proto)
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
    /// What the owner runs to update the host the agent is on, when that is what keeps the servers from use.
    public var updateCommand: String?

    /// `postgres` and `mongodb`, where a database can be used; left out by a Core or a Runner that knows none.
    public var databaseProtocols: [String]?
    /// Core's text, by protocol, of how to make a login that can only read.
    public var databaseHowto: [String: String]?

    public init(servers: [AgentServer] = [], protocols: [String] = ["ssh", "rdp"], computer: String = "this computer",
                secretStore: String = "Keychain", usable: Bool = true, note: String? = nil, rdpProgram: RdpProgram? = nil) {
        self.servers = servers; self.protocols = protocols; self.computer = computer; self.secretStore = secretStore
        self.usable = usable; self.note = note; self.rdpProgram = rdpProgram
    }

    enum CodingKeys: String, CodingKey {
        case servers, protocols, computer, secretStore = "secret_store", usable, note, rdpProgram = "rdp_program"
        case updateCommand = "update_command", databaseProtocols = "database_protocols", databaseHowto = "database_howto"
    }

    /// What Core can do and this app knows.
    public var offeredProtocols: [String] { protocols.filter { $0 == "ssh" || $0 == "rdp" } }

    public var offeredDatabaseProtocols: [String] { (databaseProtocols ?? []).filter { $0 == "postgres" || $0 == "mongodb" } }

    /// How the agent reaches what the list names; of databases only where there can be one.
    public static func reach(_ view: AgentServers?) -> String {
        let servers = "This agent reaches them by name: yard connect NAME"
        return view?.offeredDatabaseProtocols.isEmpty == false ? servers + ", or yard query NAME for a database" : servers
    }

    public static let installFreeRDP = "brew install freerdp"
}

/// `server.tls` of a save. The text of a CA file is in no description or dump: a private key may be in it by mistake.
public struct ServerTlsInput: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var mode: String
    /// The PEM text; nil keeps the stored one.
    public var ca: String?
    public init(mode: String, ca: String? = nil) { self.mode = mode; self.ca = ca }
    public var description: String { "ServerTlsInput(\(mode), ca \(ca.map { "\($0.utf8.count) bytes" } ?? "none"))" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: ["mode": mode, "caBytes": ca?.utf8.count ?? 0]) }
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
    public var database: String?
    public var tls: ServerTlsInput?
    public var caName: String?
    public var through: String?
    public var aws: ServerAwsLogin?
    public var limits: ServerLimits?
    public var hide: [String]

    public init(id: String? = nil, name: String, proto: String, address: String, port: Int? = nil, user: String? = nil, auth: String, keyFile: String? = nil,
                database: String? = nil, tls: ServerTlsInput? = nil, caName: String? = nil, through: String? = nil,
                aws: ServerAwsLogin? = nil, limits: ServerLimits? = nil, hide: [String] = []) {
        self.database = database; self.tls = tls; self.caName = caName; self.through = through; self.aws = aws
        self.limits = limits; self.hide = hide
        self.id = id; self.name = name; self.proto = proto; self.address = address; self.port = port; self.user = user
        self.auth = auth; self.keyFile = keyFile
    }

    var params: JSONValue {
        var p: [String: JSONValue] = ["name": .string(name), "protocol": .string(proto), "address": .string(address), "auth": .string(auth)]
        if let id { p["id"] = .string(id) }
        if let port { p["port"] = .number(Double(port)) }
        if let user { p["user"] = .string(user) }
        if let keyFile { p["key_file"] = .string(keyFile) }
        if let database { p["database"] = .string(database) }
        if let tls {
            var t: [String: JSONValue] = ["mode": .string(tls.mode)]
            if let ca = tls.ca { t["ca"] = .string(ca) }
            p["tls"] = .object(t)
        }
        if let caName { p["ca_name"] = .string(caName) }
        if let through { p["through"] = .string(through) }
        if let aws { p["aws"] = .object(["profile": .string(aws.profile), "region": .string(aws.region)]) }
        if let limits { p["limits"] = .object(["seconds": .number(Double(limits.seconds)), "rows": .number(Double(limits.rows))]) }
        if !hide.isEmpty { p["hide"] = .array(hide.map(JSONValue.string)) }
        return .object(p)
    }
}

/// The field of the form a refusal of Core's is about, as its `data.field` names it.
public enum ServerField: String, Hashable, Sendable {
    case name, protocolField = "protocol", address, port, user, auth, keyFile = "key_file", secret
    case database, tls, through, aws, limits, hide

    /// A field that only the form of a database has.
    public var isOfDatabase: Bool {
        switch self {
        case .database, .tls, .through, .aws, .limits, .hide: true
        default: false
        }
    }
}

/// What is typed into "Add server" and "Edit".
public struct ServerDraft: Equatable, Sendable {
    public struct Choice: Equatable, Sendable, Identifiable {
        public var id: String
        public var label: String
        public init(id: String, label: String) { self.id = id; self.label = label }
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

/// What is typed into "Add database" and "Edit database". What is offered, and what is sent, is decided here.
public struct DatabaseDraft: Equatable, Sendable {
    public typealias Choice = ServerDraft.Choice

    public var id: String?
    public var name = ""
    /// `postgres` or `mongodb`.
    public var kind = "postgres" {
        didSet { if !Self.signInWays(kind: kind).contains(where: { $0.id == auth }) { auth = "password" } }
    }
    public var address = ""
    public var port = ""
    public var database = ""
    public var user = ""
    public var auth = "password" {
        didSet {
            guard auth != oldValue else { return }
            secret = ""; replacing = false; forgets = false
            keepCertificateOffered()
        }
    }
    public var profile = ""
    public var region = ""
    /// The id of an SSH server of this agent; empty is directly.
    public var through = "" { didSet { keepCertificateOffered() } }
    /// `tls.mode`.
    public var certificate = "public"
    public var seconds = "30"
    public var rows = "500"
    /// Column names, separated by commas.
    public var hide = ""
    /// Only what is typed here now: Core never gives a stored one back.
    public var secret = ""
    /// What Core holds one for: it deletes the password with the protocol as with the way of signing in.
    private var savedFor: String?
    private var savedKind: String?
    private var replacing = false
    public private(set) var forgets = false
    /// The CA file Core holds.
    private var savedCa: ServerCaPrint?
    /// The one chosen now: sent, never shown.
    private var caName: String?
    private var caText: String?
    public private(set) var caProblem: String?

    public static let maxCaBytes = 512 * 1024

    public init() {}

    public init(_ server: AgentServer) {
        id = server.id; name = server.name; kind = server.proto; address = server.address
        port = server.port.map(String.init) ?? ""; database = server.database ?? ""; user = server.user ?? ""; auth = server.auth
        profile = server.aws?.profile ?? ""; region = server.aws?.region ?? ""; through = server.through ?? ""
        certificate = server.tls?.mode ?? "public"; savedCa = server.tls?.ca
        let limits = server.limits ?? ServerLimits()
        seconds = String(limits.seconds); rows = String(limits.rows)
        hide = (server.hide ?? []).joined(separator: ", ")
        savedFor = server.hasSecret ? server.auth : nil
        savedKind = server.proto
    }

    // MARK: What is offered

    public static func kindWord(_ kind: String) -> String {
        AgentServer(id: "", name: "", proto: kind, address: "", auth: "").protocolWord
    }

    public static func signInWays(kind: String) -> [Choice] {
        let password = Choice(id: "password", label: "Password")
        return kind == "postgres" ? [password, Choice(id: "aws_sso", label: "AWS login (SSO profile)")] : [password]
    }

    /// "None" only through a server, and never with an AWS login, whose token needs a certificate.
    public static func certificateWays(through: String, signIn: String = "password") -> [Choice] {
        var ways = [Choice(id: "public", label: "Public authority"), Choice(id: "ca", label: "A CA file"),
                    Choice(id: "pinned", label: "This certificate only")]
        if !through.isEmpty && signIn != "aws_sso" { ways.append(Choice(id: "none", label: "None (only through a server)")) }
        return ways
    }

    private mutating func keepCertificateOffered() {
        if certificate == "none" && (through.isEmpty || auth == "aws_sso") { certificate = "public" }
    }

    /// "Directly", then every SSH server of this agent.
    public func throughChoices(in servers: [AgentServer]) -> [Choice] {
        [Choice(id: "", label: "Directly")] + servers.filter { $0.proto == "ssh" && $0.id != id }
            .map { Choice(id: $0.id, label: "through \(CopyText.visible($0.name))") }
    }

    public var portHint: String { kind == "mongodb" ? "27017" : "5432" }
    public var usesAws: Bool { auth == "aws_sso" }

    // MARK: The password

    private var takesSecret: Bool { auth == "password" }
    private var isSaved: Bool { savedFor == auth && savedKind == kind }
    public var showsSaved: Bool { takesSecret && isSaved && !replacing && !forgets }
    public var showsSecretField: Bool { takesSecret && !showsSaved && !(forgets && isSaved) }
    public var isReplacing: Bool { replacing && isSaved }
    public mutating func replaceSecret() { replacing = true; forgets = false }
    public mutating func forgetSecret() { forgets = true; replacing = false; secret = "" }
    public mutating func keepSecret() { forgets = false; replacing = false; secret = "" }
    public var secretToSend: String? { takesSecret && !secret.isEmpty ? secret : nil }

    // MARK: The CA file

    /// The file's name, and for a saved one how many certificates it holds.
    public var caWords: String? { caName.map(CopyText.visible) ?? savedCa?.words }

    /// Reads no more than it takes to know that a file is too big.
    public mutating func chooseCa(at url: URL) {
        do {
            let file = try FileHandle(forReadingFrom: url)
            defer { try? file.close() }
            var data = Data()
            while data.count <= Self.maxCaBytes, let more = try file.read(upToCount: Self.maxCaBytes + 1 - data.count), !more.isEmpty {
                data.append(more)
            }
            chooseCa(name: url.lastPathComponent, data: data)
        } catch {
            caName = nil; caText = nil
            caProblem = error.localizedDescription
        }
    }

    /// Core reads what is in it, and refuses what is no certificate.
    public mutating func chooseCa(name: String, data: Data) {
        guard !data.isEmpty, data.count <= Self.maxCaBytes else {
            caName = nil; caText = nil
            caProblem = data.isEmpty ? "This file is empty." : "This file is too big for a CA file."
            return
        }
        let plain = name.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) }
        caName = String(String(String.UnicodeScalarView(plain)).prefix(255))
        caText = String(decoding: data, as: UTF8.self)
        caProblem = nil
    }

    // MARK: What is sent

    private static func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
    private static func filled(_ text: String) -> String? { let t = trimmed(text); return t.isEmpty ? nil : t }

    private var portNumber: Int? { Int(Self.trimmed(port)).flatMap { (1...65535).contains($0) ? $0 : nil } }
    public var portProblem: String? {
        Self.trimmed(port).isEmpty || portNumber != nil ? nil : "A port is a number from 1 to 65535."
    }

    private static func limit(_ text: String, default value: Int, most: Int) -> Int? {
        let t = trimmed(text)
        return t.isEmpty ? value : Int(t).flatMap { (1...most).contains($0) ? $0 : nil }
    }
    private var limits: ServerLimits? {
        guard let s = Self.limit(seconds, default: 30, most: 600), let r = Self.limit(rows, default: 500, most: 10_000) else { return nil }
        return ServerLimits(seconds: s, rows: r)
    }
    public var limitsProblem: String? { limits == nil ? "The limits are 1 to 600 seconds and 1 to 10000 rows." : nil }

    /// Enough to send: Core has the rules for the rest.
    public var complete: Bool {
        Self.filled(name) != nil && Self.filled(address) != nil && portProblem == nil && limits != nil
            // The file the owner chose is not in it: saving would keep another one, or none.
            && !(certificate == "ca" && caProblem != nil)
    }

    public func input() -> ServerInput {
        let file = certificate == "ca" ? caText : nil
        return ServerInput(id: id, name: Self.trimmed(name), proto: kind, address: Self.trimmed(address), port: portNumber,
                           user: Self.filled(user), auth: auth, database: Self.filled(database),
                           tls: ServerTlsInput(mode: certificate, ca: file), caName: file == nil ? nil : caName,
                           through: through.isEmpty ? nil : through,
                           aws: usesAws ? ServerAwsLogin(profile: Self.trimmed(profile), region: Self.trimmed(region)) : nil,
                           limits: limits, hide: hide.split(separator: ",").compactMap { Self.filled(String($0)) })
    }
}

/// Neither the typed password nor the text of a CA file is in a description, debug text or dump.
extension DatabaseDraft: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "DatabaseDraft(\(name), \(kind) \(address), \(auth), secret \(secret.isEmpty ? "empty" : "typed"))" }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: ["name": name, "kind": kind, "address": address, "auth": auth, "certificate": certificate,
                                "secret": secret.isEmpty ? "" : "<hidden>"])
    }
}
