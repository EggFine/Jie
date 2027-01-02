// A window that is brighter than white, and what a file says about such places.
import AppKit
import ImageIO
import Metal
import QuartzCore

func row(_ i: CGImage, _ at: [(Int, Int)]) -> [[Float]] {
  let (w, h) = (i.width, i.height)
  let s = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
  let info = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.floatComponents.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
  let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 32, bytesPerRow: w * 16, space: s, bitmapInfo: info)!
  c.draw(i, in: CGRect(x: 0, y: 0, width: w, height: h))
  let p = c.data!.bindMemory(to: Float.self, capacity: w * h * 4)
  return at.map { a in (0..<3).map { p[(a.1 * w + a.0) * 4 + $0] } }
}

let a = CommandLine.arguments
if a[1] == "read" {
  let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: a[2]) as CFURL, nil)!
  let at = stride(from: 3, to: a.count - 1, by: 2).map { (Int(a[$0])!, Int(a[$0 + 1])!) }
  var has: [String] = []
  for t in [kCGImageAuxiliaryDataTypeHDRGainMap, kCGImageAuxiliaryDataTypeISOGainMap] {
    if let d = CGImageSourceCopyAuxiliaryDataInfoAtIndex(src, 0, t) as? [CFString: Any] {
      has.append("\(t) \(d[kCGImageAuxiliaryDataInfoDataDescription] ?? "")")
    }
  }
  print("LIGHT \(a[2]) type \(CGImageSourceGetType(src)!) maps \(has.count) \(has.joined(separator: " ").replacingOccurrences(of: "\n", with: " "))")
  let plain = CGImageSourceCreateImageAtIndex(src, 0, nil)!
  let how = [kCGImageSourceDecodeRequest: kCGImageSourceDecodeToHDR] as CFDictionary
  let hdr = CGImageSourceCreateImageAtIndex(src, 0, how)!
  if #available(macOS 15.0, *) { print("LIGHT headroom \(hdr.contentHeadroom) bits \(hdr.bitsPerComponent)") }
  for (p, (x, y)) in zip(at, zip(row(plain, at), row(hdr, at))) { print("LIGHT at \(p) plain \(x) hdr \(y)") }
  exit(0)
}

setbuf(stdout, nil)
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
for s in NSScreen.screens {
  print("LIGHT screen now \(s.maximumExtendedDynamicRangeColorComponentValue) potential \(s.maximumPotentialExtendedDynamicRangeColorComponentValue)")
}
let dev = MTLCreateSystemDefaultDevice()
print("LIGHT card \(dev?.name ?? "none")")
var wins: [NSWindow] = []
var layers: [CAMetalLayer] = []
for (n, c) in [(1.0, 1.0, 1.0), (4.0, 4.0, 4.0), (4.0, 2.0, 0.5)].enumerated() {
  let w = NSWindow(contentRect: NSRect(x: 200 + n * 220, y: 300, width: 200, height: 200), styleMask: .borderless, backing: .buffered, defer: false)
  w.level = .floating
  let l = CAMetalLayer()
  l.device = dev
  l.pixelFormat = .rgba16Float
  l.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)
  l.wantsExtendedDynamicRangeContent = true
  l.drawableSize = CGSize(width: 200, height: 200)
  w.contentView!.wantsLayer = true
  l.frame = w.contentView!.bounds
  w.contentView!.layer!.addSublayer(l)
  w.orderFrontRegardless()
  wins.append(w); layers.append(l)
  if let q = dev?.makeCommandQueue() {
    for _ in 0..<2 {
      guard let d = l.nextDrawable(), let b = q.makeCommandBuffer() else { break }
      let p = MTLRenderPassDescriptor()
      p.colorAttachments[0].texture = d.texture
      p.colorAttachments[0].loadAction = .clear
      p.colorAttachments[0].storeAction = .store
      p.colorAttachments[0].clearColor = MTLClearColor(red: c.0, green: c.1, blue: c.2, alpha: 1)
      b.makeRenderCommandEncoder(descriptor: p)!.endEncoding()
      b.present(d); b.commit()
    }
  }
}
DispatchQueue.main.asyncAfter(deadline: .now() + 25) { exit(0) }
app.run()
