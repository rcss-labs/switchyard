import Foundation
import Testing
@testable import SwitchyardKit

struct UpdatePresentationTests {
    private func offer(_ version: String = "0.2.0", url: String = "https://github.com/acme/switchyard/releases/tag/v0.2.0", notes: String = "## Fixes\n- one") -> AvailableUpdate {
        AvailableUpdate(version: version, notes: notes, url: url, size: 12_000_000)
    }
    private func make(_ status: UpdateStatus?, supported: Bool? = true, dismissed: String? = nil, restarting: Bool = false, updatedTo: String? = nil) -> UpdatePresentation {
        UpdatePresentation(status: status, supported: supported, dismissedVersion: dismissed, restarting: restarting, updatedTo: updatedTo)
    }

    @Test func showsNothingWithoutAnUpdateOrWithAnOlderCore() {
        #expect(make(nil).kind == .none)
        #expect(make(UpdateStatus(currentVersion: "0.1.0")).kind == .none)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer()), supported: false).kind == .none)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", phase: .checking)).kind == .none)
    }

    @Test func offersAnAvailableUpdate() {
        let p = make(UpdateStatus(currentVersion: "0.1.0", available: offer()))
        #expect(p.kind == .available)
        #expect(p.title == "Switchyard 0.2.0 is available")
        #expect(p.showsUpdateNow && p.showsWhatsNew && p.showsLater)
        #expect(!p.showsTryAgain && !p.showsRestart)
        #expect(p.controlsEnabled)
        #expect(p.releaseURL?.absoluteString == "https://github.com/acme/switchyard/releases/tag/v0.2.0")
        #expect(p.notes == "## Fixes\n- one")
    }

    @Test func laterHidesUntilANewerVersionAppears() {
        let s = UpdateStatus(currentVersion: "0.1.0", available: offer("0.2.0"))
        #expect(make(s, dismissed: "0.2.0").kind == .none)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer("0.2.1")), dismissed: "0.2.0").kind == .available)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer("0.2.0"), blocker: "Developer build."), dismissed: "0.2.0").kind == .none)
    }

    @Test func showsDownloadProgressWithPercentAndDisablesButtons() {
        let p = make(UpdateStatus(currentVersion: "0.1.0", phase: .downloading, available: offer(), progress: 42), dismissed: "0.2.0")
        #expect(p.kind == .downloading)
        #expect(p.percent == 42)
        #expect(p.title == "Downloading Switchyard 0.2.0")
        #expect(p.detail == "42%")
        #expect(!p.controlsEnabled && !p.showsLater)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", phase: .downloading, available: offer(), progress: 250)).percent == 100)
        #expect(make(UpdateStatus(currentVersion: "0.1.0", phase: .downloading, available: offer())).percent == nil)
    }

    @Test func installingSaysMacAsksForAPassword() {
        let p = make(UpdateStatus(currentVersion: "0.1.0", phase: .installing, available: offer()))
        #expect(p.kind == .installing)
        #expect(p.title == "Installing…")
        #expect(p.detail == "macOS asks for your password.")
        #expect(!p.controlsEnabled)
    }

    @Test func afterAFailureShowsTheErrorAndTryAgain() {
        let p = make(UpdateStatus(currentVersion: "0.1.0", available: offer(), error: "The password was not entered. Nothing was changed."))
        #expect(p.kind == .failed)
        #expect(p.detail == "The password was not entered. Nothing was changed.")
        #expect(p.showsTryAgain && !p.showsUpdateNow && p.controlsEnabled)
    }

    @Test func aBlockerReplacesUpdateNowAndKeepsTheReleaseLink() {
        let p = make(UpdateStatus(currentVersion: "0.1.0", available: offer(), error: "ignored", blocker: "This is a developer build and cannot update itself."))
        #expect(p.kind == .blocked)
        #expect(p.detail == "This is a developer build and cannot update itself.")
        #expect(!p.showsUpdateNow && !p.showsTryAgain)
        #expect(p.releaseURL != nil)
    }

    @Test func onlyHttpsReleaseLinksAreOffered() {
        for url in ["http://example.com/r", "javascript:alert(1)", "file:///etc/passwd", "", "https://", "not a url", "x-apple.systempreferences:"] {
            let p = make(UpdateStatus(currentVersion: "0.1.0", available: offer(url: url)))
            #expect(p.releaseURL == nil, "\(url)")
        }
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer(url: "HTTPS://example.com/r"))).releaseURL != nil)
    }

    @Test func restartingAndUpdatedTakePrecedence() {
        let installing = UpdateStatus(currentVersion: "0.1.0", phase: .installing, available: offer())
        let r = make(installing, restarting: true)
        #expect(r.kind == .restarting)
        #expect(r.title == "Switchyard is restarting…")
        #expect(!r.controlsEnabled)

        let u = make(UpdateStatus(currentVersion: "0.2.0"), dismissed: "0.2.0", updatedTo: "0.2.0")
        #expect(u.kind == .updated)
        #expect(u.title == "Switchyard was updated to 0.2.0")
        #expect(u.showsRestart && !u.showsUpdateNow)
    }

    @Test func settingsLineSaysWhatIsGoingOn() {
        #expect(make(UpdateStatus(currentVersion: "0.1.0")).settingsSummary == "Switchyard is up to date.")
        #expect(make(UpdateStatus(currentVersion: "0.1.0", phase: .checking)).settingsSummary == "Checking…")
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer())).settingsSummary == "Switchyard 0.2.0 is available.")
        #expect(make(UpdateStatus(currentVersion: "0.1.0", available: offer()), dismissed: "0.2.0").settingsSummary == "Switchyard 0.2.0 is available.")
    }
}
