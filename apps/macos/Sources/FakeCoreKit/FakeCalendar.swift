import Foundation
import SwitchyardKit

/// The calendar and the hold of the fake Core (docs/api.md, "Calendar and held notifications"), with invented
/// accounts and meetings only.
public struct FakeCalendar: Sendable {
    /// What the pictures and the tests show.
    public enum Scene: String, CaseIterable, Sendable {
        /// The card: without a client, with one, with two accounts, a sign-in waiting and one failed.
        case noClient, client, twoAccounts, signInWaiting, signInFailed
        /// The row above the Inbox in every form.
        case meetingHeld, manualHold, problem, meeting, free
    }
    static let clientId = "123456789012-example.apps.googleusercontent.com"

    /// false: a Core without `calendar` and `hold`.
    var offered = false
    var capabilities: [String] = []
    var failingAccounts = false
    /// A closed sign-in waits for this many more `calendar.accounts`; `ending` counts them.
    var lateReads = 0
    var ending: Int?
    var accounts = CalendarAccounts()
    var now = CalendarNow()
    var hold = Hold(on: false, held: 0)
    var signInAddress = "http://127.0.0.1:1/o/oauth2/v2/auth"
    /// Numbers the sign-ins, so that a closed connection cancels only its own.
    var signIn = 0
    var secrets: [String?] = []
    var minutes: [Int] = []

    public static let team = CalendarEntry(id: "team@group.calendar.google.com", name: "Team", on: false)
    static let dana = CalendarAccount(account: "dana@example.com", state: .connected, calendars: [
        CalendarEntry(id: "dana@example.com", name: "Dana", primary: true, on: true), team,
    ])
    static let work = CalendarAccount(account: "dana@work.example", state: .refused, problem: "A Google login has expired. Sign in again.", calendars: [
        CalendarEntry(id: "dana@work.example", name: "dana@work.example", primary: true, on: true),
    ])

    mutating func show(_ scene: Scene) {
        offered = true
        now = CalendarNow()
        hold = Hold(on: false, held: 0)
        let soon = Date().addingTimeInterval(48 * 60 + 30), later = Date().addingTimeInterval(20 * 60)
        accounts = CalendarAccounts(clientId: Self.clientId, accounts: [Self.dana])
        switch scene {
        case .noClient: accounts = CalendarAccounts()
        case .client: accounts.accounts = []
        case .twoAccounts: accounts.accounts = [Self.dana, Self.work]
        case .signInWaiting: accounts = CalendarAccounts(clientId: Self.clientId, signIn: CalendarSignIn(state: .waiting))
        case .signInFailed: accounts = CalendarAccounts(clientId: Self.clientId, signIn: CalendarSignIn(state: .failed, problem: "Sign-in was not finished."))
        case .meetingHeld:
            now.meeting = CalendarMeeting(title: "Sprint review", until: later)
            hold = Hold(on: true, reason: .meeting, until: later, held: 3)
        case .manualHold: hold = Hold(on: true, reason: .manual, until: later, held: 3)
        case .problem:
            accounts.accounts = [Self.dana, Self.work]
            now.problem = "dana@work.example must sign in again. Its meetings hold nothing."
        case .meeting: now.meeting = CalendarMeeting(title: "Sprint review", until: later)
        case .free:
            now.next = CalendarNext(title: "Sprint review", start: soon, end: soon.addingTimeInterval(30 * 60),
                                    joinUrl: "https://meet.google.com/abc-defg-hij")
            now.freeMinutes = 48
        }
    }
}

extension FakeCoreState {
    /// Turns the calendar and the hold on in this fake, in one scene.
    public func offerCalendar(_ scene: FakeCalendar.Scene, only: String? = nil) {
        lock.withLock {
            calendar.show(scene)
            calendar.capabilities = only.map { [$0] } ?? [Capabilities.calendar, Capabilities.hold]
        }
        emit?(.calendarChanged)
        emit?(.holdChanged)
    }

    public func failCalendarAccounts(_ failing: Bool) { lock.withLock { calendar.failingAccounts = failing } }
    public func endCalendarSignInLate(reads: Int) { lock.withLock { calendar.lateReads = reads } }
    /// As another app would have saved it.
    public func setStoredCalendar(_ new: CalendarSettings) { lock.withLock { settings.calendar = new } }
    public func setCalendarSignInAddress(_ address: String) { lock.withLock { calendar.signInAddress = address } }
    public var calendarSecrets: [String?] { lock.withLock { calendar.secrets } }
    public var heldMinutes: [Int] { lock.withLock { calendar.minutes } }
    public var savedCalendar: JSONValue? { lock.withLock { settings.calendar }.flatMap { try? JSONValue(encoding: $0) } }
    var calendarSignInToken: Int { lock.withLock { calendar.signIn } }

    /// The owner agreed at Google.
    public func finishCalendarSignIn() {
        lock.withLock {
            calendar.accounts.signIn = nil
            if !calendar.accounts.accounts.contains(where: { $0.account == FakeCalendar.dana.account }) {
                calendar.accounts.accounts.append(FakeCalendar.dana)
            }
        }
        emit?(.calendarChanged)
    }

    func calendarSignInClosed(_ token: Int) {
        let cancelled = lock.withLock {
            guard token == calendar.signIn, calendar.accounts.signIn?.state == .waiting else { return false }
            if calendar.lateReads > 0 {
                calendar.ending = calendar.lateReads
                return false
            }
            calendar.accounts.signIn = nil
            return true
        }
        if cancelled { emit?(.calendarChanged) }
    }

    func handleCalendar(method: String, params: JSONValue) throws -> JSONValue {
        let capability = method.hasPrefix("hold.") ? Capabilities.hold : Capabilities.calendar
        guard lock.withLock({ calendar.offered && calendar.capabilities.contains(capability) }) else {
            throw RPCFailure(-32601, "method not found: \(method)")
        }
        func accounts() throws -> JSONValue { try JSONValue(encoding: lock.withLock { calendar.accounts }) }
        func hold() throws -> JSONValue { try JSONValue(encoding: lock.withLock { calendar.hold }) }
        switch method {
        case "calendar.accounts":
            if lock.withLock({ calendar.failingAccounts }) { throw RPCFailure(-32603, "the key store cannot be read") }
            lock.withLock {
                guard let left = calendar.ending else { return }
                calendar.ending = left > 1 ? left - 1 : nil
                if left <= 1 { calendar.accounts.signIn = nil }
            }
            return try accounts()
        case "calendar.now": return try JSONValue(encoding: lock.withLock { calendar.now })
        case "calendar.set_client":
            let id = params["client_id"]?.stringValue ?? ""
            if lock.withLock({ calendar.accounts.signIn?.state == .waiting }) { throw RPCFailure(CoreError.conflictCode, "A sign-in waits.") }
            guard id.isEmpty || id.hasSuffix(".apps.googleusercontent.com") else { throw RPCFailure(-32602, "not a client ID of Google") }
            lock.withLock {
                if id.isEmpty {
                    calendar.accounts = CalendarAccounts()
                } else {
                    calendar.secrets.append(params["secret"]?.stringValue)
                    calendar.accounts.clientId = id
                }
            }
            emit?(.calendarChanged)
            return try accounts()
        case "calendar.sign_in":
            guard lock.withLock({ calendar.accounts.clientId != nil }) else { throw RPCFailure(CoreError.notFoundCode, "No client is set.") }
            let address = lock.withLock {
                calendar.signIn += 1
                calendar.ending = nil
                calendar.accounts.signIn = CalendarSignIn(state: .waiting)
                return calendar.signInAddress
            }
            emit?(.calendarChanged)
            return ["url": .string(address)]
        case "calendar.remove_account":
            let name = params["account"]?.stringValue ?? ""
            let found = lock.withLock {
                let before = calendar.accounts.accounts.count
                calendar.accounts.accounts.removeAll { $0.account == name }
                return calendar.accounts.accounts.count < before
            }
            guard found else { throw RPCFailure(CoreError.notFoundCode, "No such account.") }
            emit?(.calendarChanged)
            return try accounts()
        case "hold.get": return try hold()
        case "hold.start":
            guard case .number(let n)? = params["minutes"], (1...240).contains(Int(n)) else { throw RPCFailure(-32602, "minutes is 1 to 240") }
            lock.withLock {
                calendar.minutes.append(Int(n))
                calendar.hold = Hold(on: true, reason: .manual, until: Date().addingTimeInterval(n * 60), held: calendar.hold.held)
            }
            emit?(.holdChanged)
            return try hold()
        case "hold.release":
            lock.withLock { calendar.hold = Hold(on: false, held: 0) }
            emit?(.holdChanged)
            return try hold()
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
    }
}
