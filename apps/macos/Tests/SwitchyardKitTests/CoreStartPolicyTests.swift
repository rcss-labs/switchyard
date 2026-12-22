import Testing
@testable import SwitchyardKit

@Suite struct CoreStartPolicyTests {
    @Test func startsTheInstalledCoreOnlyWhenTheAppUsesItsOwnSocket() {
        #expect(CoreStartPolicy.mayStartInstalledCore(environment: [:]))
        #expect(CoreStartPolicy.mayStartInstalledCore(environment: ["SWITCHYARD_SOCKET": ""]))
        // Tests, scenarios and snapshots talk to a Core of their own: the owner's must stay as it is.
        #expect(!CoreStartPolicy.mayStartInstalledCore(environment: ["SWITCHYARD_SOCKET": "/tmp/fake.sock"]))
    }

    @Test func startsByItselfOnlyOnceAndNotWhileAnUpdateInstalls() {
        #expect(CoreStartPolicy.startsByItself(alreadyTried: false, updateInstalling: false))
        #expect(!CoreStartPolicy.startsByItself(alreadyTried: true, updateInstalling: false))
        #expect(!CoreStartPolicy.startsByItself(alreadyTried: false, updateInstalling: true))
    }
}
