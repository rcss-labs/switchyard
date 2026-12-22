import AppKit
import Testing
@testable import Switchyard

/// The terminal looks like Terminal.app with its default profile.
@MainActor @Suite struct TerminalLookTests {
    private func archived(_ object: Any) -> Data { try! NSKeyedArchiver.archivedData(withRootObject: object, requiringSecureCoding: true) }

    @Test func theBuiltInLookFollowsLightAndDark() {
        let light = TerminalLook(profile: [:], dark: false), dark = TerminalLook(profile: [:], dark: true)
        #expect(light.background == "ffffff" && light.foreground == "000000")
        #expect(dark.background == "1e1e1e" && dark.foreground == "ffffff")
        #expect(light.cursorStyle == "block" && !light.cursorBlinks && !light.optionIsMeta)
        // Terminal.app moves the 16 colours towards readable ones, depending on the background.
        #expect(light.palette.count == 16 && light.palette != dark.palette)
        #expect(dark.palette[0] != "000000", "black text can be read on the dark background")
    }

    @Test func aProfilesOwnValuesAreUsed() throws {
        let profile: [String: Any] = [
            "Font": archived(NSFont(name: "Menlo-Regular", size: 15)!),
            "FontWidthSpacing": 1.2, "FontHeightSpacing": 1.1,
            "BackgroundColor": archived(NSColor(srgbRed: 0, green: 0, blue: 1, alpha: 1)),
            "TextColor": archived(NSColor(srgbRed: 1, green: 1, blue: 0, alpha: 1)),
            "ANSIRedColor": archived(NSColor(srgbRed: 1, green: 0, blue: 0, alpha: 1)),
            "DynamicANSIForegroundColors": false,
            "CursorType": 2, "CursorBlink": true, "useOptionAsMetaKey": true,
        ]
        let look = TerminalLook(profile: profile, dark: true)
        #expect(look.font.familyName == "Menlo" && look.font.pointSize == 15)
        #expect(look.background == "0000ff" && look.foreground == "ffff00" && look.palette[1] == "ff0000")
        #expect(look.cursorStyle == "bar" && look.cursorBlinks && look.optionIsMeta)
        // 15 pt Menlo is 9.03 wide: with 1.2 spacing 10.8, in whole points 11.
        #expect(look.cell.width == 11)
    }

    @Test func theDefaultFontHasTerminalAppsCellSize() {
        let look = TerminalLook(profile: [:], dark: true)
        #expect(look.font.pointSize == 11)
        #expect(look.cell == CGSize(width: 7, height: 14))
    }

    @Test func ghosttyAcceptsEverySetting() {
        for dark in [true, false] {
            #expect(GhosttyRuntime.problems(in: TerminalLook(profile: [:], dark: dark), scale: 2) == [])
        }
        #expect(GhosttyRuntime.shared.app != nil)
    }

    /// Ghostty reads its settings from a file, one per line, and a font brings its own name.
    @Test func aFontNameCannotBeAnotherSetting() {
        #expect(TerminalLook.setting("font-family", "SF Mono") == "font-family = SF Mono")
        for name in ["X\ncommand = /bin/sh", "X\rcommand = x", "\"X\"", "", "X\0"] {
            #expect(TerminalLook.setting("font-family", name) == nil, "\(name)")
        }
    }
}
