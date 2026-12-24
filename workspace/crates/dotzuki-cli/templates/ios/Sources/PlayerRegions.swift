import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

// Input rectangles are in window-local points. Keep this calculation usable
// without SwiftUI so the same geometry can be replayed against the Rust ABI.
struct PlayerRegions: Equatable {
    let scene, controls, details: CGRect
    let tabletop: Bool

    init(size: CGSize, insets: (top: CGFloat, left: CGFloat, bottom: CGFloat, right: CGFloat),
         occlusions: [CGRect], divisions: [CGRect], mirrored: Bool,
         gameSize: CGSize = CGSize(width: 320, height: 240)) {
        var safe = CGRect(x: insets.left, y: insets.top,
                          width: max(0, size.width - insets.left - insets.right),
                          height: max(0, size.height - insets.top - insets.bottom))
        // Only remove the part of a camera cutout not already excluded by the insets.
        for region in occlusions {
            let cut = safe.intersection(region)
            if cut.isEmpty { continue }
            let candidates = [
                CGRect(x: safe.minX, y: cut.maxY, width: safe.width, height: safe.maxY - cut.maxY),
                CGRect(x: cut.maxX, y: safe.minY, width: safe.maxX - cut.maxX, height: safe.height),
                CGRect(x: safe.minX, y: safe.minY, width: safe.width, height: cut.minY - safe.minY),
                CGRect(x: safe.minX, y: safe.minY, width: cut.minX - safe.minX, height: safe.height)
            ]
            safe = candidates.max { $0.width * $0.height < $1.width * $1.height } ?? .zero
        }
        var input: [Float] = [Float(safe.minX), Float(safe.minY), Float(safe.width), Float(safe.height),
                              mirrored ? 1 : 0, 0, 0]
        for fold in divisions.prefix(2) {
            input += [Float(fold.minX), Float(fold.minY), Float(fold.width), Float(fold.height)]
        }
        var result = [Float](repeating: 0, count: 12)
        _ = dotzuki_mobile_touch_layout(input, input.count, &result)
        func rect(_ i: Int) -> CGRect {
            CGRect(x: CGFloat(result[i]), y: CGFloat(result[i+1]),
                   width: CGFloat(result[i+2]), height: CGFloat(result[i+3]))
        }
        let area = rect(0)
        let gw = max(1, gameSize.width)
        let gh = max(1, gameSize.height)
        let scale = min(area.width / gw, area.height / gh)
        scene = CGRect(x: area.midX - (gw * 0.5) * scale, y: area.midY - (gh * 0.5) * scale,
                       width: gw * scale, height: gh * scale)
        controls = rect(4)
        details = rect(8)
        tabletop = controls.minY > area.maxY + 0.5
    }
}
