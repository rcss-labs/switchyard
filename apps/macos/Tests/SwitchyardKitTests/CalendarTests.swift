import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

private func fixture<T: Decodable>(_ name: String, as type: T.Type = T.self) throws -> T {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../../../crates/proto/tests/fixtures/\(name).json")
    return try CoreJSON.decoder.decode(T.self, from: Data(contentsOf: url))
}

private func at(_ time: String) -> Date { CoreJSON.parseDate("2026-12-26T\(time):00Z")! }

private let utc = TimeZone(identifier: "UTC")!
private let british = Locale(identifier: "en_GB")

private func row(_ now: CalendarNow?, _ hold: Hold?, at clock: String) -> HoldRowText? {
    HoldRowText.of(now: now, hold: hold, clock: at(clock), locale: british, timeZone: utc)
}

/// The calendar and held notifications (docs/api.md), against the fixtures and the fake Core.
@MainActor @Suite(.serialized) struct CalendarTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }
    private func sent(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func testTheAnswersReadAsTheFixtures() throws {
        let accounts: CalendarAccounts = try fixture("calendar_accounts")
        #expect(accounts.clientId == "123456789012-example.apps.googleusercontent.com")
        #expect(accounts.signIn == CalendarSignIn(state: .failed, problem: "Sign-in was not finished."))
        #expect(accounts.accounts.map(\.account) == ["dana@example.com", "dana@work.example"])
        #expect(accounts.accounts.map(\.state) == [.connected, .refused])
        #expect(accounts.accounts[0].calendars.map(\.on) == [true, false, false])
        #expect(accounts.checkedAt == at("13:10"))
        let now: CalendarNow = try fixture("calendar_now")
        #expect(now.next?.title == "Design talk" && now.next?.joinUrl == "https://meet.google.com/abc-defg-hij")
        #expect(now.freeMinutes == 48 && now.meeting == CalendarMeeting(title: "Sprint review", until: at("13:30")))
        let hold: Hold = try fixture("hold")
        #expect(hold == Hold(on: true, reason: .meeting, until: at("13:30"), held: 3))
    }

    @Test func testTheRowHasFourForms() {
        let meeting = CalendarMeeting(title: "**Sprint** <b>review</b>", until: at("15:30"))
        let next = CalendarNext(title: "Sprint review", start: at("15:00"), end: at("15:30"), joinUrl: "https://meet.google.com/abc")
        let held = Hold(on: true, reason: .meeting, until: at("16:00"), held: 3)
        let all = CalendarNow(next: next, freeMinutes: 48, meeting: meeting, problem: "dana@work.example must sign in again.")

        // The title is shown as it is, the time is the meeting's even when the hold lasts longer.
        #expect(row(all, held, at: "14:12") == HoldRowText(text: "In a meeting until 15:30: **Sprint** <b>review</b> · 3 notifications held", button: .release))
        #expect(row(all, Hold(on: true, reason: .meeting, until: at("16:00"), held: 1), at: "14:12")?.text.hasSuffix("· 1 notification held") == true)
        #expect(row(all, Hold(on: true, reason: .meeting, until: at("16:00"), held: 0), at: "14:12")?.text.hasSuffix("· notifications are held") == true)
        #expect(row(all, Hold(on: true, reason: .manual, until: at("16:10"), held: 3), at: "14:12")
                == HoldRowText(text: "Notifications are held until 16:10 · 3 held", button: .release))
        // A hold by a meeting of which nothing is known is told as any hold.
        #expect(row(nil, Hold(on: true, reason: .meeting, until: at("16:10"), held: 0), at: "14:12")
                == HoldRowText(text: "Notifications are held until 16:10", button: .release))
        let off = Hold(on: false, held: 0)
        #expect(row(all, off, at: "14:12") == HoldRowText(text: "Google Calendar: dana@work.example must sign in again.", button: .settings))
        #expect(row(CalendarNow(next: next, meeting: meeting), off, at: "14:12")
                == HoldRowText(text: "In a meeting until 15:30: **Sprint** <b>review</b>", button: nil))

        // The minutes are counted by the app's clock, not taken from the answer.
        let free = CalendarNow(next: next, freeMinutes: 48)
        #expect(row(free, off, at: "14:12")
                == HoldRowText(text: "Free for 48 minutes · Sprint review at 15:00 (30 min)", button: .join(URL(string: "https://meet.google.com/abc")!)))
        #expect(row(free, nil, at: "14:59")?.text == "Free for 1 minute · Sprint review at 15:00 (30 min)")
        #expect(row(free, nil, at: "15:00")?.text == "Now · Sprint review at 15:00 (30 min)")
        var plain = next
        plain.joinUrl = nil
        #expect(row(CalendarNow(next: plain, freeMinutes: 48), off, at: "14:12")?.button == nil)
        plain.joinUrl = "file:///etc/passwd"
        #expect(row(CalendarNow(next: plain, freeMinutes: 48), off, at: "14:12")?.button == nil)

        // Nothing to say, and what is over by the clock says nothing either.
        #expect(row(CalendarNow(), off, at: "14:12") == nil && row(nil, nil, at: "14:12") == nil)
        #expect(row(free, off, at: "15:30") == nil)
        #expect(row(CalendarNow(meeting: meeting), off, at: "15:30") == nil)
    }

    @Test func testOnlyGooglesAddressIsOpened() {
        #expect(CalendarLinks.mayOpen("https://accounts.google.com/o/oauth2/v2/auth?state=x"))
        #expect(CalendarLinks.mayOpen("http://127.0.0.1:4321/o/oauth2/v2/auth"))
        for other in ["http://accounts.google.com/", "https://accounts.google.com.example.com/", "https://accounts.google.com@example.com/",
                      "http://127.0.0.1:80@example.com/", "http://localhost:4321/", "http://127.0.0.1.example.com/", "file:///tmp/x", ""] {
            #expect(!CalendarLinks.mayOpen(other), "\(other)")
        }
        #expect(CalendarLinks.join("https://meet.google.com/abc") != nil)
        for other in ["http://meet.google.com/abc", "javascript:alert(1)", "https://", "", nil] as [String?] {
            #expect(CalendarLinks.join(other) == nil, "\(other ?? "nil")")
        }
    }

    @Test func testASwitchSavesTheWholeOfCalendar() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.twoAccounts) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.accounts != nil })
        // Another app changed a setting since this one read them: the save starts from what is stored now.
        var theirs = CalendarSettings()
        theirs.withoutGuests = true
        server.state.setStoredCalendar(theirs)
        await store.calendar.set(.focusTime(true))
        #expect(server.state.savedSettingsKeys.last == ["calendar"])
        #expect(server.state.savedCalendar == [
            "hold": true, "without_guests": true, "focus_time": true, "before_minutes": 10, "calendars": [],
        ])
        await store.calendar.set(.before(false))
        await store.calendar.set(.calendar(account: "dana@example.com", id: "team@group.calendar.google.com", on: true))
        #expect(server.state.savedCalendar == [
            "hold": true, "without_guests": true, "focus_time": true, "before_minutes": 0,
            "calendars": [["account": "dana@example.com", "id": "team@group.calendar.google.com", "on": true]],
        ])
        #expect(store.calendar.switches.hold && store.calendar.switches.beforeMinutes == 0 && store.calendar.failure == nil)
    }

    @Test func theAppsOtherSavesLeaveCalendarOut() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.twoAccounts) }
        defer { store.stop(); server.stop() }
        var draft = store.settings
        draft.pollIntervalSeconds = 60
        var calendar = CalendarSettings()
        calendar.focusTime = true
        draft.calendar = calendar
        #expect(await store.saveSettings(draft))
        #expect(server.state.savedSettingsKeys.last == ["poll_interval_seconds"])
    }

    @Test func coresOnWinsOverAStoredChoiceAndAChangeReadsTheSettings() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.twoAccounts) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.accounts != nil })
        let team = FakeCalendar.team
        var theirs = CalendarSettings()
        theirs.turn(account: "dana@example.com", id: team.id, on: true)
        theirs.focusTime = true
        server.state.setStoredCalendar(theirs)
        server.broadcast(.calendarChanged)
        #expect(await waitUntil { store.calendar.switches.focusTime })
        #expect(!store.calendar.isOn(team, of: "dana@example.com"))
    }

    @Test func testTheCardWithoutAClientShowsTheSteps() {
        let empty = CalendarCardContent(CalendarAccounts())
        #expect(empty.showsSetup && !empty.connected && empty.accounts.isEmpty && empty.showsUnverified && empty.signIn == nil)
        #expect(CalendarWords.steps.count == 5)
        #expect(CalendarCardContent(CalendarAccounts(clientId: "")).showsSetup)
        let client = CalendarCardContent(CalendarAccounts(clientId: "x.apps.googleusercontent.com"))
        #expect(!client.showsSetup && client.showsUnverified && !client.connected)
    }

    @Test func testAnExpiredAccountOffersSignIn() throws {
        let card = CalendarCardContent(try fixture("calendar_accounts"))
        #expect(card.connected && !card.showsSetup && !card.showsUnverified)
        #expect(card.accounts.map(\.words) == ["Connected", "Sign in again"])
        #expect(card.accounts.map(\.offersSignIn) == [false, true])
        #expect(card.signIn == .failed("Sign-in was not finished."))
        let away = CalendarCardContent(CalendarAccounts(clientId: "c", accounts: [CalendarAccount(account: "dana@example.com", state: .unreachable)]))
        #expect(away.accounts.map(\.words) == ["Not reachable"] && !away.connected)
    }

    @Test func testTheMenuEntryStartsAndEndsAHold() async throws {
        #expect(HoldMenu(nil, supported: true) == nil)
        #expect(HoldMenu(Hold(on: false, held: 0), supported: false) == nil)
        #expect(HoldMenu(Hold(on: false, held: 0), supported: true)?.title == "Hold notifications for an hour")
        let (server, store) = try await loaded { $0.offerCalendar(.noClient) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.menu != nil })
        await store.calendar.chooseMenu()
        #expect(server.state.heldMinutes == [60])
        #expect(store.calendar.menu?.title == "Show held notifications (0)")
        await store.calendar.chooseMenu()
        #expect(sent(server, "hold.release") == 1 && store.calendar.hold?.on == false)
    }

    @Test func testWithoutTheCapabilityNothingIsShown() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await store.calendar.load()
        await store.calendar.loadHold()
        #expect(!store.calendar.supported && !store.calendar.holdSupported)
        #expect(store.calendar.menu == nil && store.calendar.row(clock: Date()) == nil)
        #expect(!server.receivedMethods.contains { $0.hasPrefix("calendar.") || $0.hasPrefix("hold.") })
        var draft = store.settings
        draft.pollIntervalSeconds = 60
        draft.calendar = CalendarSettings()
        #expect(await store.saveSettings(draft))
        #expect(server.state.savedSettingsKeys.last == ["poll_interval_seconds"])
    }

    @Test func aChangeAsksOnceAndAHoldChangeAsksTheHold() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.twoAccounts) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.accounts != nil && store.calendar.now != nil && store.calendar.hold != nil })
        let before = (sent(server, "calendar.accounts"), sent(server, "calendar.now"), sent(server, "hold.get"))
        server.broadcast(.calendarChanged)
        #expect(await waitUntil { sent(server, "calendar.accounts") == before.0 + 1 && sent(server, "calendar.now") == before.1 + 1 })
        server.broadcast(.holdChanged)
        #expect(await waitUntil { sent(server, "hold.get") == before.2 + 1 })
        // What the two events asked for is answered: a loop would have asked again by now.
        _ = try await store.client.ping()
        #expect(sent(server, "calendar.accounts") == before.0 + 1 && sent(server, "calendar.now") == before.1 + 1)
    }

    @Test func oneOfTheTwoCapabilitiesShowsOnlyItsOwn() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.manualHold, only: Capabilities.hold) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.menu != nil })
        #expect(!store.calendar.supported && store.calendar.row(clock: Date())?.button == .release)
        #expect(!server.receivedMethods.contains { $0.hasPrefix("calendar.") })
        await store.calendar.set(.focusTime(true))
        #expect(sent(server, "settings.save") == 0)

        let (other, second) = try await loaded { $0.offerCalendar(.problem, only: Capabilities.calendar) }
        defer { second.stop(); other.stop() }
        #expect(await waitUntil { second.calendar.now != nil })
        #expect(second.calendar.menu == nil && second.calendar.row(clock: Date())?.button == .settings)
        #expect(!other.receivedMethods.contains { $0.hasPrefix("hold.") })
    }

    @Test func theFormSendsTheSecretOnceAndAsksForItAgainAfterAFailure() throws {
        var form = CalendarClientForm()
        #expect(!form.canSave)
        form.clientId = "1-x.apps.googleusercontent.com"
        #expect(form.canSave && form.hint(replacing: true) == "Without a secret the stored one is removed.")
        #expect(form.hint(replacing: false) == nil)
        form.secret = "made-up"
        #expect(form.hint(replacing: true) == nil)
        let taken = form.take()
        let first = try #require(taken)
        #expect(first.secret == "made-up" && form.secret.isEmpty && !form.canSave)
        // A second press before the answer sends nothing, above all not the call without the secret.
        #expect(form.take() == nil)
        form.answered(saved: false)
        #expect(form.hint(replacing: true) == "Paste the secret again." && !form.canSave && form.take() == nil)
        form.secret = ""
        #expect(form.canSave)
        _ = form.take()
        // Nothing was lost when no secret was sent.
        form.answered(saved: false)
        #expect(form.canSave)
        _ = form.take()
        form.answered(saved: true)
        #expect(form == CalendarClientForm())
    }

    @Test func aSecondSaveOfTheClientIsNotSent() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.noClient) }
        defer { store.stop(); server.stop() }
        async let first = store.calendar.setClient(id: "1-x.apps.googleusercontent.com", secret: "made-up")
        async let second = store.calendar.setClient(id: "1-x.apps.googleusercontent.com", secret: "made-up")
        let saved = await [first, second]
        #expect(saved.filter { $0 }.count == 1 && sent(server, "calendar.set_client") == 1)
        #expect(server.state.calendarSecrets == ["made-up"] && !store.calendar.savingClient)
    }

    @Test func aFailedReadSaysSoAndShowsNoForm() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.twoAccounts); $0.failCalendarAccounts(true) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.loadFailure != nil })
        #expect(store.calendar.accounts == nil && store.calendar.loadFailure == "the key store cannot be read")
        server.state.failCalendarAccounts(false)
        await store.calendar.load()
        #expect(store.calendar.accounts != nil && store.calendar.loadFailure == nil)
    }

    @Test func anActionLostWithTheConnectionSaysSo() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client) }
        defer { store.stop(); server.stop() }
        _ = await store.calendar.signIn()
        #expect(store.calendar.signingIn)
        server.dropClients()
        #expect(await waitUntil { !store.calendar.signingIn })
        #expect(store.calendar.failure == CoreError.notConnected.errorDescription)
        server.stop()
        #expect(await waitUntil { store.connection != .connected })
        #expect(await !store.calendar.setClient(id: "1-x.apps.googleusercontent.com", secret: ""))
        #expect(store.calendar.failure != nil)
    }

    @Test func theClientIsSavedTrimmedAndAnEmptySecretIsLeftOut() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.noClient) }
        defer { store.stop(); server.stop() }
        #expect(await store.calendar.setClient(id: "  1-x.apps.googleusercontent.com\n", secret: " made-up \n"))
        #expect(await store.calendar.setClient(id: "1-x.apps.googleusercontent.com", secret: "   "))
        #expect(server.state.calendarSecrets == ["made-up", nil])
        #expect(store.calendar.accounts?.clientId == "1-x.apps.googleusercontent.com")
        #expect(await !store.calendar.setClient(id: "not-a-client", secret: ""))
        #expect(store.calendar.failure != nil)
        await store.calendar.disconnect()
        #expect(store.calendar.accounts?.clientId == nil && store.calendar.failure == nil)
    }

    @Test func theSignInHasAConnectionOfItsOwnUntilItEnds() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.accounts != nil })
        let clients = server.clientCount
        let url = await store.calendar.signIn()
        #expect(url?.absoluteString.hasPrefix("http://127.0.0.1:") == true)
        #expect(store.calendar.signingIn && server.clientCount == clients + 1)
        #expect(await waitUntil { store.calendar.accounts?.signIn?.state == .waiting })
        #expect(store.calendar.signingIn)
        server.state.finishCalendarSignIn()
        #expect(await waitUntil { !store.calendar.signingIn && server.clientCount == clients })
        #expect(store.calendar.accounts?.accounts.map(\.account) == ["dana@example.com"])
    }

    @Test func cancelClosesItAndTheClientIsSetAfterTheSignInIsGone() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client); $0.endCalendarSignInLate(reads: 5) }
        defer { store.stop(); server.stop() }
        var pauses = 0
        store.calendar.pause = { _ in pauses += 1; await Task.yield() }
        for save in [true, false] {
            if !save { #expect(await store.calendar.setClient(id: "1-x.apps.googleusercontent.com", secret: "")) }
            _ = await store.calendar.signIn()
            store.calendar.cancelSignIn()
            #expect(!store.calendar.signingIn)
            if save { #expect(await store.calendar.setClient(id: "2-y.apps.googleusercontent.com", secret: "")) }
            else { await store.calendar.disconnect() }
            #expect(store.calendar.failure == nil && store.calendar.accounts?.signIn == nil)
        }
        #expect(pauses > 0 && store.calendar.accounts?.clientId == nil)
    }

    @Test func aSignInThatDoesNotEndIsWaitedForFiveSeconds() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client); $0.endCalendarSignInLate(reads: 1000) }
        defer { store.stop(); server.stop() }
        var waited = Duration.zero
        store.calendar.pause = { waited += $0 }
        _ = await store.calendar.signIn()
        store.calendar.cancelSignIn()
        #expect(await !store.calendar.setClient(id: "2-y.apps.googleusercontent.com", secret: ""))
        #expect(waited == .seconds(5) && sent(server, "calendar.set_client") == 1 && store.calendar.failure != nil)
    }

    @Test func anotherAddressIsNotOpened() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client); $0.setCalendarSignInAddress("https://example.com/") }
        defer { store.stop(); server.stop() }
        #expect(await store.calendar.signIn() == nil)
        #expect(!store.calendar.signingIn && store.calendar.failure == CalendarWords.badAddress)
    }

    @Test func aSecondSignInReplacesTheFirst() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.calendar.accounts != nil })
        server.lateDelays["calendar.sign_in"] = .milliseconds(400)
        async let first = store.calendar.signIn()
        try await Task.sleep(for: .milliseconds(100))
        let second = await store.calendar.signIn()
        #expect(await first == nil)
        #expect(second?.absoluteString.hasPrefix("http://127.0.0.1:") == true)
        #expect(store.calendar.signingIn && store.calendar.failure == nil)
    }

    @Test func aSignInWithoutCoreSaysSo() async throws {
        let (server, store) = try await loaded { $0.offerCalendar(.client) }
        defer { store.stop(); server.stop() }
        server.stop()
        #expect(await waitUntil { store.connection != .connected })
        #expect(await store.calendar.signIn() == nil)
        #expect(!store.calendar.signingIn && store.calendar.failure != nil)
    }

    @Test func testAnUnknownNoticeKindOfANewerCoreDoesNoHarm() async throws {
        #expect(try CoreJSON.decoder.decode([NoticeKind].self, from: Data(#"["meeting_soon","hold_summary","a_newer_one"]"#.utf8))
                == [.meetingSoon, .holdSummary, .unknown])
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        store.route = .usage
        store.openFromNotice(kind: .meetingSoon, sessionId: nil)
        #expect(store.route == .usage)
        store.openFromNotice(kind: .holdSummary, sessionId: nil)
        #expect(store.route == .questions)
        let defaults = UserDefaults(suiteName: "calendar-\(UUID().uuidString)")!
        store.openFromNotice(kind: .connectorRefused, sessionId: nil, connector: "calendar", defaults: defaults)
        #expect(store.route == .settings && defaults.string(forKey: "settings.pane") == "Sources")
        #expect(store.focusedConnector == nil)
    }
}
