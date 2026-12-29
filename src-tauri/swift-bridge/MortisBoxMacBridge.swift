import AppKit
import ApplicationServices
import AVFoundation
import CoreGraphics
import CoreImage
import CoreMedia
import CoreVideo
import Foundation
import ImageIO
import ScreenCaptureKit
import VideoToolbox
import Vision

private final class SendableBox<T>: @unchecked Sendable {
    var value: T
    init(_ value: T) { self.value = value }
}

private func runOnMainSync<T>(_ block: () -> T) -> T {
    if Thread.isMainThread {
        return block()
    }
    return DispatchQueue.main.sync(execute: block)
}

private func displayScaleFactor(_ displayId: CGDirectDisplayID) -> Double {
    if let mode = CGDisplayCopyDisplayMode(displayId), mode.width > 0 {
        let ratio = Double(mode.pixelWidth) / Double(mode.width)
        if ratio.isFinite && ratio > 0 {
            return ratio
        }
    }
    return 1.0
}

// MARK: - String FFI Helpers

private func makeCString(_ str: String) -> UnsafeMutablePointer<CChar>? {
    return strdup(str)
}

@_cdecl("mb_free_string")
public func mb_free_string(_ ptr: UnsafeMutablePointer<CChar>?) {
    if let p = ptr {
        free(p)
    }
}

// MARK: - 1. Mouse-Only Scroll Reverser (Preserves Trackpad Natural Scrolling!)

private final class ScrollTapController {
    static let shared = ScrollTapController()

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var workerThread: Thread?
    private var workerRunLoop: CFRunLoop?

    var reverseHorizontal: Bool = false
    var mouseOnly: Bool = true

    func start(reverseHorizontal: Bool, mouseOnly: Bool) -> Bool {
        stop()
        self.reverseHorizontal = reverseHorizontal
        self.mouseOnly = mouseOnly

        guard AXIsProcessTrusted() else {
            let opts = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
            AXIsProcessTrustedWithOptions(opts)
            return false
        }

        let sem = DispatchSemaphore(value: 0)
        let startedBox = SendableBox<Bool>(false)

        let thread = Thread { [weak self] in
            guard let self = self else {
                sem.signal()
                return
            }
            let mask = CGEventMask(1 << CGEventType.scrollWheel.rawValue)
            let callback: CGEventTapCallBack = { _, type, event, refcon in
                guard let refcon = refcon else {
                    return Unmanaged.passUnretained(event)
                }
                let ctrl = Unmanaged<ScrollTapController>.fromOpaque(refcon).takeUnretainedValue()
                if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
                    if let tap = ctrl.eventTap {
                        CGEvent.tapEnable(tap: tap, enable: true)
                    }
                    return Unmanaged.passUnretained(event)
                }
                guard type == .scrollWheel else {
                    return Unmanaged.passUnretained(event)
                }
                // Key macOS distinction: 0 = discrete physical mouse wheel; 1 = continuous trackpad gesture
                let isContinuous = event.getIntegerValueField(.scrollWheelEventIsContinuous)
                if ctrl.mouseOnly && isContinuous != 0 {
                    return Unmanaged.passUnretained(event)
                }

                let dy = event.getIntegerValueField(.scrollWheelEventDeltaAxis1)
                event.setIntegerValueField(.scrollWheelEventDeltaAxis1, value: -dy)

                let ptY = event.getDoubleValueField(.scrollWheelEventPointDeltaAxis1)
                event.setDoubleValueField(.scrollWheelEventPointDeltaAxis1, value: -ptY)

                if ctrl.reverseHorizontal {
                    let dx = event.getIntegerValueField(.scrollWheelEventDeltaAxis2)
                    event.setIntegerValueField(.scrollWheelEventDeltaAxis2, value: -dx)
                    let ptX = event.getDoubleValueField(.scrollWheelEventPointDeltaAxis2)
                    event.setDoubleValueField(.scrollWheelEventPointDeltaAxis2, value: -ptX)
                }

                return Unmanaged.passUnretained(event)
            }

            let selfPtr = Unmanaged.passUnretained(self).toOpaque()
            guard let tap = CGEvent.tapCreate(
                tap: .cghidEventTap,
                place: .headInsertEventTap,
                options: .defaultTap,
                eventsOfInterest: mask,
                callback: callback,
                userInfo: selfPtr
            ) else {
                sem.signal()
                return
            }

            let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
            let rl = CFRunLoopGetCurrent()
            self.eventTap = tap
            self.runLoopSource = source
            self.workerRunLoop = rl

            CFRunLoopAddSource(rl, source, .commonModes)
            CGEvent.tapEnable(tap: tap, enable: true)
            startedBox.value = true
            sem.signal()
            CFRunLoopRun()
        }
        thread.name = "MortisBoxScrollTap"
        self.workerThread = thread
        thread.start()

        _ = sem.wait(timeout: .now() + 1.5)
        return startedBox.value
    }

    func stop() {
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
        }
        if let rl = workerRunLoop {
            CFRunLoopStop(rl)
        }
        eventTap = nil
        runLoopSource = nil
        workerRunLoop = nil
        workerThread = nil
    }
}

@_cdecl("mb_scroll_start")
public func mb_scroll_start(_ reverseHorizontal: Bool, _ mouseOnly: Bool) -> Bool {
    return ScrollTapController.shared.start(
        reverseHorizontal: reverseHorizontal,
        mouseOnly: mouseOnly
    )
}

@_cdecl("mb_scroll_stop")
public func mb_scroll_stop() {
    ScrollTapController.shared.stop()
}

// MARK: - 2. Zero-Footprint Apple Vision Native Offline OCR

@_cdecl("mb_ocr_png_bytes")
public func mb_ocr_png_bytes(_ data: UnsafePointer<UInt8>?, _ len: Int) -> UnsafeMutablePointer<CChar>? {
    guard let data = data, len > 0 else { return nil }
    let imgData = Data(bytes: data, count: len)
    guard let cgSrc = CGImageSourceCreateWithData(imgData as CFData, nil),
          let cgImage = CGImageSourceCreateImageAtIndex(cgSrc, 0, nil)
    else {
        return nil
    }

    var recognizedLines: [String] = []
    let request = VNRecognizeTextRequest { req, _ in
        guard let obs = req.results as? [VNRecognizedTextObservation] else { return }
        for item in obs {
            if let top = item.topCandidates(1).first {
                recognizedLines.append(top.string)
            }
        }
    }
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]

    let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
    do {
        try handler.perform([request])
        return makeCString(recognizedLines.joined(separator: "\n"))
    } catch {
        return nil
    }
}

// MARK: - 3. Display Enumeration (With Retina Scale & 60/120/240Hz Refresh Rate) & Screen Capture

@_cdecl("mb_list_displays_json")
public func mb_list_displays_json() -> UnsafeMutablePointer<CChar>? {
    let payload: [[String: Any]] = runOnMainSync {
        var items: [[String: Any]] = []
        let mainId = CGMainDisplayID()

        for (idx, screen) in NSScreen.screens.enumerated() {
            let num = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
            let displayId = num?.uint32Value ?? UInt32(idx)
            let scale = Double(screen.backingScaleFactor)
            // Use Quartz CGDisplayBounds (top-left Y-down) scaled by backingScaleFactor so coordinates
            // match capture.rs / recorder.rs / Tauri LogicalPosition on Retina and multi-display setups.
            let bounds = CGDisplayBounds(displayId)
            let originX = Int(round(bounds.origin.x * scale))
            let originY = Int(round(bounds.origin.y * scale))
            let widthPx = Int(round(bounds.width * scale))
            let heightPx = Int(round(bounds.height * scale))
            let hz = max(60, screen.maximumFramesPerSecond)
            let isPrimary = (displayId == mainId) || (idx == 0)

            items.append([
                "id": String(displayId),
                "name": screen.localizedName,
                "x": originX,
                "y": originY,
                "width": widthPx,
                "height": heightPx,
                "scaleFactor": scale,
                "refreshRateHz": hz,
                "isPrimary": isPrimary,
            ])
        }
        return items
    }

    guard let jsonData = try? JSONSerialization.data(withJSONObject: payload),
          let jsonStr = String(data: jsonData, encoding: .utf8)
    else {
        return makeCString("[]")
    }
    return makeCString(jsonStr)
}

@available(macOS 12.3, *)
private final class SingleFrameCaptureOutput: NSObject, SCStreamOutput {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<CGImage?, Never>?
    private let ciContext = CIContext(options: nil)

    init(continuation: CheckedContinuation<CGImage?, Never>) {
        self.continuation = continuation
    }

    func finish(_ image: CGImage?) {
        lock.lock()
        let cont = continuation
        continuation = nil
        lock.unlock()
        cont?.resume(returning: image)
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, CMSampleBufferDataIsReady(sampleBuffer) else { return }
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let ciImage = CIImage(cvImageBuffer: pixelBuffer)
        let cgImage = ciContext.createCGImage(ciImage, from: ciImage.extent)
        finish(cgImage)
    }
}

private func displayIdAtCursor() -> CGDirectDisplayID {
    if let loc = CGEvent(source: nil)?.location {
        var displayId: CGDirectDisplayID = 0
        var count: UInt32 = 0
        if CGGetDisplaysWithPoint(loc, 1, &displayId, &count) == .success && count > 0 {
            return displayId
        }
    }
    return CGMainDisplayID()
}

@_cdecl("mb_capture_screen_png")
public func mb_capture_screen_png(
    _ displayIdC: UnsafePointer<CChar>?,
    _ outPathC: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>? {
    guard let outPathC = outPathC else { return nil }
    let outPath = String(cString: outPathC)
    let requestedDisplayId: CGDirectDisplayID? = displayIdC.flatMap {
        let s = String(cString: $0)
        return s.isEmpty ? nil : UInt32(s)
    }

    guard #available(macOS 12.3, *) else {
        return nil
    }

    let sem = DispatchSemaphore(value: 0)
    let resultBox = SendableBox<(CGImage, CGDirectDisplayID)?>(nil)

    Task.detached {
        defer { sem.signal() }
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            let targetId = requestedDisplayId ?? displayIdAtCursor()
            guard let display = content.displays.first(where: { $0.displayID == targetId }) ?? content.displays.first else {
                return
            }

            let scale = displayScaleFactor(display.displayID)
            let pixelW = max(2, Int(round(Double(display.width) * scale)))
            let pixelH = max(2, Int(round(Double(display.height) * scale)))

            let filter = SCContentFilter(display: display, excludingWindows: [])
            let cfg = SCStreamConfiguration()
            cfg.width = pixelW
            cfg.height = pixelH
            cfg.scalesToFit = false
            cfg.showsCursor = false

            if #available(macOS 14.0, *) {
                let cgImage = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg)
                resultBox.value = (cgImage, display.displayID)
            } else {
                // macOS 12.3–13.x fallback via single-frame SCStream (avoids CGDisplayCreateImage removed in macOS 15 SDK)
                cfg.pixelFormat = kCVPixelFormatType_32BGRA
                cfg.minimumFrameInterval = CMTime(value: 1, timescale: 30)
                cfg.queueDepth = 2

                let captureQueue = DispatchQueue(label: "com.mortisbox.mac.oneshot")
                let scStream = SCStream(filter: filter, configuration: cfg, delegate: nil)
                let holder = SendableBox<SingleFrameCaptureOutput?>(nil)
                let cgImage: CGImage? = await withCheckedContinuation { continuation in
                    let handler = SingleFrameCaptureOutput(continuation: continuation)
                    holder.value = handler
                    do {
                        try scStream.addStreamOutput(handler, type: .screen, sampleHandlerQueue: captureQueue)
                        Task.detached {
                            do {
                                try await scStream.startCapture()
                                try? await Task.sleep(nanoseconds: 3_000_000_000)
                                handler.finish(nil)
                            } catch {
                                handler.finish(nil)
                            }
                        }
                    } catch {
                        handler.finish(nil)
                    }
                }
                _ = holder.value
                try? await scStream.stopCapture()
                if let cgImage = cgImage {
                    resultBox.value = (cgImage, display.displayID)
                }
            }
        } catch {
            resultBox.value = nil
        }
    }

    _ = sem.wait(timeout: .now() + 5.0)
    guard let (cgImage, capturedDisplayId) = resultBox.value else {
        return nil
    }

    let bitmap = NSBitmapImageRep(cgImage: cgImage)
    guard let pngData = bitmap.representation(using: .png, properties: [:]) else {
        return nil
    }
    do {
        try pngData.write(to: URL(fileURLWithPath: outPath))
    } catch {
        return nil
    }

    // Quartz CGDisplayBounds (top-left Y-down) scaled by backingScaleFactor — thread-safe and Retina-accurate
    let scale = displayScaleFactor(capturedDisplayId)
    let bounds = CGDisplayBounds(capturedDisplayId)
    let originX = Int(round(bounds.origin.x * scale))
    let originY = Int(round(bounds.origin.y * scale))

    let meta: [String: Any] = [
        "width": cgImage.width,
        "height": cgImage.height,
        "scale_factor": scale,
        "display_x": originX,
        "display_y": originY,
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: meta),
          let str = String(data: data, encoding: .utf8)
    else {
        return nil
    }
    return makeCString(str)
}

@_cdecl("mb_list_capture_windows_json")
public func mb_list_capture_windows_json(
    _ displayX: Int32,
    _ displayY: Int32,
    _ displayW: UInt32,
    _ displayH: UInt32,
    _ scaleFactor: Double
) -> UnsafeMutablePointer<CChar>? {
    let scale = max(1.0, scaleFactor)
    let dispLeft = Int(displayX)
    let dispTop = Int(displayY)
    let dispRight = dispLeft + Int(displayW)
    let dispBottom = dispTop + Int(displayH)

    var items: [[String: Any]] = []
    if let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] {
        for info in list {
            let alpha = (info[kCGWindowAlpha as String] as? Double) ?? 1.0
            if alpha <= 0.01 { continue }

            let layer = (info[kCGWindowLayer as String] as? Int) ?? 0
            // Include normal app windows (0) and dock/menu overlays up to 25, skip screen saver / cursor / high overlays
            if layer < 0 || layer > 25 { continue }

            let name = (info[kCGWindowName as String] as? String) ?? ""
            let owner = (info[kCGWindowOwnerName as String] as? String) ?? ""
            if name == "MortisBox Capture" || name == "MortisBox Region Frame" { continue }
            if owner == "Window Server" { continue }

            guard let boundsDict = info[kCGWindowBounds as String] as? [String: Any],
                  let bx = boundsDict["X"] as? Double,
                  let by = boundsDict["Y"] as? Double,
                  let bw = boundsDict["Width"] as? Double,
                  let bh = boundsDict["Height"] as? Double
            else { continue }

            let pxLeft = max(dispLeft, Int(round(bx * scale)))
            let pxTop = max(dispTop, Int(round(by * scale)))
            let pxRight = min(dispRight, Int(round((bx + bw) * scale)))
            let pxBottom = min(dispBottom, Int(round((by + bh) * scale)))
            let w = pxRight - pxLeft
            let h = pxBottom - pxTop
            if w < 24 || h < 24 { continue }

            let relX = pxLeft - dispLeft
            let relY = pxTop - dispTop
            let title = name.isEmpty ? owner : name

            items.append([
                "x": relX,
                "y": relY,
                "width": w,
                "height": h,
                "title": title,
            ])
        }
    }

    // Full-display fallback at lowest Z-order
    items.append([
        "x": 0,
        "y": 0,
        "width": Int(displayW),
        "height": Int(displayH),
        "title": "",
    ])

    var payload: [String: Any] = ["windows": items]
    if let ev = CGEvent(source: nil) {
        let loc = ev.location
        let cx = Int(round(loc.x * scale))
        let cy = Int(round(loc.y * scale))
        if cx >= dispLeft && cx < dispRight && cy >= dispTop && cy < dispBottom {
            payload["cursorX"] = cx - dispLeft
            payload["cursorY"] = cy - dispTop
        }
    }

    guard let data = try? JSONSerialization.data(withJSONObject: payload),
          let str = String(data: data, encoding: .utf8)
    else {
        return nil
    }
    return makeCString(str)
}

// MARK: - 4. High-FPS Screen & System/Mic Audio Recorder (ScreenCaptureKit + VideoToolbox + AVAudioEngine)

@available(macOS 12.3, *)
private final class MacNativeRecorder: NSObject, SCStreamOutput {
    static let shared = MacNativeRecorder()

    private var stream: SCStream?
    private var writer: AVAssetWriter?
    private var videoInput: AVAssetWriterInput?
    private var audioInput: AVAssetWriterInput?
    private var micAudioInput: AVAssetWriterInput?
    private var micEngine: AVAudioEngine?

    private let writerQueue = DispatchQueue(label: "com.mortisbox.mac.writer")
    private var sessionStarted = false
    private var isPaused = false
    private var startedAt = Date()
    private var pauseStartedAt: Date?
    private var totalPausedSec: TimeInterval = 0
    private var lastSamplePts: CMTime = .invalid
    private var lastVideoAppendedPts: CMTime = .invalid
    private var lastAudioAppendedPts: CMTime = .invalid
    private var lastMicAppendedPts: CMTime = .invalid
    private var pauseStartedPts: CMTime = .invalid
    private var totalPausedTime: CMTime = .zero
    private var needsPauseOffsetUpdate = false
    private var currentRms: Float = 0.0
    private var isAudioOnly = false

    private func cleanupAfterFailedStart(outUrl: URL?) {
        if let engine = micEngine {
            engine.inputNode.removeTap(onBus: 0)
            engine.stop()
            self.micEngine = nil
        }
        if let scStream = stream {
            let sem = DispatchSemaphore(value: 0)
            Task.detached {
                try? await scStream.stopCapture()
                sem.signal()
            }
            _ = sem.wait(timeout: .now() + 2.0)
            self.stream = nil
        }
        writerQueue.sync {
            self.writer?.cancelWriting()
            self.writer = nil
            self.videoInput = nil
            self.audioInput = nil
            self.micAudioInput = nil
            self.sessionStarted = false
            self.isPaused = false
            self.pauseStartedAt = nil
            self.totalPausedSec = 0
            self.lastSamplePts = .invalid
            self.lastVideoAppendedPts = .invalid
            self.lastAudioAppendedPts = .invalid
            self.lastMicAppendedPts = .invalid
            self.pauseStartedPts = .invalid
            self.totalPausedTime = .zero
            self.needsPauseOffsetUpdate = false
            self.currentRms = 0.0
        }
        if let url = outUrl {
            try? FileManager.default.removeItem(at: url)
        }
    }

    func start(
        mode: String,
        displayIdStr: String,
        width: UInt32,
        height: UInt32,
        fps: UInt32,
        hasRegion: Bool,
        regionX: Int32,
        regionY: Int32,
        regionW: UInt32,
        regionH: UInt32,
        recordSystemAudio: Bool,
        recordMicAudio: Bool,
        outPath: String
    ) -> Bool {
        // Clear any stale handles/inputs left from an earlier aborted session
        cleanupAfterFailedStart(outUrl: nil)

        self.isAudioOnly = (mode == "audio")
        self.startedAt = Date()

        let outUrl = URL(fileURLWithPath: outPath)
        try? FileManager.default.removeItem(at: outUrl)

        let fileType: AVFileType = isAudioOnly ? .m4a : .mp4
        guard let assetWriter = try? AVAssetWriter(outputURL: outUrl, fileType: fileType) else {
            return false
        }

        if !isAudioOnly {
            let safeW = max(2, Int((width / 2) * 2))
            let safeH = max(2, Int((height / 2) * 2))
            let bitrate = max(2_000_000, safeW * safeH * Int(max(15, fps)) / 8)
            let videoSettings: [String: Any] = [
                AVVideoCodecKey: AVVideoCodecType.h264,
                AVVideoWidthKey: safeW,
                AVVideoHeightKey: safeH,
                AVVideoCompressionPropertiesKey: [
                    AVVideoAverageBitRateKey: bitrate,
                    AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
                    AVVideoExpectedSourceFrameRateKey: Int(max(15, fps)),
                ],
            ]
            let vIn = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
            vIn.expectsMediaDataInRealTime = true
            if assetWriter.canAdd(vIn) {
                assetWriter.add(vIn)
                self.videoInput = vIn
            }
        }

        if recordSystemAudio {
            let audioSettings: [String: Any] = [
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 48000,
                AVNumberOfChannelsKey: 2,
                AVEncoderBitRateKey: 160_000,
            ]
            let aIn = AVAssetWriterInput(mediaType: .audio, outputSettings: audioSettings)
            aIn.expectsMediaDataInRealTime = true
            if assetWriter.canAdd(aIn) {
                assetWriter.add(aIn)
                self.audioInput = aIn
            }
        }

        let wantMic = recordMicAudio || (isAudioOnly && !recordSystemAudio)
        if wantMic {
            let micSettings: [String: Any] = [
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 48000,
                AVNumberOfChannelsKey: 1,
                AVEncoderBitRateKey: 128_000,
            ]
            let mIn = AVAssetWriterInput(mediaType: .audio, outputSettings: micSettings)
            mIn.expectsMediaDataInRealTime = true
            if assetWriter.canAdd(mIn) {
                assetWriter.add(mIn)
                self.micAudioInput = mIn
            }
        }

        guard assetWriter.startWriting() else {
            cleanupAfterFailedStart(outUrl: outUrl)
            return false
        }
        self.writer = assetWriter

        // Start ScreenCaptureKit stream BEFORE microphone capture so failure never leaks a running AVAudioEngine
        if !isAudioOnly || recordSystemAudio {
            let sem = DispatchSemaphore(value: 0)
            let okBox = SendableBox<Bool>(false)
            Task.detached {
                defer { sem.signal() }
                do {
                    let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                    let targetId = UInt32(displayIdStr) ?? CGMainDisplayID()
                    guard let display = content.displays.first(where: { $0.displayID == targetId }) ?? content.displays.first else {
                        return
                    }

                    let filter = SCContentFilter(display: display, excludingWindows: [])
                    let cfg = SCStreamConfiguration()
                    cfg.width = self.isAudioOnly ? 2 : max(2, Int((width / 2) * 2))
                    cfg.height = self.isAudioOnly ? 2 : max(2, Int((height / 2) * 2))
                    if !self.isAudioOnly && hasRegion && regionW > 4 && regionH > 4 {
                        cfg.sourceRect = CGRect(
                            x: CGFloat(max(0, regionX)),
                            y: CGFloat(max(0, regionY)),
                            width: CGFloat(regionW),
                            height: CGFloat(regionH)
                        )
                    }
                    cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(max(10, fps)))
                    cfg.showsCursor = true
                    cfg.queueDepth = 6
                    if #available(macOS 13.0, *) {
                        cfg.capturesAudio = recordSystemAudio
                        cfg.sampleRate = 48000
                        cfg.channelCount = 2
                    }

                    let scStream = SCStream(filter: filter, configuration: cfg, delegate: nil)
                    if !self.isAudioOnly {
                        try scStream.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.writerQueue)
                    }
                    if #available(macOS 13.0, *), recordSystemAudio {
                        try scStream.addStreamOutput(self, type: .audio, sampleHandlerQueue: self.writerQueue)
                    }
                    try await scStream.startCapture()
                    self.stream = scStream
                    okBox.value = true
                } catch {
                    okBox.value = false
                }
            }
            _ = sem.wait(timeout: .now() + 5.0)
            if !okBox.value {
                cleanupAfterFailedStart(outUrl: outUrl)
                return false
            }
        }

        // Start microphone engine after ScreenCaptureKit succeeds (or as sole input in audio-only mic mode)
        if wantMic {
            let micStarted = startMicrophoneCapture()
            if !micStarted && isAudioOnly && !recordSystemAudio {
                cleanupAfterFailedStart(outUrl: outUrl)
                return false
            }
        }

        return true
    }

    @discardableResult
    private func startMicrophoneCapture() -> Bool {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let fmt = input.outputFormat(forBus: 0)
        // Guard against headless Macs (e.g. Mac mini / Mac Studio without mic) where installTap throws NSException
        guard fmt.channelCount > 0, fmt.sampleRate > 0 else {
            return false
        }
        input.installTap(onBus: 0, bufferSize: 1024, format: fmt) { [weak self] buffer, when in
            guard let self = self, !self.isPaused else { return }
            if let ch = buffer.floatChannelData?[0] {
                let n = Int(buffer.frameLength)
                var sum: Float = 0
                for i in 0..<n {
                    sum += ch[i] * ch[i]
                }
                let rms = n > 0 ? min(1.0, sqrt(sum / Float(n))) : 0
                self.currentRms = max(self.currentRms * 0.5, rms)
            }
            if let sampleBuf = self.pcmBufferToSampleBuffer(buffer: buffer, time: when) {
                self.writerQueue.async {
                    guard let adjusted = self.prepareAdjustedSampleOnWriterQueue(sampleBuf) else { return }
                    self.appendIfMonotonic(adjusted, to: self.micAudioInput, lastPts: &self.lastMicAppendedPts)
                }
            }
        }
        do {
            try engine.start()
            self.micEngine = engine
            return true
        } catch {
            input.removeTap(onBus: 0)
            return false
        }
    }

    private func shiftSampleBuffer(_ sampleBuffer: CMSampleBuffer, by offset: CMTime) -> CMSampleBuffer? {
        guard offset.isValid, CMTimeCompare(offset, .zero) > 0 else {
            return sampleBuffer
        }
        var count: CMItemCount = 0
        guard CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: 0,
            arrayToFill: nil,
            entriesNeededOut: &count
        ) == noErr, count > 0 else {
            return sampleBuffer
        }
        var timings = Array(
            repeating: CMSampleTimingInfo(
                duration: .invalid,
                presentationTimeStamp: .invalid,
                decodeTimeStamp: .invalid
            ),
            count: count
        )
        guard CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: count,
            arrayToFill: &timings,
            entriesNeededOut: &count
        ) == noErr else {
            return sampleBuffer
        }
        for i in 0..<timings.count {
            if timings[i].presentationTimeStamp.isValid {
                timings[i].presentationTimeStamp = CMTimeSubtract(timings[i].presentationTimeStamp, offset)
            }
            if timings[i].decodeTimeStamp.isValid {
                timings[i].decodeTimeStamp = CMTimeSubtract(timings[i].decodeTimeStamp, offset)
            }
        }
        var shifted: CMSampleBuffer?
        let status = CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault,
            sampleBuffer: sampleBuffer,
            sampleTimingEntryCount: timings.count,
            sampleTimingArray: &timings,
            sampleBufferOut: &shifted
        )
        return status == noErr ? shifted : sampleBuffer
    }

    private func prepareAdjustedSampleOnWriterQueue(_ sampleBuffer: CMSampleBuffer) -> CMSampleBuffer? {
        guard !isPaused, CMSampleBufferDataIsReady(sampleBuffer), let writer = self.writer else {
            return nil
        }
        let rawPts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        if needsPauseOffsetUpdate {
            if pauseStartedPts.isValid && rawPts.isValid {
                // Leave a 1ms step so resumed frames never duplicate pre-pause PTS
                let minStep = CMTime(value: 1, timescale: 1000)
                let gap = CMTimeSubtract(CMTimeSubtract(rawPts, pauseStartedPts), minStep)
                if gap.isValid && CMTimeCompare(gap, .zero) > 0 {
                    totalPausedTime = CMTimeAdd(totalPausedTime, gap)
                }
            }
            pauseStartedPts = .invalid
            needsPauseOffsetUpdate = false
        }
        if rawPts.isValid {
            lastSamplePts = rawPts
        }
        guard let adjusted = shiftSampleBuffer(sampleBuffer, by: totalPausedTime) else {
            return nil
        }
        let adjPts = CMSampleBufferGetPresentationTimeStamp(adjusted)
        if !sessionStarted {
            writer.startSession(atSourceTime: adjPts)
            sessionStarted = true
        }
        return adjusted
    }

    private func pcmBufferToSampleBuffer(buffer: AVAudioPCMBuffer, time: AVAudioTime) -> CMSampleBuffer? {
        let asbd = buffer.format.streamDescription
        var formatDesc: CMAudioFormatDescription?
        guard CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: asbd,
            layoutSize: 0,
            layout: nil,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &formatDesc
        ) == noErr, let desc = formatDesc else {
            return nil
        }

        // Convert Mach host time units via CoreMedia host clock so Apple Silicon (24MHz ticks)
        // and Intel (1ns ticks) align identically with ScreenCaptureKit CMSampleBuffer timestamps.
        let hostTimePts: CMTime = time.isHostTimeValid
            ? CMClockMakeHostTimeFromSystemUnits(time.hostTime)
            : CMClockGetTime(CMClockGetHostTimeClock())
        let pts = CMTimeConvertScale(
            hostTimePts,
            timescale: CMTimeScale(buffer.format.sampleRate),
            method: .default
        )
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: CMTimeScale(buffer.format.sampleRate)),
            presentationTimeStamp: pts,
            decodeTimeStamp: .invalid
        )

        var sampleBuffer: CMSampleBuffer?
        let numFrames = CMItemCount(buffer.frameLength)
        guard CMSampleBufferCreate(
            allocator: kCFAllocatorDefault,
            dataBuffer: nil,
            dataReady: false,
            makeDataReadyCallback: nil,
            refcon: nil,
            formatDescription: desc,
            sampleCount: numFrames,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 0,
            sampleSizeArray: nil,
            sampleBufferOut: &sampleBuffer
        ) == noErr, let sb = sampleBuffer else {
            return nil
        }

        guard CMSampleBufferSetDataBufferFromAudioBufferList(
            sb,
            blockBufferAllocator: kCFAllocatorDefault,
            blockBufferMemoryAllocator: kCFAllocatorDefault,
            flags: 0,
            bufferList: buffer.audioBufferList
        ) == noErr else {
            return nil
        }
        return sb
    }

    private func appendIfMonotonic(
        _ sampleBuffer: CMSampleBuffer,
        to input: AVAssetWriterInput?,
        lastPts: inout CMTime
    ) {
        guard let input = input, input.isReadyForMoreMediaData else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        guard pts.isValid else { return }
        // AVAssetWriterInput requires strictly increasing PTS per track; drop overlapping boundary samples
        if lastPts.isValid && CMTimeCompare(pts, lastPts) <= 0 {
            return
        }
        if input.append(sampleBuffer) {
            lastPts = pts
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let adjusted = prepareAdjustedSampleOnWriterQueue(sampleBuffer) else {
            return
        }

        switch type {
        case .screen:
            appendIfMonotonic(adjusted, to: videoInput, lastPts: &lastVideoAppendedPts)
        case .audio:
            updateRmsFromSampleBuffer(adjusted)
            appendIfMonotonic(adjusted, to: audioInput, lastPts: &lastAudioAppendedPts)
        @unknown default:
            break
        }
    }

    private func updateRmsFromSampleBuffer(_ sb: CMSampleBuffer) {
        guard let block = CMSampleBufferGetDataBuffer(sb) else { return }
        var len = 0
        var ptr: UnsafeMutablePointer<Int8>?
        if CMBlockBufferGetDataPointer(block, atOffset: 0, lengthAtOffsetOut: nil, totalLengthOut: &len, dataPointerOut: &ptr) == noErr,
           let rawPtr = ptr, len >= 4 {
            let count = len / MemoryLayout<Float>.size
            let fPtr = UnsafeRawPointer(rawPtr).bindMemory(to: Float.self, capacity: count)
            var sum: Float = 0
            for i in stride(from: 0, to: count, by: 4) {
                let v = fPtr[i]
                sum += v * v
            }
            let samples = max(1, count / 4)
            currentRms = min(1.0, sqrt(sum / Float(samples)))
        }
    }

    func pause() {
        writerQueue.sync {
            guard !isPaused else { return }
            isPaused = true
            currentRms = 0
            pauseStartedAt = Date()
            pauseStartedPts = lastSamplePts.isValid
                ? lastSamplePts
                : CMClockGetTime(CMClockGetHostTimeClock())
        }
    }

    func resume() {
        writerQueue.sync {
            guard isPaused else { return }
            if let pa = pauseStartedAt {
                totalPausedSec += Date().timeIntervalSince(pa)
                pauseStartedAt = nil
            }
            needsPauseOffsetUpdate = true
            isPaused = false
        }
    }

    func rms() -> Float {
        return currentRms
    }

    func stop() -> UInt64 {
        let sem = DispatchSemaphore(value: 0)
        if let scStream = stream {
            Task.detached {
                try? await scStream.stopCapture()
                sem.signal()
            }
            _ = sem.wait(timeout: .now() + 3.0)
            self.stream = nil
        }

        if let engine = micEngine {
            engine.inputNode.removeTap(onBus: 0)
            engine.stop()
            self.micEngine = nil
        }

        let finishSem = DispatchSemaphore(value: 0)
        let activeDurationBox = SendableBox<UInt64>(0)
        writerQueue.async {
            if let pa = self.pauseStartedAt {
                self.totalPausedSec += Date().timeIntervalSince(pa)
                self.pauseStartedAt = nil
            }
            let activeSec = max(0, Date().timeIntervalSince(self.startedAt) - self.totalPausedSec)
            activeDurationBox.value = UInt64(activeSec * 1000.0)

            self.videoInput?.markAsFinished()
            self.audioInput?.markAsFinished()
            self.micAudioInput?.markAsFinished()
            if let w = self.writer, w.status == .writing {
                w.finishWriting {
                    finishSem.signal()
                }
            } else {
                finishSem.signal()
            }
        }
        _ = finishSem.wait(timeout: .now() + 5.0)
        self.writer = nil
        self.videoInput = nil
        self.audioInput = nil
        self.micAudioInput = nil

        return activeDurationBox.value
    }
}

@_cdecl("mb_recorder_start")
public func mb_recorder_start(
    _ modeC: UnsafePointer<CChar>?,
    _ displayIdC: UnsafePointer<CChar>?,
    _ width: UInt32,
    _ height: UInt32,
    _ fps: UInt32,
    _ hasRegion: Bool,
    _ regionX: Int32,
    _ regionY: Int32,
    _ regionW: UInt32,
    _ regionH: UInt32,
    _ recordSystemAudio: Bool,
    _ recordMicAudio: Bool,
    _ outPathC: UnsafePointer<CChar>?
) -> Bool {
    guard let modeC = modeC, let displayIdC = displayIdC, let outPathC = outPathC else {
        return false
    }
    if #available(macOS 12.3, *) {
        return MacNativeRecorder.shared.start(
            mode: String(cString: modeC),
            displayIdStr: String(cString: displayIdC),
            width: width,
            height: height,
            fps: fps,
            hasRegion: hasRegion,
            regionX: regionX,
            regionY: regionY,
            regionW: regionW,
            regionH: regionH,
            recordSystemAudio: recordSystemAudio,
            recordMicAudio: recordMicAudio,
            outPath: String(cString: outPathC)
        )
    }
    return false
}

@_cdecl("mb_recorder_pause")
public func mb_recorder_pause() {
    if #available(macOS 12.3, *) {
        MacNativeRecorder.shared.pause()
    }
}

@_cdecl("mb_recorder_resume")
public func mb_recorder_resume() {
    if #available(macOS 12.3, *) {
        MacNativeRecorder.shared.resume()
    }
}

@_cdecl("mb_recorder_rms")
public func mb_recorder_rms() -> Float {
    if #available(macOS 12.3, *) {
        return MacNativeRecorder.shared.rms()
    }
    return 0
}

@_cdecl("mb_recorder_stop")
public func mb_recorder_stop() -> UnsafeMutablePointer<CChar>? {
    if #available(macOS 12.3, *) {
        let dur = MacNativeRecorder.shared.stop()
        return makeCString("{\"duration_ms\":\(dur)}")
    }
    return makeCString("{\"duration_ms\":0}")
}

// MARK: - 5. Pasteboard, Frontmost App, Window Capture Exclusion & Permissions

@_cdecl("mb_frontmost_app_name")
public func mb_frontmost_app_name() -> UnsafeMutablePointer<CChar>? {
    guard let name = NSWorkspace.shared.frontmostApplication?.localizedName else {
        return nil
    }
    return makeCString(name)
}

@_cdecl("mb_pasteboard_change_count")
public func mb_pasteboard_change_count() -> Int64 {
    return Int64(NSPasteboard.general.changeCount)
}

@_cdecl("mb_exclude_nswindow")
public func mb_exclude_nswindow(_ ptr: UnsafeMutableRawPointer?) {
    guard let ptr = ptr else { return }
    if Thread.isMainThread {
        let win = Unmanaged<NSWindow>.fromOpaque(ptr).takeUnretainedValue()
        win.sharingType = .none
        return
    }
    // Retain synchronously while caller guarantees `ptr` is valid, then consume on the main queue
    let retained = Unmanaged<NSWindow>.fromOpaque(ptr).retain()
    DispatchQueue.main.async {
        let win = retained.takeRetainedValue()
        win.sharingType = .none
    }
}

@_cdecl("mb_check_permissions_json")
public func mb_check_permissions_json() -> UnsafeMutablePointer<CChar>? {
    let screenGranted = CGPreflightScreenCaptureAccess()
    let accessGranted = AXIsProcessTrusted()
    let micGranted = AVCaptureDevice.authorizationStatus(for: .audio) == .authorized

    let payload: [String: Any] = [
        "platform": "macos",
        "items": [
            [
                "key": "screen_recording",
                "label": "Screen & System Audio Recording",
                "granted": screenGranted,
                "requiredFor": "Region screenshots, native OCR, high-FPS screen recording, and system audio capture",
                "hint": "Enable MortisBox in System Settings → Privacy & Security → Screen & System Audio Recording",
            ],
            [
                "key": "accessibility",
                "label": "Accessibility Permission",
                "granted": accessGranted,
                "requiredFor": "External mouse wheel reversal and global shortcuts",
                "hint": "Enable MortisBox in System Settings → Privacy & Security → Accessibility",
            ],
            [
                "key": "microphone",
                "label": "Microphone Access",
                "granted": micGranted,
                "requiredFor": "Voice recording and screen recording narration",
                "hint": "Allow MortisBox in System Settings → Privacy & Security → Microphone",
            ],
        ],
    ]

    guard let data = try? JSONSerialization.data(withJSONObject: payload),
          let str = String(data: data, encoding: .utf8)
    else {
        return nil
    }
    return makeCString(str)
}

@_cdecl("mb_open_permission_pane")
public func mb_open_permission_pane(_ keyC: UnsafePointer<CChar>?) -> Bool {
    guard let keyC = keyC else { return false }
    let key = String(cString: keyC)
    let urlStr: String
    switch key {
    case "screen_recording":
        CGRequestScreenCaptureAccess()
        urlStr = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    case "accessibility":
        urlStr = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    case "microphone":
        AVCaptureDevice.requestAccess(for: .audio) { _ in }
        urlStr = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
    default:
        urlStr = "x-apple.systempreferences:com.apple.preference.security"
    }
    guard let url = URL(string: urlStr) else { return false }
    return NSWorkspace.shared.open(url)
}

// MARK: - System Wake & Clock Change Observer

private final class SystemWakeObserver {
    static let shared = SystemWakeObserver()
    private var started = false
    private var tokens: [NSObjectProtocol] = []

    func start(_ callback: @escaping @convention(c) () -> Void) {
        if started { return }
        started = true
        let wakeToken = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: nil
        ) { _ in
            callback()
        }
        let clockToken = NotificationCenter.default.addObserver(
            forName: NSNotification.Name.NSSystemClockDidChange,
            object: nil,
            queue: nil
        ) { _ in
            callback()
        }
        tokens = [wakeToken, clockToken]
    }
}

@_cdecl("mb_start_system_wake_observer")
public func mb_start_system_wake_observer(_ cb: (@convention(c) () -> Void)?) {
    guard let cb = cb else { return }
    SystemWakeObserver.shared.start(cb)
}

// MARK: - Scrolling screenshot (one region stream, latest frame only)

@available(macOS 12.3, *)
private final class ScrollCapture: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private let lock = NSCondition()
    private var latest: CVPixelBuffer?
    private var unread = false
    private var failed = false
    private var source: SCStream?
    private let width: Int
    private let height: Int

    init(width: Int, height: Int) {
        self.width = width
        self.height = height
    }

    func start(_ dx: Int32, _ dy: Int32, _ x: Int32, _ y: Int32) async throws {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { d in
            let origin = CGDisplayBounds(d.displayID).origin
            let scale = displayScaleFactor(d.displayID)
            return Int32(round(origin.x * scale)) == dx && Int32(round(origin.y * scale)) == dy
        }) else { throw CocoaError(.fileNoSuchFile) }
        let scale = displayScaleFactor(display.displayID)
        let excluded = content.windows.filter {
            $0.owningApplication?.processID == ProcessInfo.processInfo.processIdentifier &&
                ($0.title == "MortisBox Scroll Capture" || $0.title == "MortisBox Recording Region")
        }
        let filter = SCContentFilter(display: display, excludingWindows: excluded)
        let cfg = SCStreamConfiguration()
        cfg.width = width
        cfg.height = height
        cfg.sourceRect = CGRect(x: Double(x) / scale, y: Double(y) / scale,
                                width: Double(width) / scale, height: Double(height) / scale)
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: 240)
        cfg.pixelFormat = kCVPixelFormatType_32BGRA
        cfg.showsCursor = false
        cfg.queueDepth = 3
        let stream = SCStream(filter: filter, configuration: cfg, delegate: self)
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "com.mortisbox.scroll"))
        try await stream.startCapture()
        source = stream
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, CMSampleBufferDataIsReady(sample),
              let buffer = CMSampleBufferGetImageBuffer(sample) else { return }
        lock.lock()
        latest = buffer
        unread = true
        lock.signal()
        lock.unlock()
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        lock.lock()
        failed = true
        lock.signal()
        lock.unlock()
    }

    func waitForFrame() -> Int32 {
        lock.lock()
        if latest == nil && !failed { _ = lock.wait(until: Date().addingTimeInterval(2)) }
        let result: Int32
        if failed {
            result = -1
        } else if unread {
            result = 1
        } else {
            result = 0
        }
        lock.unlock()
        return result
    }

    func read(_ rgb: UnsafeMutablePointer<UInt8>, _ count: Int) -> Int32 {
        lock.lock()
        if latest == nil && !failed { _ = lock.wait(until: Date().addingTimeInterval(2)) }
        if latest == nil && !failed {
            lock.unlock()
            return 0
        }
        // Return 0 when the screen has not produced a new frame since our last read.
        if !failed && !unread && latest != nil {
            lock.unlock()
            return 0
        }
        unread = false
        let frame = failed ? nil : latest
        lock.unlock()
        guard let frame = frame, count == width * height * 3,
              CVPixelBufferGetWidth(frame) == width, CVPixelBufferGetHeight(frame) == height,
              CVPixelBufferGetPixelFormatType(frame) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(frame, .readOnly) == kCVReturnSuccess else { return -1 }
        defer { CVPixelBufferUnlockBaseAddress(frame, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(frame)?.assumingMemoryBound(to: UInt8.self) else { return -1 }
        let stride = CVPixelBufferGetBytesPerRow(frame)
        for y in 0..<height {
            let src = base.advanced(by: y * stride)
            let dst = rgb.advanced(by: y * width * 3)
            for x in 0..<width {
                dst[x*3] = src[x*4+2]
                dst[x*3+1] = src[x*4+1]
                dst[x*3+2] = src[x*4]
            }
        }
        return 1
    }

    func stop() {
        source?.stopCapture(completionHandler: nil)
        source = nil
    }
}

@_cdecl("mb_scroll_capture_start")
public func mb_scroll_capture_start(_ dx: Int32, _ dy: Int32, _ x: Int32, _ y: Int32,
                                    _ w: UInt32, _ h: UInt32) -> UnsafeMutableRawPointer? {
    guard #available(macOS 12.3, *) else { return nil }
    let capture = ScrollCapture(width: Int(w), height: Int(h))
    let sem = DispatchSemaphore(value: 0)
    let started = SendableBox(false)
    let task = Task.detached {
        defer { sem.signal() }
        do {
            try await capture.start(dx, dy, x, y)
            try Task.checkCancellation()
            started.value = true
        } catch { capture.stop() }
    }
    guard sem.wait(timeout: .now() + 5) == .success else {
        task.cancel()
        return nil
    }
    return started.value ? Unmanaged.passRetained(capture).toOpaque() : nil
}

@_cdecl("mb_scroll_capture_read")
public func mb_scroll_capture_read(_ handle: UnsafeMutableRawPointer, _ rgb: UnsafeMutablePointer<UInt8>, _ count: Int) -> Int32 {
    guard #available(macOS 12.3, *) else { return -1 }
    return Unmanaged<ScrollCapture>.fromOpaque(handle).takeUnretainedValue().read(rgb, count)
}

@_cdecl("mb_scroll_capture_wait")
public func mb_scroll_capture_wait(_ handle: UnsafeMutableRawPointer) -> Int32 {
    guard #available(macOS 12.3, *) else { return -1 }
    return Unmanaged<ScrollCapture>.fromOpaque(handle).takeUnretainedValue().waitForFrame()
}

@_cdecl("mb_scroll_capture_stop")
public func mb_scroll_capture_stop(_ handle: UnsafeMutableRawPointer) {
    guard #available(macOS 12.3, *) else { return }
    Unmanaged<ScrollCapture>.fromOpaque(handle).takeRetainedValue().stop()
}
