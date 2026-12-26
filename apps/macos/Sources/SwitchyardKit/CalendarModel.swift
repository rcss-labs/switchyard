import Foundation
import Observation

/// The calendar card, the row above the Inbox and the hold of the menu.
@MainActor @Observable
public final class CalendarModel {
    /// Core has the capability `calendar`. Without it nothing of the calendar is shown, asked or saved.
    public internal(set) var supported = false
    /// Core has the capability `hold`.
    public internal(set) var holdSupported = false
    /// nil until Core has answered.
    public private(set) var accounts: CalendarAccounts?
    public private(set) var now: CalendarNow?
    public private(set) var hold: Hold?
    /// Why the last thing done on the card did not happen.
    public private(set) var failure: String?
    /// Why the last `calendar.accounts` was not answered. What was read before stays.
    public private(set) var loadFailure: String?
    /// `calendar.set_client` is on its way: no second one is sent.
    public private(set) var savingClient = false
    /// `Settings.calendar` as it was last read.
    private var stored: CalendarSettings?
    /// The switches whose save Core has not yet answered.
    private var edits: [CalendarEdit] = []
    @ObservationIgnored private var saving = false
    @ObservationIgnored private var storedAt = 0
    /// The waits for a sign-in to end; tests put their own here.
    @ObservationIgnored var pause: @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    @ObservationIgnored private weak var store: AppStore?
    /// A sign-in of this app waits: its connection is open, and "Cancel" closes it.
    public private(set) var signingIn = false
    @ObservationIgnored private var client: CoreClient?
    @ObservationIgnored private var line: SignInLine?
    /// The question after which an answer of `calendar.accounts` can tell that the sign-in ended. nil until Core
    /// has given the address: an answer asked before that knows nothing of it.
    @ObservationIgnored private var listening: Int?
    /// A sign-in was closed here and Core has not yet answered without it.
    @ObservationIgnored private var closed = false
    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var accountsAt = 0
    @ObservationIgnored private var nowAt = 0
    @ObservationIgnored private var holdAt = 0

    init() {}
    func attach(_ store: AppStore) { self.store = store; client = store.client }

    public var menu: HoldMenu? { HoldMenu(hold, supported: holdSupported) }

    public func row(clock: Date, locale: Locale = .current, timeZone: TimeZone = .current) -> HoldRowText? {
        HoldRowText.of(now: supported ? now : nil, hold: holdSupported ? hold : nil, clock: clock, locale: locale, timeZone: timeZone)
    }

    /// One `calendar.accounts`, one `calendar.now`, and the settings, which another app may have changed.
    public func load() async {
        guard supported, let client else { return }
        asked += 1
        let mine = asked
        async let listed = client.calendarAccounts()
        async let current = try? client.calendarNow()
        async let settings = try? client.getSettings()
        do {
            let new = try await listed
            take(new, asked: mine)
        } catch {
            if mine > accountsAt { loadFailure = error.localizedDescription }
        }
        if let new = await current, mine > nowAt { nowAt = mine; now = new }
        if let new = await settings, mine > storedAt { storedAt = mine; stored = new.calendar }
    }

    // MARK: Switches

    /// The switches: what is stored, with what is on its way on top.
    public var switches: CalendarSettings {
        var out = stored ?? CalendarSettings()
        for edit in edits { edit.apply(to: &out) }
        return out
    }

    /// Core says whether a calendar is on; only a switch on its way lies over it.
    public func isOn(_ entry: CalendarEntry, of account: String) -> Bool {
        for edit in edits.reversed() {
            if case .calendar(account, entry.id, let on) = edit { return on }
        }
        return entry.on
    }

    /// Saves `calendar` whole, as it is stored now with the switch on top, and nothing else. One save at a time.
    public func set(_ edit: CalendarEdit) async {
        guard supported, let client else { return }
        failure = nil
        edits.append(edit)
        guard !saving else { return }
        saving = true
        defer { saving = false }
        while !edits.isEmpty {
            let sent = edits
            do {
                var calendar = try await client.getSettings().calendar ?? CalendarSettings()
                for edit in sent { edit.apply(to: &calendar) }
                let saved = try await client.saveSettings(changes: ["calendar": try JSONValue(encoding: calendar)])
                asked += 1
                storedAt = asked
                stored = saved.calendar
                // Before the switch lets go: Core's `on` is then the new one.
                await load()
            } catch {
                failure = error.localizedDescription
            }
            edits.removeFirst(sent.count)
        }
    }

    public func loadHold() async {
        guard holdSupported, let client else { return }
        asked += 1
        let mine = asked
        if let new = try? await client.hold() { take(new, asked: mine) }
    }

    private func take(_ new: CalendarAccounts, asked mine: Int) {
        guard mine > accountsAt else { return }
        accountsAt = mine
        accounts = new
        loadFailure = nil
        if let listening, mine > listening, new.signIn?.state != .waiting { closeSignIn() }
    }

    private func take(_ new: Hold, asked mine: Int) {
        guard mine > holdAt else { return }
        holdAt = mine
        hold = new
    }

    /// For snapshots and previews only: shows this without asking Core.
    public func preview(accounts: CalendarAccounts? = nil, now: CalendarNow? = nil, hold: Hold? = nil, signingIn: Bool = false) {
        asked += 1
        (accountsAt, nowAt, holdAt, storedAt) = (asked, asked, asked, asked)
        self.accounts = accounts
        self.now = now
        self.hold = hold
        self.signingIn = signingIn
    }

    // MARK: The client and the accounts

    /// false: it was not saved. The secret is sent and not kept.
    public func setClient(id: String, secret: String) async -> Bool {
        guard let client, !savingClient else { return false }
        savingClient = true
        defer { savingClient = false }
        failure = nil
        let id = id.trimmingCharacters(in: .whitespacesAndNewlines)
        let secret = secret.trimmingCharacters(in: .whitespacesAndNewlines)
        closeSignIn()
        await signInGone()
        return await change { try await client.setCalendarClient(id: id, secret: secret.isEmpty ? nil : secret) }
    }

    /// An empty client ID removes the client, every account and every token.
    public func disconnect() async { _ = await setClient(id: "", secret: "") }

    public func removeAccount(_ account: String) async {
        guard let client else { return }
        failure = nil
        _ = await change { try await client.removeCalendarAccount(account) }
    }

    private func change(_ call: () async throws -> CalendarAccounts) async -> Bool {
        do {
            let new = try await call()
            asked += 1
            take(new, asked: asked)
            return true
        } catch {
            failure = error.localizedDescription
            return false
        }
    }

    /// Core refuses `calendar.set_client` while a sign-in waits, and notices a closed connection a moment later.
    private func signInGone() async {
        guard closed || accounts?.signIn?.state == .waiting else { return }
        for _ in 0..<50 {
            await load()
            guard accounts?.signIn?.state == .waiting else { break }
            await pause(.milliseconds(100))
        }
        closed = false
    }

    // MARK: Sign-in

    /// The address the app opens in the browser, or nil. The connection stays open while the sign-in waits.
    public func signIn() async -> URL? {
        guard supported, let client else { return nil }
        closeSignIn()
        failure = nil
        let new: SignInLine
        do { new = try SignInLine(path: client.socketPath) } catch {
            failure = error.localizedDescription
            return nil
        }
        do {
            line = new
            signingIn = true
            let address = try await new.address(timeout: client.policy.requestTimeout)
            // "Cancel", or a newer sign-in, came meanwhile.
            guard line === new else { return nil }
            guard CalendarLinks.mayOpen(address), let url = URL(string: address) else {
                closeSignIn()
                failure = CalendarWords.badAddress
                return nil
            }
            listening = asked
            Task { await load() }
            // The connection ends before the sign-in does only when Core went away.
            Task {
                await new.ended()
                guard line === new else { return }
                closeSignIn()
                failure = CoreError.notConnected.errorDescription
            }
            return url
        } catch {
            // A newer sign-in, or "Cancel", took the line meanwhile: its state is not this one's to change.
            guard line === new else { return nil }
            closeSignIn()
            failure = error.localizedDescription
            return nil
        }
    }

    public func cancelSignIn() {
        closeSignIn()
        Task { await load() }
    }

    private func closeSignIn() {
        if line != nil { closed = true }
        line?.close()
        line = nil
        listening = nil
        signingIn = false
    }

    // MARK: The hold

    public func chooseMenu() async {
        guard let menu else { return }
        if menu.releases { await release() } else { await holdForAnHour() }
    }

    public func release() async { await changeHold { try await $0.releaseHold() } }
    private func holdForAnHour() async { await changeHold { try await $0.startHold(minutes: 60) } }

    private func changeHold(_ call: (CoreClient) async throws -> Hold) async {
        guard holdSupported, let client else { return }
        // A failure leaves the hold as Core has it, and the row and the menu keep saying so.
        do {
            let new = try await call(client)
            asked += 1
            take(new, asked: asked)
        } catch {
            store?.showToast(error.localizedDescription, isError: true)
            await loadHold()
        }
    }
}

/// The connection of one `calendar.sign_in`: Core cancels the sign-in when it closes.
private final class SignInLine: Sendable {
    private let connection: SocketConnection

    init(path: String) throws { connection = try SocketConnection.connect(path: path) }

    func close() { connection.close() }

    /// Returns when the connection is closed, by either side.
    func ended() async { for await _ in connection.lines {} }

    func address(timeout: Duration) async throws -> String {
        let request: JSONValue = ["jsonrpc": "2.0", "id": 1, "method": "calendar.sign_in", "params": .object([:])]
        try connection.send(try CoreJSON.encoder.encode(request))
        let connection = connection
        let late = OnceFlag()
        let timer = Task {
            try await Task.sleep(for: timeout)
            if late.take() { connection.close() }
        }
        defer { timer.cancel() }
        for await line in connection.lines {
            guard let answer = try? CoreJSON.decoder.decode(JSONValue.self, from: line), case .number(1)? = answer["id"] else { continue }
            if let url = answer["result"]?["url"]?.stringValue { return url }
            let code = if case .number(let n)? = answer["error"]?["code"] { Int(n) } else { -32603 }
            throw CoreError.rpc(code: code, message: answer["error"]?["message"]?.stringValue ?? CalendarWords.signInFailed)
        }
        // `take` fails when the timer had the flag.
        throw late.take() ? CoreError.notConnected : CoreError.timeout
    }
}
