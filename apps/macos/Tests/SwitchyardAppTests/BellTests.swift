import Foundation
import Testing
@testable import Switchyard

@MainActor struct BellTests {
    @Test func aFloodOfBellsMakesAFewSoundsPerSecond() {
        let bell = Bell()
        var rings = 0
        var time = ContinuousClock.now
        bell.now = { time }
        bell.play = { rings += 1 }
        for _ in 0..<1000 { bell.ring() }
        #expect(rings == 3, "at most \(bell.maxPerSecond) in the first second")
        time += .milliseconds(1100)
        for _ in 0..<1000 { bell.ring() }
        #expect(rings == 6, "a second later it may sound again")
    }

    @Test func theBellIsSilentWhileTestsRun() {
        // A test that floods bells must not be heard on the owner's Mac, whether or not it replaced the sound.
        #expect(Bell.isQuiet)
    }
}
