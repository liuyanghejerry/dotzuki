import GameController
import SwiftUI
import UIKit

struct WindowMetrics: Equatable {
    let size: CGSize
    let regions: PlayerRegions
    let density, scale: CGFloat
}

struct WindowWidget: Decodable {
    let bounds, content: [CGFloat]
    let text, font, align, color, background: String
    let size, spacing: CGFloat
    let modal, interactive: Bool

    var rect: CGRect { CGRect(x: bounds[0], y: bounds[1], width: bounds[2], height: bounds[3]) }
}

struct WindowSnapshot: Decodable {
    let revision: UInt32
    let widgets: [WindowWidget]
}

private struct WindowRequest: Decodable {
    let type: String
    let value, initial: String?
}

// All runtime calls stay on the same thread as the Metal draw loop.
final class WindowHost: ObservableObject {
    @Published private(set) var scene = WindowSnapshot(revision: 0, widgets: [])
    @Published private(set) var bitmap: UIImage?
    @Published var draft: String?
    private(set) var active = true
    private(set) var audible = true
    private var runtime: OpaquePointer?
    private var size = CGSize.zero
    private var density: CGFloat = 1
    private var masks = [String: Int]()
    private var fingers = Set<UInt32>()
    private var escape = false
    private var now: UInt64 { UInt64(ProcessInfo.processInfo.systemUptime * 1000) }

    func attach(_ runner: OpaquePointer?) {
        runtime = runner
        guard runner != nil else { return }
        send(["type": "capabilities", "value": [
            "haptics": true, "orientation": true, "text_input": true, "audio_focus": true,
            "back": true, "gamepad": true, "keyboard": true, "mouse": true
        ]])
    }

    private func send(_ event: [String: Any]) {
        guard let r = runtime, let bytes = try? JSONSerialization.data(withJSONObject: event) else { return }
        bytes.withUnsafeBytes { buf in
            _ = dotzuki_mobile_host_event(r, buf.bindMemory(to: UInt8.self).baseAddress, buf.count)
        }
    }

    private func read(_ channel: UInt32, after: UInt32 = 0) -> Data? {
        guard let r = runtime else { return nil }
        let count = dotzuki_mobile_copy_host(r, channel, after, nil, 0)
        guard count > 0 else { return nil }
        var data = Data(count: count)
        let copied = data.withUnsafeMutableBytes { buf in
            dotzuki_mobile_copy_host(r, channel, after, buf.bindMemory(to: UInt8.self).baseAddress, count)
        }
        return count == copied ? data : nil
    }

    func layout(_ window: CGSize, _ panes: PlayerRegions, _ d: CGFloat, _ scale: CGFloat) {
        size = window
        density = d
        func rect(_ r: CGRect) -> [CGFloat] { [r.minX, r.minY, r.width, r.height] }
        let geometry: [String: Any] = [
            "width": window.width, "height": window.height, "density": d, "ui_scale": min(4, max(0.5, scale)),
            "scene": rect(panes.scene), "controls": rect(panes.controls), "details": rect(panes.details),
            "tabletop": panes.tabletop
        ]
        send(["type": "viewport", "value": geometry])
    }

    func cancel() {
        fingers.removeAll()
        masks.removeAll()
        send(["type": "cancel"])
    }

    func focus(_ value: Bool) {
        active = value
        if !active { draft = nil }
        send(["type": "focus", "active": value])
    }

    func audioFocus(_ value: Bool) {
        audible = value
        send(["type": "audio_focus", "active": value])
    }

    func finish(_ commit: Bool) {
        guard let text = draft else { return }
        draft = nil
        send(["type": "text", "value": commit ? text as Any : NSNull()])
    }

    func back() {
        if draft != nil { finish(false) }
        else { send(["type": "back"]) }
    }

    func pointer(_ touch: UITouch, in view: UIView, _ phase: String) {
        let id = UInt32(truncatingIfNeeded: ObjectIdentifier(touch).hashValue)
        if phase == "down" { fingers.insert(id) }
        guard fingers.contains(id) else { return }
        if phase == "cancel" || phase == "up" { fingers.remove(id) }
        let p = touch.location(in: view)
        send(["type": "pointer", "phase": phase, "ms": now, "id": id, "x": p.x, "y": p.y,
              "source": touch.type == .indirectPointer ? "mouse" : "touch"])
    }

    private func buttons(_ source: String, _ id: Int, _ mask: Int) {
        let key = source + String(id)
        guard (masks[key] ?? 0) != mask else { return }
        masks[key] = mask
        send(["type": "buttons", "source": source, "id": id, "mask": mask])
    }

    private func pollDevices() {
        let keyboard = GCKeyboard.coalesced?.keyboardInput
        let keys: [GCKeyCode] = [.keyZ, .keyX, .leftShift, .returnOrEnter, .rightArrow, .leftArrow,
                                .upArrow, .downArrow, .keyE, .keyQ]
        var mask = 0
        for (i, key) in keys.enumerated() where keyboard?.button(forKeyCode: key)?.isPressed == true {
            mask |= 1 << i
        }
        buttons("keyboard", 0, mask)
        let pressed = keyboard?.button(forKeyCode: .escape)?.isPressed == true
        if pressed && !escape { back() }
        escape = pressed
        let pads = GCController.controllers().compactMap { $0.extendedGamepad }
        for i in 0..<4 {
            guard i < pads.count else { buttons("gamepad", i, 0); continue }
            let pad = pads[i]
            let held = [pad.buttonA.isPressed, pad.buttonB.isPressed, pad.buttonOptions?.isPressed == true,
                        pad.buttonMenu.isPressed, pad.dpad.right.isPressed || pad.leftThumbstick.xAxis.value > 0.5,
                        pad.dpad.left.isPressed || pad.leftThumbstick.xAxis.value < -0.5,
                        pad.dpad.up.isPressed || pad.leftThumbstick.yAxis.value > 0.5,
                        pad.dpad.down.isPressed || pad.leftThumbstick.yAxis.value < -0.5,
                        pad.rightShoulder.isPressed, pad.leftShoulder.isPressed]
            var bits = 0
            for (j, down) in held.enumerated() where down { bits |= 1 << j }
            buttons("gamepad", i, bits)
        }
    }

    private func surface() -> UIImage? {
        let w = Int(ceil(size.width * density)), h = Int(ceil(size.height * density))
        guard let rgba = read(2), rgba.count == w * h * 4,
              let source = CGDataProvider(data: rgba as CFData),
              let image = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                provider: source, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        return UIImage(cgImage: image, scale: density, orientation: .up)
    }

    func poll(_ window: UIWindowScene?) {
        if draft == nil { pollDevices() }
        if !fingers.isEmpty { send(["type": "clock", "ms": now]) }
        if let data = read(1, after: scene.revision),
           let next = try? JSONDecoder().decode(WindowSnapshot.self, from: data) {
            bitmap = next.widgets.contains { !$0.font.isEmpty && $0.font != "system" } ? surface() : nil
            scene = next
        }
        guard let bytes = read(0), let request = try? JSONDecoder().decode(WindowRequest.self, from: bytes)
        else { return }
        switch request.type {
        case "haptic": UIImpactFeedbackGenerator(style: .light).impactOccurred()
        case "text_input": cancel(); draft = request.initial ?? ""
        case "dismiss_keyboard": draft = nil
        case "orientation":
            var allowed: UIInterfaceOrientationMask = .all
            if request.value == "portrait" { allowed = .portrait }
            if request.value == "landscape" { allowed = .landscape }
            window?.requestGeometryUpdate(.iOS(interfaceOrientations: allowed))
        default: break
        }
    }
}

private struct WindowSurface: UIViewRepresentable {
    let host: WindowHost
    let map: CGRect

    final class Capture: UIView {
        weak var host: WindowHost?
        var map = CGRect.zero
        override func point(inside p: CGPoint, with event: UIEvent?) -> Bool {
            guard let host, host.active else { return false }
            return host.draft != nil || map.contains(p) ||
                host.scene.widgets.contains { $0.modal || ($0.interactive && $0.rect.contains(p)) }
        }
        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
            for t in touches { host?.pointer(t, in: self, "down") }
        }
        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
            for t in touches { host?.pointer(t, in: self, "move") }
        }
        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
            for t in touches { host?.pointer(t, in: self, "up") }
        }
        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
            for t in touches { host?.pointer(t, in: self, "cancel") }
        }
    }
    func makeUIView(context: Context) -> Capture {
        let v = Capture()
        v.isMultipleTouchEnabled = true
        return v
    }
    func updateUIView(_ view: Capture, context: Context) { view.host = host; view.map = map }
}

struct WindowOverlay: View {
    @ObservedObject var host: WindowHost
    let controls, map: CGRect
    @FocusState private var typing: Bool
    private var zh: Bool { Locale.preferredLanguages.first?.hasPrefix("zh") == true }

    private func color(_ s: String, fallback: Color) -> Color {
        guard s.hasPrefix("#"), s.count == 7 || s.count == 9,
              var n = UInt64(s.dropFirst(), radix: 16) else { return fallback }
        if s.count == 7 { n = (n << 8) | 255 }
        func byte(_ shift: Int) -> Double { Double((n >> shift) & 255) / 255 }
        return Color(red: byte(24), green: byte(16), blue: byte(8), opacity: byte(0))
    }

    private func widget(_ w: WindowWidget) -> some View {
        let rect = w.rect
        let align: TextAlignment = w.align == "center" ? .center : w.align == "right" ? .trailing : .leading
        return ZStack(alignment: .topLeading) {
            color(w.background, fallback: .clear)
            Text(verbatim: w.text).font(.system(size: w.size)).lineSpacing(w.spacing)
                .foregroundColor(color(w.color, fallback: .black)).multilineTextAlignment(align)
                .frame(width: w.content[2], height: w.content[3],
                       alignment: align == .center ? .top : align == .trailing ? .topTrailing : .topLeading)
                .offset(x: w.content[0] - rect.minX, y: w.content[1] - rect.minY)
        }
        .frame(width: rect.width, height: rect.height).clipped()
        .position(x: rect.midX, y: rect.midY)
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            Group {
                if let bitmap = host.bitmap {
                    Image(uiImage: bitmap).resizable().interpolation(.none)
                } else {
                    ForEach(host.scene.widgets.indices, id: \.self) { i in widget(host.scene.widgets[i]) }
                }
            }.allowsHitTesting(false)
            WindowSurface(host: host, map: map)
            if host.draft != nil {
                VStack {
                    TextField(zh ? "输入文字" : "Enter text",
                              text: Binding(get: { host.draft ?? "" }, set: { host.draft = $0 }))
                        .textFieldStyle(.roundedBorder).focused($typing).onSubmit { host.finish(true) }
                    HStack {
                        Button(zh ? "取消" : "Cancel") { host.finish(false) }
                        Button(zh ? "确定" : "OK") { host.finish(true) }
                    }.buttonStyle(.bordered)
                }
                .padding().frame(width: controls.width, height: controls.height).background(.regularMaterial)
                .clipped().position(x: controls.midX, y: controls.midY).onAppear { typing = true }
            }
        }
    }
}
