import AppKit

/// How the Mac's own Terminal looks: the values of its default profile, with those of its built-in
/// profile (Basic) for whatever the profile does not set. Only read, never written.
struct TerminalLook: Equatable {
    let font: NSFont
    /// Size of one character in whole points, as Terminal.app lays them out.
    let cell: CGSize
    let foreground: String, background: String, bold: String, cursor: String, selection: String
    /// The 16 colours as text on the default background.
    let palette: [String]
    let boldIsBright: Bool
    let cursorStyle: String
    let cursorBlinks: Bool
    let optionIsMeta: Bool

    static func current(dark: Bool) -> TerminalLook { TerminalLook(profile: defaultProfile(), dark: dark) }

    /// Profile of new Terminal windows.
    private static func defaultProfile() -> [String: Any] {
        let app = "com.apple.Terminal" as CFString
        CFPreferencesAppSynchronize(app)
        guard let name = CFPreferencesCopyAppValue("Default Window Settings" as CFString, app) as? String,
              let profiles = CFPreferencesCopyAppValue("Window Settings" as CFString, app) as? [String: Any] else { return [:] }
        return profiles[name] as? [String: Any] ?? [:]
    }

    /// Terminal.app's default font is not installed for other apps. It is used from where it is.
    private static let terminalFonts: Void = {
        let folder = URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts")
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for file in files { CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil) }
    }()

    /// Names and built-in values, in the order of the colour numbers.
    private static let ansi: [(name: String, rgb: [CGFloat])] = [
        ("ANSIBlackColor", [0, 0, 0]), ("ANSIRedColor", [0.6, 0, 0]), ("ANSIGreenColor", [0, 0.65, 0]), ("ANSIYellowColor", [0.6, 0.6, 0]),
        ("ANSIBlueColor", [0, 0, 0.7]), ("ANSIMagentaColor", [0.7, 0, 0.7]), ("ANSICyanColor", [0, 0.65, 0.7]), ("ANSIWhiteColor", [0.75, 0.75, 0.75]),
        ("ANSIBrightBlackColor", [0.4, 0.4, 0.4]), ("ANSIBrightRedColor", [0.9, 0, 0]), ("ANSIBrightGreenColor", [0, 0.85, 0]),
        ("ANSIBrightYellowColor", [0.9, 0.9, 0]), ("ANSIBrightBlueColor", [0, 0, 1]), ("ANSIBrightMagentaColor", [0.9, 0, 0.9]),
        ("ANSIBrightCyanColor", [0, 0.9, 0.9]), ("ANSIBrightWhiteColor", [0.9, 0.9, 0.9]),
    ]

    init(profile: [String: Any], dark: Bool) {
        _ = Self.terminalFonts
        func stored<T: NSObject & NSSecureCoding>(_ key: String, _ type: T.Type) -> T? {
            (profile[key] as? Data).flatMap { try? NSKeyedUnarchiver.unarchivedObject(ofClass: type, from: $0) }
        }
        func number(_ key: String) -> Double? { (profile[key] as? NSNumber)?.doubleValue }
        func flag(_ key: String, _ builtIn: Bool) -> Bool { (profile[key] as? NSNumber)?.boolValue ?? builtIn }

        let font = Self.font(profile["Font"] as? Data)
        self.font = font
        cell = Self.cell(font, width: number("FontWidthSpacing") ?? 1.004, height: number("FontHeightSpacing") ?? 1)

        let ansi = Self.ansi
        // Some colours are names that mean another colour in light and in dark.
        var colours: [String: NSColor] = [:]
        NSAppearance(named: dark ? .darkAqua : .aqua)?.performAsCurrentDrawingAppearance {
            func colour(_ key: String, _ builtIn: NSColor) -> NSColor {
                let wanted = stored(key, NSColor.self) ?? builtIn
                return wanted.usingColorSpace(.sRGB) ?? wanted
            }
            let text = colour("TextColor", .textColor), back = colour("BackgroundColor", .textBackgroundColor)
            colours["text"] = text
            colours["back"] = back
            colours["bold"] = colour("TextBoldColor", text)
            colours["cursor"] = colour("CursorColor", NSColor.textColor.blended(withFraction: 0.5, of: .textBackgroundColor) ?? .gray)
            colours["selection"] = colour("SelectionColor", .selectedControlColor)
            for (name, rgb) in ansi { colours[name] = colour(name, NSColor(srgbRed: rgb[0], green: rgb[1], blue: rgb[2], alpha: 1)) }
        }
        let back = colours["back"]!
        foreground = colours["text"]!.hex
        background = back.hex
        bold = colours["bold"]!.hex
        cursor = colours["cursor"]!.hex
        selection = colours["selection"]!.hex
        let readable = flag("DynamicANSIForegroundColors", true)
        palette = Self.ansi.map { (readable ? Self.readable(colours[$0.name]!, on: back) : colours[$0.name]!).hex }
        boldIsBright = flag("UseBrightBold", false)
        cursorStyle = ["block", "underline", "bar"][safe: Int(number("CursorType") ?? 0)] ?? "block"
        cursorBlinks = flag("CursorBlink", false)
        optionIsMeta = flag("useOptionAsMetaKey", false)
    }

    private static func font(_ data: Data?) -> NSFont {
        if let data {
            if let font = try? NSKeyedUnarchiver.unarchivedObject(ofClass: NSFont.self, from: data), font.familyName?.hasPrefix(".") == false { return font }
            // The archive falls back to a system font when it was opened before the fonts were known: read the name itself.
            if let archive = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
               let objects = archive["$objects"] as? [Any],
               let size = objects.lazy.compactMap({ ($0 as? [String: Any])?["NSSize"] as? NSNumber }).first {
                for case let name as String in objects where name != "$null" {
                    if let font = NSFont(name: name, size: CGFloat(truncating: size)) { return font }
                }
            }
        }
        return NSFont(name: "SFMono-Regular", size: 11) ?? NSFont(name: "Menlo-Regular", size: 11) ?? .monospacedSystemFont(ofSize: 11, weight: .regular)
    }

    /// Terminal.app's own arithmetic: whole points, with the profile's spacing between 0.5 and 1.5.
    private static func cell(_ font: NSFont, width: Double, height: Double) -> CGSize {
        var letter: UniChar = 0x57, glyph = CGGlyph(0), advance = CGSize.zero
        CTFontGetGlyphsForCharacters(font, &letter, &glyph, 1)
        CTFontGetAdvancesForGlyphs(font, .horizontal, &glyph, &advance, 1)
        func limited(_ spacing: Double) -> Double { min(max(spacing, 0.5), 1.5) }
        let lines = abs(font.descender).rounded(.up) + font.ascender.rounded(.up) + font.leading.rounded(.up)
        let line = max(lines, NSLayoutManager().defaultLineHeight(for: font).rounded(.up))
        return CGSize(width: max(1, (advance.width * limited(width)).rounded()), height: max(1, (line * limited(height)).rounded(.up)))
    }

    private static var lab: CGColorSpace { CGColorSpace(name: CGColorSpace.genericLab)! }

    /// Terminal.app keeps a colour's hue and moves its lightness away from that of the background.
    private static func readable(_ colour: NSColor, on background: NSColor) -> NSColor {
        func converted(_ c: NSColor) -> CGColor? { c.cgColor.converted(to: lab, intent: .perceptual, options: nil) }
        guard let text = converted(colour), let back = converted(background), var parts = text.components, let backLight = back.components?.first else { return colour }
        let base = backLight / 100, light = 0.2 + 0.8 * parts[0] / 100
        parts[0] = 100 * (parts[0] < backLight ? light * base : base + (1 - base) * light)
        guard let moved = CGColor(colorSpace: lab, components: parts) else { return colour }
        return NSColor(cgColor: moved)?.usingColorSpace(.sRGB) ?? colour
    }

    /// nil for a value that would be read as something else: a second line, or quotes, which are taken off.
    static func setting(_ name: String, _ value: String) -> String? {
        let unsafe = CharacterSet.controlCharacters.union(.newlines).union(CharacterSet(charactersIn: "\""))
        return value.isEmpty || value.rangeOfCharacter(from: unsafe) != nil ? nil : "\(name) = \(value)"
    }

    /// The same look in Ghostty's words, for a display with this many pixels per point.
    func settings(scale: Double) -> [String] {
        // Ghostty makes a cell of the font's own size in pixels; the difference is added.
        var letters = Array("W".utf16), glyph = CGGlyph(0), advance = CGSize.zero
        let large = CTFontCreateCopyWithAttributes(font, font.pointSize * scale, nil, nil)
        CTFontGetGlyphsForCharacters(large, &letters, &glyph, 1)
        CTFontGetAdvancesForGlyphs(large, .horizontal, &glyph, &advance, 1)
        let lineHeight = CTFontGetAscent(large) + CTFontGetDescent(large) + CTFontGetLeading(large)
        var lines = palette.enumerated().map { "palette = \($0.offset)=#\($0.element)" }
        lines += [
            "foreground = #\(foreground)", "background = #\(background)",
            "cursor-color = #\(cursor)", "cursor-text = cell-foreground",
            "selection-background = #\(selection)", "selection-foreground = cell-foreground",
            Self.setting("font-family", font.familyName ?? "") ?? "font-family = Menlo", "font-size = \(font.pointSize)",
            "adjust-cell-width = \(Int(cell.width * scale - advance.width.rounded()))",
            "adjust-cell-height = \(Int(cell.height * scale - lineHeight.rounded()))",
            "cursor-style = \(cursorStyle)", "cursor-style-blink = \(cursorBlinks)",
            "macos-option-as-alt = \(optionIsMeta)",
        ]
        if boldIsBright { lines.append("bold-color = bright") } else if bold != foreground { lines.append("bold-color = #\(bold)") }
        if let style = font.fontDescriptor.object(forKey: .face) as? String, style != "Regular", let setting = Self.setting("font-style", style) { lines.append(setting) }
        return lines
    }
}

extension NSColor {
    var hex: String {
        let color = usingColorSpace(.sRGB) ?? self
        return [color.redComponent, color.greenComponent, color.blueComponent].map { String(format: "%02x", Int((min(max($0, 0), 1) * 255).rounded())) }.joined()
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}
