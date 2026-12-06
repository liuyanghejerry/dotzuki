import AVFoundation
import MetalKit
import SwiftUI

@main
struct DotzukiApp: App {
    var body: some Scene {
        WindowGroup {
            DotzukiGameView()
                .ignoresSafeArea()
        }
    }
}

final class DotzukiHostController: NSObject, MTKViewDelegate, ObservableObject {
    private var runner: OpaquePointer?
    private var inputMask: UInt8 = 0
    private var device: MTLDevice?
    private var queue: MTLCommandQueue?
    private var texture: MTLTexture?
    private let saveKey = "dotzuki.save.__BUNDLE_ID__"
    private let audioEngine = AVAudioEngine()
    private var audioNode: AVAudioSourceNode?

    override init() {
        super.init()
        bootRunner()
        startAudio()
    }

    deinit {
        persistSave()
        audioEngine.stop()
        if let r = runner {
            dotzuki_mobile_destroy(r)
        }
    }

    private func bootRunner() {
        guard let url = Bundle.main.url(forResource: "project", withExtension: "pack"),
              let pack = try? Data(contentsOf: url)
        else { return }
        let saveStr = UserDefaults.standard.string(forKey: saveKey) ?? ""
        let saveData = Data(saveStr.utf8)
        pack.withUnsafeBytes { packBuf in
            saveData.withUnsafeBytes { saveBuf in
                let packPtr = packBuf.bindMemory(to: UInt8.self).baseAddress
                let savePtr = saveBuf.bindMemory(to: CChar.self).baseAddress
                self.runner = dotzuki_mobile_create(
                    packPtr, pack.count,
                    saveData.isEmpty ? nil : savePtr, saveData.count
                )
            }
        }
    }

    private func startAudio() {
        guard let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: 2) else { return }
        let node = AVAudioSourceNode { [weak self] _, _, frameCount, audioBufferList -> OSStatus in
            let abl = UnsafeMutableAudioBufferListPointer(audioBufferList)
            var interleaved = [Float](repeating: 0, count: Int(frameCount) * 2)
            if let r = self?.runner {
                interleaved.withUnsafeMutableBufferPointer { buf in
                    _ = dotzuki_mobile_read_audio(r, buf.baseAddress, buf.count)
                }
            }
            for ch in 0..<min(2, abl.count) {
                guard let dst = abl[ch].mData?.assumingMemoryBound(to: Float.self) else { continue }
                for i in 0..<Int(frameCount) {
                    dst[i] = interleaved[i * 2 + ch]
                }
            }
            return noErr
        }
        audioNode = node
        audioEngine.attach(node)
        audioEngine.connect(node, to: audioEngine.mainMixerNode, format: format)
        try? audioEngine.start()
    }

    func setButton(_ bit: UInt8, down: Bool) {
        if down { inputMask |= bit } else { inputMask &= ~bit }
    }

    func tapCanvas(normX: Double, normY: Double) {
        guard let r = runner else { return }
        let w = dotzuki_mobile_width(r)
        let h = dotzuki_mobile_height(r)
        dotzuki_mobile_pointer_click(r, Float(normX) * Float(w), Float(normY) * Float(h))
    }

    func persistSave() {
        guard let r = runner else { return }
        var len: Int = 0
        if let ptr = dotzuki_mobile_export_save(r, &len), len > 0 {
            let data = Data(bytes: ptr, count: len)
            if let json = String(data: data, encoding: .utf8) {
                UserDefaults.standard.set(json, forKey: saveKey)
            }
            dotzuki_mobile_free_string(ptr, len)
        }
    }

    func configure(view: MTKView) {
        device = view.device
        queue = device?.makeCommandQueue()
        view.delegate = self
        view.preferredFramesPerSecond = 60
        view.framebufferOnly = false
    }

    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}

    func draw(in view: MTKView) {
        guard let r = runner, let device = device, let queue = queue,
              let drawable = view.currentDrawable,
              let pass = view.currentRenderPassDescriptor
        else { return }

        dotzuki_mobile_step(r, inputMask)
        let w = Int(dotzuki_mobile_width(r))
        let h = Int(dotzuki_mobile_height(r))
        guard w > 0, h > 0, let rgba = dotzuki_mobile_framebuffer(r) else { return }

        if texture == nil || texture?.width != w || texture?.height != h {
            let desc = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .rgba8Unorm, width: w, height: h, mipmapped: false
            )
            desc.usage = [.shaderRead]
            texture = device.makeTexture(descriptor: desc)
        }
        texture?.replace(
            region: MTLRegionMake2D(0, 0, w, h),
            mipmapLevel: 0,
            withBytes: rgba,
            bytesPerRow: w * 4
        )
        if let cmd = queue.makeCommandBuffer(),
           let enc = cmd.makeRenderCommandEncoder(descriptor: pass)
        {
            enc.endEncoding()
            cmd.present(drawable)
            cmd.commit()
        }
    }
}

struct MetalCanvasView: UIViewRepresentable {
    let host: DotzukiHostController

    func makeUIView(context: Context) -> MTKView {
        let view = MTKView(frame: .zero, device: MTLCreateSystemDefaultDevice())
        host.configure(view: view)
        return view
    }

    func updateUIView(_ uiView: MTKView, context: Context) {}
}

struct DotzukiGameView: View {
    @StateObject private var host = DotzukiHostController()

    var body: some View {
        ZStack {
            Color.black
            VStack(spacing: 12) {
                GeometryReader { geo in
                    MetalCanvasView(host: host)
                        .aspectRatio(160.0 / 144.0, contentMode: .fit)
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onEnded { value in
                                    let nx = max(0, min(1, value.location.x / max(1, geo.size.width)))
                                    let ny = max(0, min(1, value.location.y / max(1, geo.size.height)))
                                    host.tapCanvas(normX: nx, normY: ny)
                                }
                        )
                }
                HStack {
                    VStack(spacing: 6) {
                        padButton("▲", bit: 1 << 2)
                        HStack(spacing: 6) {
                            padButton("◀", bit: 1 << 1)
                            padButton("▼", bit: 1 << 3)
                            padButton("▶", bit: 1 << 0)
                        }
                    }
                    Spacer()
                    HStack(spacing: 12) {
                        padButton("B", bit: 1 << 5)
                        padButton("A", bit: 1 << 4)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 20)
            }
        }
    }

    private func padButton(_ label: String, bit: UInt8) -> some View {
        Text(label)
            .font(.headline)
            .frame(width: 48, height: 48)
            .background(Color.white.opacity(0.18))
            .foregroundColor(.white)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { _ in host.setButton(bit, down: true) }
                    .onEnded { _ in host.setButton(bit, down: false) }
            )
    }
}
