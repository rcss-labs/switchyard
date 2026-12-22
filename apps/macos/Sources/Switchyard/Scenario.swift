import AppKit
import SwiftUI
import SwitchyardKit

/// Development aid for checking the app against the real Core (scripts/run-direct.sh): the scenarios are in
/// `DirectScenario`. Results go to scenario.txt.
@MainActor
enum Scenario {
    static func run(_ name: String, model: AppModel, dir: String) async {
        await DirectScenario.run(name, model: model, dir: dir)
    }
}
