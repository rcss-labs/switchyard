import AppKit
import SwiftUI
import Testing
@testable import Switchyard

@MainActor @Suite struct ChoiceTests {
    /// The colour in the middle of the chip's edge, drawn without a key window.
    private func fill(_ chosen: Bool, _ scheme: ColorScheme) throws -> NSColor {
        let view = Button("24 hours") {}.buttonStyle(ChoiceButtonStyle(chosen: chosen)).environment(\.colorScheme, scheme)
        let image = try #require(ImageRenderer(content: view).cgImage)
        return try #require(NSBitmapImageRep(cgImage: image).colorAt(x: image.width / 2, y: 2)?.usingColorSpace(.sRGB))
    }

    /// What is chosen is filled, not only tinted: it shows in any window, light or dark.
    @Test(arguments: [ColorScheme.light, .dark])
    func theChosenOneIsFilled(_ scheme: ColorScheme) throws {
        let on = try fill(true, scheme), off = try fill(false, scheme)
        #expect(on.alphaComponent > 0.9)
        #expect(off.alphaComponent < 0.3)
    }
}
