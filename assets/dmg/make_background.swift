import AppKit

// Draws the DMG window background in the audit dashboard's colours: an arrow from the
// app slot (x 160) to the Applications slot (x 480), 210 px from the top, and a caption.
// Regenerate with:
//   swift assets/dmg/make_background.swift assets/dmg/background.png 1
//   swift assets/dmg/make_background.swift assets/dmg/background@2x.png 2
let args = CommandLine.arguments
let outPath = args[1]
let scale = CGFloat(Double(args[2]) ?? 1)
// The design is 640x400 (the window); the canvas is much bigger and plain paper, because
// Finder pins the background to the window's top-left at its real size: a window someone
// enlarges then shows more paper instead of white.
let W: CGFloat = 640, H: CGFloat = 400
let CW: CGFloat = 2560, CH: CGFloat = 1600
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(CW * scale), pixelsHigh: Int(CH * scale), bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
rep.size = NSSize(width: CW, height: CH)
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
NSGraphicsContext.current?.imageInterpolation = .high
// Paper everywhere, then draw the design in the top-left W x H (AppKit's origin is bottom-left).
NSColor(srgbRed: 0.910, green: 0.878, blue: 0.831, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: CW, height: CH).fill()
NSGraphicsContext.current?.cgContext.translateBy(x: 0, y: CH - H)

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255, blue: CGFloat(hex & 0xff) / 255, alpha: a)
}
let paper = rgb(0xE8E0D4), card = rgb(0xFFFBF5), line = rgb(0xE0D6C8), ink = rgb(0x2C2416), muted = rgb(0x6B5D4D), accent = rgb(0xD4896B)

// Paper, with a soft card where the icons sit.
paper.setFill()
NSRect(x: 0, y: 0, width: W, height: H).fill()
let panel = NSBezierPath(roundedRect: NSRect(x: 40, y: 78, width: W - 80, height: 210), xRadius: 28, yRadius: 28)
card.withAlphaComponent(0.92).setFill()
panel.fill()
line.setStroke()
panel.lineWidth = 1
panel.stroke()

// Arrow from the app to Applications (icon centres are 210 px from the top).
let y = H - 210
// One stroke from the tail through the tip, so the line and the head meet.
let arrow = NSBezierPath()
arrow.move(to: NSPoint(x: 254, y: y))
arrow.line(to: NSPoint(x: 390, y: y))
arrow.move(to: NSPoint(x: 372, y: y + 15))
arrow.line(to: NSPoint(x: 390, y: y))
arrow.line(to: NSPoint(x: 372, y: y - 15))
arrow.lineWidth = 5
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
accent.setStroke()
arrow.stroke()

// Eyebrow and caption at the top: the bottom ~60 px stays plain because Finder's path and
// status bars cover it for people who have them turned on.
let para = NSMutableParagraphStyle(); para.alignment = .center
let eyebrow = NSAttributedString(string: "3CS SITE AUDIT", attributes: [
    .font: NSFont.systemFont(ofSize: 11, weight: .bold), .foregroundColor: accent, .kern: 1.6, .paragraphStyle: para,
])
eyebrow.draw(in: NSRect(x: 0, y: H - 42, width: W, height: 16))
let serif = NSFont(name: "Georgia", size: 22) ?? NSFont.systemFont(ofSize: 22)
NSAttributedString(string: "Drag 3CS Audit into Applications", attributes: [.font: serif, .foregroundColor: ink, .paragraphStyle: para])
    .draw(in: NSRect(x: 0, y: H - 78, width: W, height: 30))
NSAttributedString(string: "Glissez 3CS Audit dans Applications", attributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: muted, .paragraphStyle: para])
    .draw(in: NSRect(x: 0, y: H - 98, width: W, height: 18))

NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: outPath))
