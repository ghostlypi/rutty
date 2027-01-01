// Makes rutty.icns from the logo, on the rounded square that Mac icons have:
//   swift packaging/mac/icon.swift assets/rutty-circle.svg packaging/mac/rutty.icns
// Only needed when the logo changes.
import AppKit

let args = CommandLine.arguments
guard args.count == 3, let logo = NSImage(contentsOfFile: args[1]) else { fatalError("usage: icon.swift logo.svg out.icns") }
let set = FileManager.default.temporaryDirectory.appendingPathComponent("rutty-\(getpid()).iconset")
try! FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let px = size * scale, u = CGFloat(px) / 1024
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                                   hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        let plate = NSRect(x: 100 * u, y: 100 * u, width: 824 * u, height: 824 * u)
        NSColor.black.setFill()
        NSBezierPath(roundedRect: plate, xRadius: 185 * u, yRadius: 185 * u).fill()
        logo.draw(in: plate)
        NSGraphicsContext.restoreGraphicsState()
        let name = "icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png"
        try! rep.representation(using: .png, properties: [:])!.write(to: set.appendingPathComponent(name))
    }
}
let p = try! Process.run(URL(fileURLWithPath: "/usr/bin/iconutil"), arguments: ["-c", "icns", set.path, "-o", args[2]])
p.waitUntilExit()
try! FileManager.default.removeItem(at: set)
exit(p.terminationStatus)
