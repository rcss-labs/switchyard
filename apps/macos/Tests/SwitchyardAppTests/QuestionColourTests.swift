import AppKit
import SwiftUI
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
        for text in [Brand.askText, Brand.askQuietText, Brand.askAccentText] {
            for fill in [Brand.askFill, Brand.askBox] {
                #expect(contrast(text, fill, appearance) >= 4.5, "\(appearance.rawValue)")
            }
        }
        #expect(contrast(Brand.carbonBlack, Brand.signalOrange, appearance) >= 4.5, "the main answer")
        #expect(contrast(Brand.askFill, Brand.askBox, appearance) > 1.04, "a box stands out")
    }
}
