import AppKit
// Where CoreText puts the mark at the end of an Arabic word, asked in several ways.
let word = "ثوانٍ", all = "خلال 5 ثوانٍ إن تعطل شيء ما"
let c = CGContext(data: nil, width: 900, height: 1000, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
c.setFillColor(.white); c.fill(CGRect(x: 0, y: 0, width: 900, height: 1000))
var y = 930.0
func row(_ name: String, _ text: String, _ font: NSFont, _ right: Bool) {
    let p = NSMutableParagraphStyle(); if right { p.baseWritingDirection = .rightToLeft }
    for (x, t, f) in [(10.0, name, NSFont.systemFont(ofSize: 14)), (330.0, text, font)] {
        let l = CTLineCreateWithAttributedString(NSAttributedString(string: t, attributes: [.font: f, .paragraphStyle: p]))
        c.textPosition = CGPoint(x: x, y: y); CTLineDraw(l, c)
        if t == text {
            for r in CTLineGetGlyphRuns(l) as! [CTRun] {
                let n = CTRunGetGlyphCount(r); var at = [CGPoint](repeating: .zero, count: n), g = [CGGlyph](repeating: 0, count: n)
                CTRunGetPositions(r, CFRange(), &at); CTRunGetGlyphs(r, CFRange(), &g)
                let f = (CTRunGetAttributes(r) as NSDictionary)[NSAttributedString.Key.font] as! NSFont
                print(name, f.fontName, zip(g, at).map { "\($0)@\(Int($1.x * 10)),\(Int($1.y * 10))" }.joined(separator: " "))
            }
        }
    }
    y -= 62
}
for size in [15.0, 30.0] {
    row("word \(size)", word, .systemFont(ofSize: size), false)
    row("word, right to left \(size)", word, .systemFont(ofSize: size), true)
    row("sentence \(size)", all, .systemFont(ofSize: size), false)
    row("sentence, right to left \(size)", all, .systemFont(ofSize: size), true)
    for n in ["GeezaPro", "ArialMT", "TimesNewRomanPSMT"] { if let f = NSFont(name: n, size: size) { row("\(n) \(size)", word, f, false) } }
}
let d = CGImageDestinationCreateWithURL(URL(fileURLWithPath: "/tmp/mark.png") as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(d, c.makeImage()!, nil); CGImageDestinationFinalize(d)
