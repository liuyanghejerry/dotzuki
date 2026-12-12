import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

// Synthetic window coordinates, in points. No device-specific dimensions.
@main
struct LayoutReplay {
    static func main() {
        let size = CGSize(width: 830, height: 720)
        let camera = CGRect(x: 380, y: 10, width: 42, height: 34)
        let book = CGRect(x: 393, y: 0, width: 20, height: size.height)
        let hinge = CGRect(x: 0, y: 310, width: size.width, height: 4)

        func layout(_ divisions: [CGRect], _ occlusions: [CGRect] = [], mirrored: Bool = false) -> PlayerRegions {
            PlayerRegions(size: size, insets: (24, 57, 32, 13),
                          occlusions: occlusions, divisions: divisions, mirrored: mirrored)
        }

        let flat = layout([])
        precondition(!flat.tabletop && flat.details.isEmpty)
        precondition(flat.controls.minX == 57 && flat.controls.maxX == 817)
        precondition(flat.controls.maxY == 688)
        // A camera already above the safe area must not shrink the scene again.
        precondition(layout([], [CGRect(x: 300, y: 2, width: 42, height: 22)]) == flat)
        precondition(layout([book.offsetBy(dx: 500, dy: 0)]) == flat)

        let folded = layout([book], [camera])
        precondition(!folded.tabletop && folded.scene.maxX <= book.minX)
        precondition(folded.controls == CGRect(x: 413, y: 44, width: 404, height: 644))
        let swapped = layout([book], [camera], mirrored: true)
        precondition(swapped.scene.minX >= book.maxX && swapped.controls.maxX == book.minX)
        precondition(swapped.controls.minX == 57)

        let hover = layout([hinge], [camera])
        precondition(hover.tabletop && hover.scene.minY == 44 && hover.scene.maxY == 304)
        precondition(hover.controls.minY == 320 && hover.controls.maxY == 688)
        precondition(layout([hinge], [camera], mirrored: true) == hover)
        for regions in [flat, folded, swapped, hover] {
            precondition(abs(regions.scene.width * 3 - regions.scene.height * 4) < 0.001)
            // Adjacent panes may share an edge but must never share any area.
            precondition(regions.scene.intersection(regions.controls).isEmpty)
        }

        // Rotation can move the camera to either short edge of a wide window.
        for right in [true, false] {
            let cut = CGRect(x: right ? 806 : 0, y: 140, width: 46, height: 38)
            let wide = PlayerRegions(size: CGSize(width: 852, height: 393),
                                     insets: (0, right ? 18 : 32, 21, right ? 32 : 18),
                                     occlusions: [cut], divisions: [], mirrored: !right)
            precondition(wide.controls.maxY == 372)
            precondition(right ? wide.controls.maxX == cut.minX : wide.controls.minX == cut.maxX)
            precondition(!wide.scene.intersects(cut))
        }
        let collapsed = PlayerRegions(size: .zero, insets: (24, 57, 32, 13),
                                      occlusions: [], divisions: [], mirrored: false)
        precondition(collapsed.scene.isEmpty && collapsed.controls.isEmpty)
        print("Passed Swift layout replay: safe areas, cutouts, rotation, book, tabletop, split view and resize")
    }
}
