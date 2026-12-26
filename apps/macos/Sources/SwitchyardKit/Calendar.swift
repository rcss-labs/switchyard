import Foundation

// Calendar and held notifications (docs/api.md): what Core answers, the saved object, the words and everything that
// is decided, without any screen. GNOME and KDE follow the same words.

public struct CalendarSignIn: Codable, Sendable, Equatable {
    public enum State: String, Codable, Sendable {
        case waiting, failed
        public init(from d: Decoder) throws {
            self = State(rawValue: (try? d.singleValueContainer().decode(String.self)) ?? "") ?? .failed
        }
    }
    public var state: State
    public var problem: String?
    public init(state: State, problem: String? = nil) { self.state = state; self.problem = problem }
}

public struct CalendarEntry: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var primary: Bool
    public var on: Bool
    public init(id: String, name: String, primary: Bool = false, on: Bool) {
        self.id = id; self.name = name; self.primary = primary; self.on = on
    }
}

public struct CalendarAccount: Codable, Sendable, Equatable, Identifiable {
    public enum State: String, Codable, Sendable {
        case connected, refused, unreachable
        /// A state of a newer Core: nothing is offered for it.
        public init(from d: Decoder) throws {
            self = State(rawValue: (try? d.singleValueContainer().decode(String.self)) ?? "") ?? .unreachable
        }
    }
    public var account: String
    public var state: State
    public var problem: String?
    public var calendars: [CalendarEntry]
    public var id: String { account }
    public init(account: String, state: State, problem: String? = nil, calendars: [CalendarEntry] = []) {
        self.account = account; self.state = state; self.problem = problem; self.calendars = calendars
    }
}

public struct CalendarAccounts: Codable, Sendable, Equatable {
    public var clientId: String?
    public var signIn: CalendarSignIn?
    public var accounts: [CalendarAccount]
    public var checkedAt: Date?
    enum CodingKeys: String, CodingKey { case clientId = "client_id", signIn = "sign_in", accounts, checkedAt = "checked_at" }
    public init(clientId: String? = nil, signIn: CalendarSignIn? = nil, accounts: [CalendarAccount] = [], checkedAt: Date? = nil) {
        self.clientId = clientId; self.signIn = signIn; self.accounts = accounts; self.checkedAt = checkedAt
    }
}

/// `title` here and in `CalendarMeeting` is a stranger's text: it is only ever shown as it is.
public struct CalendarNext: Codable, Sendable, Equatable {
    public var title: String
    public var start: Date
    public var end: Date
    public var joinUrl: String?
    public var url: String?
    enum CodingKeys: String, CodingKey { case title, start, end, joinUrl = "join_url", url }
    public init(title: String, start: Date, end: Date, joinUrl: String? = nil, url: String? = nil) {
        self.title = title; self.start = start; self.end = end; self.joinUrl = joinUrl; self.url = url
    }
}

public struct CalendarMeeting: Codable, Sendable, Equatable {
    public var title: String
    public var until: Date
    public init(title: String, until: Date) { self.title = title; self.until = until }
}

public struct CalendarNow: Codable, Sendable, Equatable {
    public var next: CalendarNext?
    public var freeMinutes: Int?
    public var meeting: CalendarMeeting?
    public var problem: String?
    enum CodingKeys: String, CodingKey { case next, freeMinutes = "free_minutes", meeting, problem }
    public init(next: CalendarNext? = nil, freeMinutes: Int? = nil, meeting: CalendarMeeting? = nil, problem: String? = nil) {
        self.next = next; self.freeMinutes = freeMinutes; self.meeting = meeting; self.problem = problem
    }
}

public struct Hold: Codable, Sendable, Equatable {
    public enum Reason: String, Codable, Sendable {
        case meeting, manual
        public init(from d: Decoder) throws {
            self = Reason(rawValue: (try? d.singleValueContainer().decode(String.self)) ?? "") ?? .manual
        }
    }
    public var on: Bool
    public var reason: Reason?
    public var until: Date?
    public var held: Int
    public init(on: Bool, reason: Reason? = nil, until: Date? = nil, held: Int) {
        self.on = on; self.reason = reason; self.until = until; self.held = held
    }
}

/// `Settings.calendar`. `settings.save` replaces it whole, so it is kept as it came, with what this app does not
/// know, and only what the owner changes is written into it.
public struct CalendarSettings: Codable, Sendable, Equatable, Hashable {
    private var fields: [String: JSONValue]

    private static let defaults: [String: JSONValue] = [
        "hold": true, "without_guests": false, "focus_time": false, "before_minutes": 10, "calendars": [],
    ]
    public init() { fields = Self.defaults }
    public init(from d: Decoder) throws {
        fields = Self.defaults.merging(try d.singleValueContainer().decode([String: JSONValue].self)) { $1 }
    }
    public func encode(to e: Encoder) throws {
        var c = e.singleValueContainer()
        try c.encode(fields)
    }

    private func flag(_ key: String) -> Bool { (fields[key] ?? Self.defaults[key])?.boolValue ?? false }
    public var hold: Bool { get { flag("hold") } set { fields["hold"] = .bool(newValue) } }
    public var withoutGuests: Bool { get { flag("without_guests") } set { fields["without_guests"] = .bool(newValue) } }
    public var focusTime: Bool { get { flag("focus_time") } set { fields["focus_time"] = .bool(newValue) } }
    public var beforeMinutes: Int {
        get { if case .number(let n)? = fields["before_minutes"] { Int(n) } else { 10 } }
        set { fields["before_minutes"] = .number(Double(newValue)) }
    }

    // MARK: Calendars the owner changed

    private var entries: [JSONValue] { if case .array(let a)? = fields["calendars"] { a } else { [] } }
    private static func isEntry(_ value: JSONValue, _ account: String, _ id: String) -> Bool {
        value["account"]?.stringValue == account && value["id"]?.stringValue == id
    }
    private func entry(_ account: String, _ id: String) -> JSONValue? { entries.first { Self.isEntry($0, account, id) } }

    public var choices: [JSONValue] { entries }
    /// What the owner chose; nil when the calendar is not named.
    public func choice(account: String, id: String) -> Bool? { entry(account, id)?["on"]?.boolValue }

    private mutating func put(_ account: String, _ id: String, _ value: JSONValue?) {
        var all = entries
        if let i = all.firstIndex(where: { Self.isEntry($0, account, id) }) {
            if let value { all[i] = value } else { all.remove(at: i) }
        } else if let value {
            all.append(value)
        }
        fields["calendars"] = .array(all)
    }

    /// A switch of one calendar.
    public mutating func turn(account: String, id: String, on: Bool) {
        var object: [String: JSONValue] = ["account": .string(account), "id": .string(id)]
        if case .object(let known)? = entry(account, id) { object = known }
        object["on"] = .bool(on)
        put(account, id, .object(object))
    }
}

/// One switch of the card, on its way to Core.
public enum CalendarEdit: Equatable, Sendable {
    case hold(Bool), withoutGuests(Bool), focusTime(Bool)
    /// "Tell me before a meeting": 10 minutes or off.
    case before(Bool)
    case calendar(account: String, id: String, on: Bool)

    func apply(to settings: inout CalendarSettings) {
        switch self {
        case .hold(let on): settings.hold = on
        case .withoutGuests(let on): settings.withoutGuests = on
        case .focusTime(let on): settings.focusTime = on
        case .before(let on): settings.beforeMinutes = on ? 10 : 0
        case .calendar(let account, let id, let on): settings.turn(account: account, id: id, on: on)
        }
    }
}

/// What is typed into "Client ID" and "Client secret".
public struct CalendarClientForm: Equatable, Sendable {
    public var clientId = ""
    /// Cleared as soon as it is sent.
    public var secret = "" { didSet { pasteAgain = false } }
    public private(set) var sending = false
    /// A save with a secret failed: saving what is left would remove the stored one.
    private var pasteAgain = false
    private var sentSecret = false

    public init(clientId: String = "") { self.clientId = clientId }

    public var canSave: Bool { !sending && !pasteAgain && !clientId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// `replacing`: a client is stored already.
    public func hint(replacing: Bool) -> String? {
        if pasteAgain { return CalendarWords.pasteAgain }
        return replacing && secret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? CalendarWords.noSecret : nil
    }

    /// What to send, or nil when nothing may be sent now.
    public mutating func take() -> (id: String, secret: String)? {
        guard canSave else { return nil }
        let taken = (id: clientId, secret: secret)
        sentSecret = !secret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        secret = ""
        sending = true
        return taken
    }

    public mutating func answered(saved: Bool) {
        if saved { return self = CalendarClientForm() }
        sending = false
        pasteAgain = sentSecret
    }
}

public enum CalendarLinks {
    /// The address of a sign-in: Google's, or that of a stand-in on this computer.
    public static func mayOpen(_ address: String) -> Bool {
        guard let url = URL(string: address), url.user == nil, url.password == nil else { return false }
        if address.hasPrefix("https://accounts.google.com/") { return url.host == "accounts.google.com" }
        return address.hasPrefix("http://127.0.0.1:") && url.host == "127.0.0.1"
    }

    /// What "Join" opens: only `https`.
    public static func join(_ address: String?) -> URL? {
        guard let address, let url = URL(string: address), url.scheme?.lowercased() == "https", url.host?.isEmpty == false else { return nil }
        return url
    }
}

/// The one row above the Inbox.
public struct HoldRowText: Equatable, Sendable {
    public enum Button: Equatable, Sendable {
        /// "Show them now".
        case release
        /// "Settings", at Sources.
        case settings
        /// "Join".
        case join(URL)

        public var title: String {
            switch self {
            case .release: "Show them now"
            case .settings: "Settings"
            case .join: "Join"
            }
        }
    }
    public var text: String
    public var button: Button?
    public init(text: String, button: Button?) { self.text = text; self.button = button }

    /// The first of the forms of docs/api.md that applies at `clock`, or no row.
    public static func of(now: CalendarNow?, hold: Hold?, clock: Date,
                          locale: Locale = .current, timeZone: TimeZone = .current) -> HoldRowText? {
        let format = DateFormatter()
        format.locale = locale
        format.timeZone = timeZone
        format.dateStyle = .none
        format.timeStyle = .short
        func time(_ date: Date) -> String { format.string(from: date) }
        // What is over by this clock is not told any more: Core may not have said so yet.
        let meeting = now?.meeting.flatMap { $0.until > clock ? $0 : nil }

        if let hold, hold.on {
            if hold.reason == .meeting, let meeting {
                let held = hold.held == 0 ? "notifications are held" : "\(hold.held) \(hold.held == 1 ? "notification" : "notifications") held"
                return HoldRowText(text: "In a meeting until \(time(meeting.until)): \(meeting.title) · \(held)", button: .release)
            }
            var text = "Notifications are held"
            if let until = hold.until { text += " until \(time(until))" }
            if hold.held > 0 { text += " · \(hold.held) held" }
            return HoldRowText(text: text, button: .release)
        }
        if let problem = now?.problem { return HoldRowText(text: "Google Calendar: \(problem)", button: .settings) }
        if let meeting { return HoldRowText(text: "In a meeting until \(time(meeting.until)): \(meeting.title)", button: nil) }
        guard let next = now?.next, next.end > clock else { return nil }
        let minutes = max(0, Int(next.start.timeIntervalSince(clock) / 60))
        let free = minutes == 0 ? "Now" : "Free for \(minutes) \(minutes == 1 ? "minute" : "minutes")"
        let length = Int(next.end.timeIntervalSince(next.start) / 60)
        return HoldRowText(text: "\(free) · \(next.title) at \(time(next.start)) (\(length) min)",
                           button: CalendarLinks.join(next.joinUrl).map(Button.join))
    }
}

/// The entry of the menu bar.
public struct HoldMenu: Equatable, Sendable {
    public var title: String
    /// It ends the hold; otherwise it holds for an hour.
    public var releases: Bool

    public init?(_ hold: Hold?, supported: Bool) {
        guard supported, let hold else { return nil }
        releases = hold.on
        title = hold.on ? "Show held notifications (\(hold.held))" : "Hold notifications for an hour"
    }
}

/// What the card shows, from what Core answered.
public struct CalendarCardContent: Equatable, Sendable {
    public struct Account: Equatable, Sendable, Identifiable {
        public var account: CalendarAccount
        public var words: String
        public var offersSignIn: Bool
        public var id: String { account.account }
    }
    public enum SignIn: Equatable, Sendable {
        case waiting
        case failed(String)
    }
    public var connected: Bool
    /// The steps, the link to Google Cloud and the two fields.
    public var showsSetup: Bool
    public var clientId: String
    public var accounts: [Account]
    public var signIn: SignIn?
    /// The sentence that goes before the first sign-in.
    public var showsUnverified: Bool

    public init(_ answer: CalendarAccounts) {
        clientId = answer.clientId ?? ""
        showsSetup = clientId.isEmpty
        connected = answer.accounts.contains { $0.state == .connected }
        showsUnverified = answer.accounts.isEmpty
        accounts = answer.accounts.map { account in
            let words = switch account.state {
            case .connected: "Connected"
            case .refused: "Sign in again"
            case .unreachable: "Not reachable"
            }
            return Account(account: account, words: words, offersSignIn: account.state == .refused)
        }
        signIn = answer.signIn.map { $0.state == .waiting ? .waiting : .failed($0.problem ?? CalendarWords.signInFailed) }
    }
}

public enum CalendarWords {
    public static let title = "Google Calendar"
    public static let connected = "Connected"
    public static let steps = [
        "Make a project in Google Cloud.",
        "Switch on the Google Calendar API.",
        "Set up the consent screen as \"External\" and publish it (\"In production\").",
        "Create a client of type \"Desktop app\".",
        "Paste its ID and secret here.",
    ]
    public static let cloudTitle = "Open Google Cloud"
    public static let cloudPage = URL(string: "https://console.cloud.google.com/")!
    public static let clientIdField = "Client ID"
    public static let secretField = "Client secret"
    public static let save = "Save"
    public static let client = "Client"
    public static let change = "Change"
    public static let signIn = "Sign in"
    public static let addAccount = "Add account"
    public static let remove = "Remove"
    public static let unverified = "Google will say it has not verified this app. It is your own project."
    public static let waiting = "Waiting for the sign-in in your browser…"
    public static let signInFailed = "Sign-in failed."
    public static let badAddress = "The sign-in address is not Google's, so it was not opened."
    public static let hold = "Hold notifications during meetings"
    public static let withoutGuests = "Also events without guests"
    public static let focusTime = "Also focus time"
    public static let before = "Tell me before a meeting when agents wait"
    public static let checked = "Checked every 5 minutes. Read only."
    public static let withdraw = "Remove and Disconnect delete the login here. To withdraw the permission at Google too:"
    public static let noSecret = "Without a secret the stored one is removed."
    public static let pasteAgain = "Paste the secret again."
    public static let notConnected = "Not connected"
    public static let permissionsTitle = "myaccount.google.com/connections"
    public static let permissionsPage = URL(string: "https://myaccount.google.com/connections")!
    public static let disconnect = "Disconnect"
    public static let disconnectTitle = "Disconnect Google Calendar?"
    public static let disconnectMessage = "The client, every account and every login are removed here. To withdraw the permission at Google too, go to https://myaccount.google.com/connections."
}
