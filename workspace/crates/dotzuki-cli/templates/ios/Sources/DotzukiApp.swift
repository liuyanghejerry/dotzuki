import AVFoundation
import MetalKit
import SwiftUI

@main
struct DotzukiApp: App {
    var body: some Scene {
        WindowGroup {
            DotzukiGameView()
                .background(Color.black.ignoresSafeArea())
        }
    }
}

final class DotzukiHostController: NSObject, MTKViewDelegate, ObservableObject {
    @Published private(set) var snapshot: Snapshot?
    let windowHost = WindowHost()
    private var pipeline: MTLRenderPipelineState?
    private var pending: UInt8 = 0
    private var runner: OpaquePointer?
    private var inputMask: UInt8 = 0
    private var device: MTLDevice?
    private var queue: MTLCommandQueue?
    private var texture: MTLTexture?
    private var frameBuffer: [UInt8] = []
    private let saveKey = "dotzuki.save.__BUNDLE_ID__"
    private let audioEngine = AVAudioEngine()
    private var audioNode: AVAudioSourceNode?

    override init() {
        super.init()
        bootRunner()
        windowHost.attach(runner)
        refreshPanel()
        startAudio()
    }

    deinit {
        persistSave()
        audioEngine.stop()
        windowHost.attach(nil)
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
                let savePtr = saveBuf.bindMemory(to: UInt8.self).baseAddress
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
                    _ = dotzuki_mobile_audio_fill(r, buf.baseAddress, UInt32(frameCount))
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
        if down { inputMask |= bit; pending |= bit } else { inputMask &= ~bit }
    }

    func cancelButton(_ bit: UInt8) {
        pending &= ~bit
        inputMask &= ~bit
    }

    func focus(_ active: Bool) {
        cancelInput()
        windowHost.focus(active)
        if active && windowHost.audible { try? audioEngine.start() }
        else { audioEngine.pause(); persistSave() }
    }

    func interruption(_ notification: Notification) {
        guard let raw = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
              let kind = AVAudioSession.InterruptionType(rawValue: raw) else { return }
        let resume = kind == .ended
        windowHost.audioFocus(resume)
        if resume && windowHost.active { try? audioEngine.start() }
        else { audioEngine.pause() }
    }

    func cancelInput() {
        windowHost.cancel()
        pending = 0
        inputMask = 0
        if let r = runner { dotzuki_mobile_cancel_pointer_input(r) }
    }

    var gameSize: CGSize {
        guard let r = runner else { return CGSize(width: 320, height: 240) }
        let w = CGFloat(dotzuki_mobile_width(r))
        let h = CGFloat(dotzuki_mobile_height(r))
        return w > 0 && h > 0 ? CGSize(width: w, height: h) : CGSize(width: 320, height: 240)
    }

    func action(_ revision: UInt32, _ command: Int32) {
        if let r = runner { _ = dotzuki_mobile_panel_action(r, revision, command) }
    }

    private func refreshPanel() {
        guard let r = runner else { return }
        let after = snapshot?.revision ?? 0
        let n = dotzuki_mobile_copy_panel(r, after, nil, 0)
        guard n > 0 else { return }
        var bytes = [UInt8](repeating: 0, count: n)
        let copied = bytes.withUnsafeMutableBufferPointer {
            dotzuki_mobile_copy_panel(r, after, $0.baseAddress, $0.count)
        }
        guard copied == n, let next = try? JSONDecoder().decode(Snapshot.self, from: Data(bytes)) else { return }
        if next.panel.pad != snapshot?.panel.pad { cancelInput() }
        snapshot = next
    }

    func persistSave() {
        guard let r = runner else { return }
        let needed = dotzuki_mobile_export_save(r, nil, 0)
        guard needed > 0 else { return }
        var buf = [UInt8](repeating: 0, count: needed)
        let written = buf.withUnsafeMutableBufferPointer { ptr in
            dotzuki_mobile_export_save(r, ptr.baseAddress, ptr.count)
        }
        if written > 0, let json = String(bytes: buf.prefix(written), encoding: .utf8) {
            UserDefaults.standard.set(json, forKey: saveKey)
        }
    }

    func configure(view: MTKView) {
        device = view.device
        queue = device?.makeCommandQueue()
        let library = device?.makeDefaultLibrary()
        let desc = MTLRenderPipelineDescriptor()
        desc.vertexFunction = library?.makeFunction(name: "fullscreen")
        desc.fragmentFunction = library?.makeFunction(name: "pixelColor")
        desc.colorAttachments[0].pixelFormat = view.colorPixelFormat
        pipeline = try? device?.makeRenderPipelineState(descriptor: desc)
        view.delegate = self
        view.preferredFramesPerSecond = 60
        view.framebufferOnly = true
    }

    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}

    func draw(in view: MTKView) {
        guard let r = runner, let device = device, let queue = queue,
              let drawable = view.currentDrawable,
              let pass = view.currentRenderPassDescriptor
        else { return }

        guard windowHost.active else { return }
        windowHost.poll(view.window?.windowScene)
        _ = dotzuki_mobile_tick(r, inputMask | pending)
        pending = 0
        refreshPanel()
        let w = Int(dotzuki_mobile_width(r))
        let h = Int(dotzuki_mobile_height(r))
        let frameLen = dotzuki_mobile_frame_len(r)
        guard w > 0, h > 0, frameLen >= w * h * 4 else { return }

        if frameBuffer.count != frameLen {
            frameBuffer = [UInt8](repeating: 0, count: frameLen)
        }
        let copied = frameBuffer.withUnsafeMutableBufferPointer { ptr in
            dotzuki_mobile_copy_frame(r, ptr.baseAddress, ptr.count)
        }
        guard copied >= w * h * 4 else { return }

        if texture == nil || texture?.width != w || texture?.height != h {
            let desc = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .rgba8Unorm, width: w, height: h, mipmapped: false
            )
            desc.usage = [.shaderRead]
            texture = device.makeTexture(descriptor: desc)
        }
        frameBuffer.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            texture?.replace(
                region: MTLRegionMake2D(0, 0, w, h),
                mipmapLevel: 0,
                withBytes: base,
                bytesPerRow: w * 4
            )
        }
        if let pipeline, let texture, let cmd = queue.makeCommandBuffer(),
           let enc = cmd.makeRenderCommandEncoder(descriptor: pass)
        {
            enc.setRenderPipelineState(pipeline)
            enc.setFragmentTexture(texture, index: 0)
            enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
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
