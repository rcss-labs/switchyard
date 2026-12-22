// Renders branding/switchyard-icon.svg into an .iconset directory.
// usage: swift scripts/make-icon.swift <icon.svg> <output.iconset>
import AppKit

guard CommandLine.arguments.count == 3 else {
    FileHandle.standardError.write(Data("usage: make-icon.swift <icon.svg> <output.iconset>\n".utf8))
    exit(2)
}
let svg = URL(fileURLWithPath: CommandLine.arguments[1])
let out = URL(fileURLWithPath: CommandLine.arguments[2])
guard let image = NSImage(contentsOf: svg) else {
    FileHandle.standardError.write(Data("cannot read \(svg.path)\n".utf8))
    exit(1)
}
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

func render(pixels: Int) -> Data? {
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
                                     samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                                     bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    // The brand icon is a full-bleed rounded square; leave the standard margin around it.
    let inset = CGFloat(pixels) * 0.0977
    image.draw(in: NSRect(x: inset, y: inset, width: CGFloat(pixels) - 2 * inset, height: CGFloat(pixels) - 2 * inset))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])
}

for base in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = scale == 1 ? "icon_\(base)x\(base).png" : "icon_\(base)x\(base)@2x.png"
        guard let data = render(pixels: base * scale) else { exit(1) }
        try data.write(to: out.appendingPathComponent(name))
    }
}
