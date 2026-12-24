import SwiftUI
import AVFoundation

struct Snapshot: Decodable {
    let revision: UInt32
    let panel: Panel

    struct Panel: Decodable {
        let kind, text: String
        let rows: [String]
        let selected: Int
        let enabled, back, advance: Bool
        let extra: String?
        var pad: Bool { kind == "map" || kind == "idle" }
    }
}

private extension PlayerRegions {
    init(_ proxy: GeometryProxy, mirrored: Bool, gameSize: CGSize = CGSize(width: 320, height: 240)) {
        let edges = proxy.safeAreaInsets
        var divisions: [CGRect] = []
        var occlusions: [CGRect] = []
        #if compiler(>=6.4) && !targetEnvironment(macCatalyst)
        if #available(iOS 27.1, *) {
            divisions = proxy.reservedRegions(kind: .division).map { $0.frame }
            occlusions = proxy.reservedRegions(kind: .occlusion).map { $0.frame }
        }
        #endif
        self.init(size: proxy.size, insets: (edges.top, edges.leading, edges.bottom, edges.trailing),
                  occlusions: occlusions, divisions: divisions, mirrored: mirrored, gameSize: gameSize)
    }
}

// Using UIKit tracking lets a ScrollView cancel a press. Moving back onto
// the original view after crossing a seam cannot revive that touch.
private struct PressSurface: UIViewRepresentable {
    var down: () -> Void = {}
    var cancel: () -> Void = {}
    let up: (CGPoint) -> Void

    final class Tracker: UIView {
        var handlers: PressSurface?
        var start: CGPoint?
        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
            guard start == nil, touches.count == 1, let touch = touches.first else { abort(); return }
            start = touch.location(in: self)
            handlers?.down()
        }
        private func valid(_ point: CGPoint) -> Bool {
            guard let start else { return false }
            return bounds.contains(point) && hypot(point.x - start.x, point.y - start.y) <= 8
        }
        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
            if let point = touches.first?.location(in: self), !valid(point) { abort() }
        }
        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
            guard let point = touches.first?.location(in: self), valid(point) else { abort(); return }
            start = nil
            handlers?.up(point)
        }
        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { abort() }
        func abort() {
            if start != nil { handlers?.cancel() }
            start = nil
        }
    }

    func makeUIView(context: Context) -> Tracker {
        let view = Tracker()
        view.isMultipleTouchEnabled = true
        return view
    }
    func updateUIView(_ view: Tracker, context: Context) { view.handlers = self }
    static func dismantleUIView(_ view: Tracker, coordinator: ()) { view.abort() }
}

private extension View {
    func placed(_ rect: CGRect) -> some View {
        frame(width: rect.width, height: rect.height).clipped()
            .contentShape(Rectangle()).position(x: rect.midX, y: rect.midY)
    }
}

struct DotzukiGameView: View {
    @StateObject private var host = DotzukiHostController()
    @Environment(\.scenePhase) private var phase
    @Environment(\.displayScale) private var density
    @ScaledMetric private var uiScale: CGFloat = 1
    @AppStorage("dotzuki.mirrored") private var mirrored = false
    private var zh: Bool { Locale.preferredLanguages.first?.hasPrefix("zh") == true }
    private let paper = Color(red: 0.984, green: 0.957, blue: 0.875)
    private let accent = Color(red: 0.13, green: 0.41, blue: 0.35)

    var body: some View {
        GeometryReader { proxy in
            let layout = PlayerRegions(proxy, mirrored: mirrored, gameSize: host.gameSize)
            ZStack(alignment: .topLeading) {
                MetalCanvasView(host: host).placed(layout.scene)
                if let state = host.snapshot {
                    commands(state, separate: !layout.details.isEmpty)
                        .padding(8).background(paper).placed(layout.controls)
                        .id(NSValue(cgRect: layout.controls)).id(state.revision)
                    if !layout.details.isEmpty {
                        ScrollView { Text(state.panel.text).padding() }
                            .foregroundStyle(.black).background(paper).placed(layout.details)
                    }
                }
                WindowOverlay(host: host.windowHost, controls: layout.controls,
                              map: !layout.tabletop && host.snapshot?.panel.kind == "map" ? layout.scene : .zero)
                    .frame(width: proxy.size.width, height: proxy.size.height)
            }
            .onAppear { host.windowHost.layout(proxy.size, layout, density, uiScale) }
            .onChange(of: WindowMetrics(size: proxy.size, regions: layout, density: density, scale: uiScale)) { m in
                host.cancelInput()
                host.windowHost.layout(m.size, m.regions, m.density, m.scale)
            }
            .onChange(of: phase) { host.focus($0 == .active) }
            .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.interruptionNotification)) {
                host.interruption($0)
            }
            .accessibilityAction(.escape) { host.windowHost.back() }
        }
    }

    @ViewBuilder private func commands(_ snapshot: Snapshot, separate: Bool) -> some View {
        let p = snapshot.panel
        let revision = snapshot.revision
        if p.pad {
            ViewThatFits(in: .vertical) {
                VStack(spacing: 12) {
                    pad
                    menuBar(revision, enabled: p.kind == "map")
                }
                HStack { pad; menuBar(revision, enabled: p.kind == "map") }
                    .fixedSize(horizontal: false, vertical: true)
            }
        } else {
            VStack(spacing: 6) {
                ScrollView {
                    VStack(spacing: 6) {
                        if p.advance {
                            command(p.text, revision, -1)
                        } else {
                            if !separate && !p.text.isEmpty {
                                Text(p.text).font(.headline).foregroundStyle(.black).padding(6)
                            }
                            ForEach(p.rows.indices, id: \.self) { i in
                                command(p.rows[i], revision, Int32(i), active: p.enabled && i == p.selected)
                                    .allowsHitTesting(p.enabled)
                            }
                            if let label = p.extra { command(label, revision, -3) }
                        }
                    }
                }
                if p.advance { command(zh ? "继续  ▸" : "Continue  ▸", revision, -1, active: true) }
                if p.back { command(zh ? "返回" : "Back", revision, -2) }
                else if p.kind == "choice" { Color.clear.frame(height: 48) }
            }
        }
    }

    private func command(_ title: String, _ revision: UInt32, _ action: Int32, active: Bool = false) -> some View {
        Text(title).font(.body.weight(.medium)).multilineTextAlignment(.leading)
            .foregroundStyle(active ? Color.white : Color.black)
            .padding(10).frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(active ? accent : Color.white, in: RoundedRectangle(cornerRadius: 10))
            .overlay { PressSurface { _ in host.action(revision, action) } }
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { host.action(revision, action) }
    }

    private func menuBar(_ revision: UInt32, enabled: Bool) -> some View {
        HStack {
            Button(zh ? "换边" : "Swap") { mirrored.toggle() }
                .frame(minWidth: 48, minHeight: 48).foregroundStyle(accent)
            command(zh ? "菜单" : "Menu", revision, -4, active: true).allowsHitTesting(enabled)
        }
    }

    private var pad: some View {
        HStack(spacing: 6) {
            VStack(spacing: 4) {
                key("▲", 64)
                HStack(spacing: 4) { key("◀", 32); key("▼", 128); key("▶", 16) }
                    .environment(\.layoutDirection, .leftToRight)
            }
            Spacer(minLength: 0)
            VStack(spacing: 4) { key("A", 1); key("B", 2) }
        }.frame(maxWidth: 480)
        .environment(\.layoutDirection, mirrored ? .rightToLeft : .leftToRight)
    }

    private func key(_ label: String, _ bit: UInt8) -> some View {
        Text(label).font(.headline).frame(width: 46, height: 46)
            .background(accent, in: RoundedRectangle(cornerRadius: 10)).foregroundStyle(.white)
            .overlay {
                PressSurface(down: { host.setButton(bit, down: true) }, cancel: { host.cancelButton(bit) }) { _ in
                    host.setButton(bit, down: false)
                }
            }
    }
}
