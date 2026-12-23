import AppKit
import SwiftUI
import SwitchyardKit
import Testing
@testable import Switchyard

/// The orange of the bar and its dropdown must stay readable in both looks.
@MainActor @Suite struct QuestionColourTests {
    private func luminance(_ color: Color, _ appearance: NSAppearance.Name) -> Double {
        var parts: [Double] = []
        NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
            let rgb = NSColor(color).usingColorSpace(.sRGB)!
            parts = [rgb.redComponent, rgb.greenComponent, rgb.blueComponent].map { $0 <= 0.04045 ? $0 / 12.92 : pow(($0 + 0.055) / 1.055, 2.4) }
        }
        return 0.2126 * parts[0] + 0.7152 * parts[1] + 0.0722 * parts[2]
    }

    private func contrast(_ a: Color, _ b: Color, _ appearance: NSAppearance.Name) -> Double {
        let (x, y) = (luminance(a, appearance), luminance(b, appearance))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    @Test(arguments: [NSAppearance.Name.aqua, .darkAqua])
    func textOnTheDropdownHasEnoughContrast(appearance: NSAppearance.Name) {
        for palette in [AskPalette.asking, .finished] {
            for text in [palette.text, palette.quietText, palette.accentText] {
                for fill in [palette.fill, palette.box] {
                    #expect(contrast(text, fill, appearance) >= 4.5, "\(appearance.rawValue)")
                }
            }
            #expect(contrast(Brand.carbonBlack, palette.accent, appearance) >= 4.5, "the main answer")
            #expect(contrast(palette.fill, palette.box, appearance) > 1.04, "a box stands out")
        }
    }

    @Test(arguments: [NSAppearance.Name.aqua, .darkAqua])
    func aFinishedTurnIsTealAndAQuestionOrange(appearance: NSAppearance.Name) {
        func isTeal(_ color: Color) -> Bool {
            var teal = false
            NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
                let rgb = NSColor(color).usingColorSpace(.sRGB)!
                teal = rgb.greenComponent > rgb.redComponent && rgb.blueComponent > rgb.redComponent
            }
            return teal
        }
        var session = Session(id: "s", name: "n", agent: .claude, state: .waitingOnMe, waitingReason: .question)
        let finished = AskPalette.of(session)
        for color in [finished.accent, finished.fill, finished.accentText, finished.edge] { #expect(isTeal(color)) }
        session.question = Question(id: "q", kind: .message, title: "Sure?", text: "Sure?")
        #expect(!isTeal(AskPalette.of(session).accent))
    }
}
