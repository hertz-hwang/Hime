// Hime macOS voice input — CoreAudio microphone discovery, AVAudioEngine
// capture with pre-roll ring buffer & adaptive release tail, system output
// ducking/muting/media-pause, and synthesized feedback sound playback.

import AVFoundation
import AudioToolbox
import Cocoa
import CoreAudio

// MARK: - Input Device Discovery

struct VoiceAudioDevice: Identifiable, Equatable {
    let deviceID: AudioDeviceID
    let uid: String
    let name: String
    let isDefault: Bool
    let isBluetooth: Bool
    let isBuiltIn: Bool

    var id: String { uid }
}

enum VoiceAudioDevices {
    static func listInputs() -> [VoiceAudioDevice] {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size
        ) == noErr, size > 0 else { return [] }

        let count = Int(size) / MemoryLayout<AudioDeviceID>.size
        var ids = [AudioDeviceID](repeating: 0, count: count)
        guard AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &ids
        ) == noErr else { return [] }

        let defaultInput = defaultInputDeviceID()
        var result: [VoiceAudioDevice] = []
        for id in ids {
            guard hasInputChannels(id) else { continue }
            let name = deviceStringProperty(id, selector: kAudioObjectPropertyName) ?? "未命名麦克风"
            let uid = deviceStringProperty(id, selector: kAudioDevicePropertyDeviceUID) ?? "\(id)"
            let transport = deviceUInt32Property(id, selector: kAudioDevicePropertyTransportType)
            let isBT = transport == kAudioDeviceTransportTypeBluetooth
                || transport == kAudioDeviceTransportTypeBluetoothLE
            let isBuiltIn = transport == kAudioDeviceTransportTypeBuiltIn
            result.append(VoiceAudioDevice(
                deviceID: id,
                uid: uid,
                name: name,
                isDefault: id == defaultInput,
                isBluetooth: isBT,
                isBuiltIn: isBuiltIn
            ))
        }
        return result
    }

    static func defaultInputDeviceID() -> AudioDeviceID {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultInputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var id: AudioDeviceID = kAudioObjectUnknown
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        _ = AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &id
        )
        return id
    }

    static func defaultOutputDeviceID() -> AudioDeviceID {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var id: AudioDeviceID = kAudioObjectUnknown
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        _ = AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &id
        )
        return id
    }

    /// Resolve which input device to record from given user preference and
    /// `avoidBluetooth` (prefer Mac's built-in mic when system default is Bluetooth).
    static func resolvePreferredInput(preferredNameOrUID: String?, avoidBluetooth: Bool) -> VoiceAudioDevice? {
        let all = listInputs()
        if let pref = preferredNameOrUID, !pref.isEmpty {
            if let exact = all.first(where: { $0.uid == pref || $0.name == pref }) {
                return exact
            }
        }
        let sysDefault = all.first(where: { $0.isDefault })
        if avoidBluetooth, let sysDefault, sysDefault.isBluetooth {
            if let builtIn = all.first(where: { $0.isBuiltIn }) {
                return builtIn
            }
            if let nonBT = all.first(where: { !$0.isBluetooth }) {
                return nonBT
            }
        }
        return sysDefault ?? all.first
    }

    private static func hasInputChannels(_ id: AudioDeviceID) -> Bool {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyStreamConfiguration,
            mScope: kAudioDevicePropertyScopeInput,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(id, &address, 0, nil, &size) == noErr, size > 0 else {
            return false
        }
        let raw = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment)
        defer { raw.deallocate() }
        guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, raw) == noErr else {
            return false
        }
        let list = UnsafeMutableAudioBufferListPointer(raw.assumingMemoryBound(to: AudioBufferList.self))
        return list.reduce(0) { $0 + Int($1.mNumberChannels) } > 0
    }

    private static func deviceStringProperty(_ id: AudioDeviceID, selector: AudioObjectPropertySelector) -> String? {
        var address = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var cfStr: CFString = "" as CFString
        var size = UInt32(MemoryLayout<CFString>.size)
        let status = withUnsafeMutablePointer(to: &cfStr) { ptr in
            AudioObjectGetPropertyData(id, &address, 0, nil, &size, ptr)
        }
        return status == noErr ? (cfStr as String) : nil
    }

    private static func deviceUInt32Property(_ id: AudioDeviceID, selector: AudioObjectPropertySelector) -> UInt32 {
        var address = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        _ = AudioObjectGetPropertyData(id, &address, 0, nil, &size, &value)
        return value
    }
}

// MARK: - Recording Environment Controller (Mute / Duck / Pause Media)

final class VoiceAudioEnvironment {
    private var savedMute: UInt32?
    private var savedVolume: Float32?
    private var savedVolumeChannel: AudioObjectPropertyElement?
    private var pausedMedia = false
    private var activeDeviceID: AudioDeviceID = kAudioObjectUnknown

    func engage(behavior: VoiceRecordingAudioBehavior, duckFraction: Float) {
        restore()
        switch behavior {
        case .doNothing:
            return
        case .mute:
            let dev = VoiceAudioDevices.defaultOutputDeviceID()
            guard dev != kAudioObjectUnknown else { return }
            activeDeviceID = dev
            if let cur = getMute(dev), cur == 0 {
                savedMute = cur
                setMute(dev, muted: true)
            }
        case .duck:
            let dev = VoiceAudioDevices.defaultOutputDeviceID()
            guard dev != kAudioObjectUnknown else { return }
            activeDeviceID = dev
            if let (channel, vol) = getVolume(dev) {
                savedVolumeChannel = channel
                savedVolume = vol
                let lowered = max(0.0, min(1.0, vol * max(0.0, min(1.0, duckFraction))))
                setVolume(dev, channel: channel, volume: lowered)
            }
        case .pauseMedia:
            if isSystemAudioPlaying() {
                sendMediaPlayPauseKey()
                pausedMedia = true
            }
        }
    }

    func restore() {
        if activeDeviceID != kAudioObjectUnknown {
            if let mute = savedMute {
                setMute(activeDeviceID, muted: mute != 0)
            }
            if let vol = savedVolume, let ch = savedVolumeChannel {
                setVolume(activeDeviceID, channel: ch, volume: vol)
            }
        }
        if pausedMedia {
            sendMediaPlayPauseKey()
        }
        savedMute = nil
        savedVolume = nil
        savedVolumeChannel = nil
        pausedMedia = false
        activeDeviceID = kAudioObjectUnknown
    }

    private func getMute(_ id: AudioDeviceID) -> UInt32? {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyMute,
            mScope: kAudioDevicePropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain
        )
        guard AudioObjectHasProperty(id, &addr) else { return nil }
        var val: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &val) == noErr ? val : nil
    }

    private func setMute(_ id: AudioDeviceID, muted: Bool) {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyMute,
            mScope: kAudioDevicePropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain
        )
        var val: UInt32 = muted ? 1 : 0
        _ = AudioObjectSetPropertyData(id, &addr, 0, nil, UInt32(MemoryLayout<UInt32>.size), &val)
    }

    private func getVolume(_ id: AudioDeviceID) -> (AudioObjectPropertyElement, Float32)? {
        for ch in [kAudioObjectPropertyElementMain, 1, 2] {
            var addr = AudioObjectPropertyAddress(
                mSelector: kAudioDevicePropertyVolumeScalar,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: ch
            )
            if AudioObjectHasProperty(id, &addr) {
                var val: Float32 = 0
                var size = UInt32(MemoryLayout<Float32>.size)
                if AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &val) == noErr {
                    return (ch, val)
                }
            }
        }
        return nil
    }

    private func setVolume(_ id: AudioDeviceID, channel: AudioObjectPropertyElement, volume: Float32) {
        var val = volume
        if channel == kAudioObjectPropertyElementMain {
            var addr = AudioObjectPropertyAddress(
                mSelector: kAudioDevicePropertyVolumeScalar,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: channel
            )
            _ = AudioObjectSetPropertyData(id, &addr, 0, nil, UInt32(MemoryLayout<Float32>.size), &val)
        } else {
            for ch: AudioObjectPropertyElement in [1, 2] {
                var addr = AudioObjectPropertyAddress(
                    mSelector: kAudioDevicePropertyVolumeScalar,
                    mScope: kAudioDevicePropertyScopeOutput,
                    mElement: ch
                )
                if AudioObjectHasProperty(id, &addr) {
                    _ = AudioObjectSetPropertyData(id, &addr, 0, nil, UInt32(MemoryLayout<Float32>.size), &val)
                }
            }
        }
    }

    private func isSystemAudioPlaying() -> Bool {
        let dev = VoiceAudioDevices.defaultOutputDeviceID()
        guard dev != kAudioObjectUnknown else { return false }
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyDeviceIsRunningSomewhere,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var running: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(dev, &addr, 0, nil, &size, &running) == noErr && running != 0
    }

    private func sendMediaPlayPauseKey() {
        // NX_KEYTYPE_PLAY = 16
        func post(down: Bool) {
            let flags = NSEvent.ModifierFlags(rawValue: down ? 0xA00 : 0xB00)
            let data1 = (16 << 16) | ((down ? 0x0A : 0x0B) << 8)
            if let ev = NSEvent.otherEvent(
                with: .systemDefined,
                location: .zero,
                modifierFlags: flags,
                timestamp: 0,
                windowNumber: 0,
                context: nil,
                subtype: 8,
                data1: data1,
                data2: -1
            ) {
                ev.cgEvent?.post(tap: .cghidEventTap)
            }
        }
        post(down: true)
        post(down: false)
    }
}

// MARK: - Synthesized Feedback Sound Player

final class VoiceSoundPlayer {
    private var activePlayer: AVAudioPlayer?
    private let queue = DispatchQueue(label: "com.hime.voice.sound", qos: .userInteractive)

    func play(theme: VoiceSoundTheme, cue: String, volume: Float, enabled: Bool) {
        guard enabled, volume > 0.001 else { return }
        queue.async { [weak self] in
            guard let path = VoiceFFI.soundWavPath(theme: theme, cue: cue) else { return }
            let url = URL(fileURLWithPath: path)
            guard let player = try? AVAudioPlayer(contentsOf: url) else { return }
            player.volume = max(0.0, min(1.0, volume))
            player.prepareToPlay()
            self?.activePlayer = player
            player.play()
        }
    }
}

// MARK: - Live Audio Capture with Pre-Roll Ring Buffer

final class VoiceAudioCapture {
    private let lock = NSLock()
    private var engine: AVAudioEngine?
    private var configChangeObserver: NSObjectProtocol?
    private var currentSampleRate: UInt32 = 48_000
    private var isEngineRunning = false
    private var isRecording = false
    private var recordingGeneration: UInt64 = 0
    private var preRollRing: [Float] = []
    private var capturedSamples: [Float] = []
    private var maxPreRollSamples = 21_600 // 450 ms at 48 kHz
    private var activeDeviceUID: String?
    private var warmKeepAlive = false
    private var warmPreferredMic: String?
    private var warmAvoidBluetooth = true

    deinit {
        stopEngine()
    }

    /// Invoked on audio callback queue with `(dbfs, linearPeak)` for HUD & settings meter.
    var onMeter: ((Float, Float) -> Void)?
    /// Invoked during active recording with live mono PCM chunks `(samples, sampleRate)`.
    var onLiveChunk: (([Float], UInt32) -> Void)?

    /// Ensure microphone permission is granted (or request it asynchronously).
    static func permissionStatus() -> AVAuthorizationStatus {
        AVCaptureDevice.authorizationStatus(for: .audio)
    }

    static func requestPermission(completion: @escaping (Bool) -> Void) {
        AVCaptureDevice.requestAccess(for: .audio) { granted in
            DispatchQueue.main.async {
                completion(granted)
            }
        }
    }

    /// Start the audio engine in idle warm mode (only when `!releaseMicrophoneWhileIdle`).
    func configureIdleWarm(keepWarm: Bool, preferredMic: String?, avoidBluetooth: Bool) {
        lock.lock()
        warmKeepAlive = keepWarm
        warmPreferredMic = preferredMic
        warmAvoidBluetooth = avoidBluetooth
        lock.unlock()

        guard Self.permissionStatus() == .authorized else { return }
        if keepWarm {
            _ = ensureEngineRunning(preferredMic: preferredMic, avoidBluetooth: avoidBluetooth)
        } else {
            lock.lock()
            let recording = isRecording
            lock.unlock()
            if !recording {
                stopEngine()
            }
        }
    }

    /// Tear down any stale CoreAudio graph after system/display wake so the next
    /// dictation always acquires a live audio stream.
    func resetAfterWake(keepWarm: Bool, preferredMic: String?, avoidBluetooth: Bool) {
        lock.lock()
        warmKeepAlive = keepWarm
        warmPreferredMic = preferredMic
        warmAvoidBluetooth = avoidBluetooth
        let recording = isRecording
        lock.unlock()
        guard !recording else { return }
        stopEngine()
        if keepWarm && Self.permissionStatus() == .authorized {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
                guard let self else { return }
                self.lock.lock()
                let shouldWarm = self.warmKeepAlive && !self.isRecording
                let pref = self.warmPreferredMic
                let avoidBT = self.warmAvoidBluetooth
                self.lock.unlock()
                if shouldWarm {
                    _ = self.ensureEngineRunning(preferredMic: pref, avoidBluetooth: avoidBT)
                }
            }
        }
    }

    /// Begin capturing a voice utterance, prepending up to 450 ms of pre-roll audio
    /// when the engine was already warm and `includePreRoll` is true.
    func startRecording(
        preferredMic: String?,
        avoidBluetooth: Bool,
        includePreRoll: Bool
    ) -> Result<UInt32, Error> {
        lock.lock()
        let wasWarm = isEngineRunning && (engine?.isRunning == true)
        lock.unlock()

        let started = ensureEngineRunning(preferredMic: preferredMic, avoidBluetooth: avoidBluetooth)
        switch started {
        case .failure(let err):
            return .failure(err)
        case .success(let sr):
            lock.lock()
            recordingGeneration &+= 1
            capturedSamples.removeAll(keepingCapacity: true)
            if wasWarm && includePreRoll && !preRollRing.isEmpty {
                capturedSamples.append(contentsOf: preRollRing)
            }
            isRecording = true
            lock.unlock()
            return .success(sr)
        }
    }

    /// Finish capture after a brief release tail (200 ms base) so the speaker's
    /// final syllable is never clipped, returning `(monoSamples, sampleRate)`.
    func stopRecording(
        releaseTailMs: Int = 200,
        releaseEngineWhenDone: Bool,
        completion: @escaping ([Float], UInt32) -> Void
    ) {
        lock.lock()
        let expectedGen = recordingGeneration
        lock.unlock()

        let tailDelay = max(0, min(600, releaseTailMs))
        let finishBlock = { [weak self] in
            guard let self else {
                completion([], 16_000)
                return
            }
            self.lock.lock()
            guard self.recordingGeneration == expectedGen else {
                self.lock.unlock()
                return
            }
            self.isRecording = false
            let samples = self.capturedSamples
            let sr = self.currentSampleRate
            self.capturedSamples.removeAll(keepingCapacity: false)
            self.lock.unlock()
            if releaseEngineWhenDone {
                self.stopEngine()
            }
            completion(samples, sr)
        }
        if tailDelay > 0 {
            DispatchQueue.global(qos: .userInteractive)
                .asyncAfter(deadline: .now() + .milliseconds(tailDelay), execute: finishBlock)
        } else {
            finishBlock()
        }
    }

    func cancelRecording(releaseEngineWhenDone: Bool) {
        lock.lock()
        recordingGeneration &+= 1
        isRecording = false
        capturedSamples.removeAll(keepingCapacity: false)
        lock.unlock()
        if releaseEngineWhenDone {
            stopEngine()
        }
    }

    func stopEngine() {
        lock.lock()
        let eng = engine
        let observer = configChangeObserver
        engine = nil
        configChangeObserver = nil
        isEngineRunning = false
        preRollRing.removeAll(keepingCapacity: false)
        activeDeviceUID = nil
        lock.unlock()
        if let observer {
            NotificationCenter.default.removeObserver(observer)
        }
        if let eng {
            eng.inputNode.removeTap(onBus: 0)
            eng.stop()
        }
    }

    private func ensureEngineRunning(preferredMic: String?, avoidBluetooth: Bool) -> Result<UInt32, Error> {
        let target = VoiceAudioDevices.resolvePreferredInput(
            preferredNameOrUID: preferredMic,
            avoidBluetooth: avoidBluetooth
        )
        let targetUID = target?.uid

        lock.lock()
        if isEngineRunning, let eng = engine, eng.isRunning, activeDeviceUID == targetUID {
            let sr = currentSampleRate
            lock.unlock()
            return .success(sr)
        }
        let hadDeadEngine = (engine != nil && engine?.isRunning == false)
        lock.unlock()

        if hadDeadEngine {
            NSLog("Hime Voice: AVAudioEngine was stopped unexpectedly, rebuilding audio graph")
        }
        stopEngine()

        let t0 = CFAbsoluteTimeGetCurrent()
        let eng = AVAudioEngine()
        let inputNode = eng.inputNode

        // Bind preferred CoreAudio input device ONLY when it differs from the system default;
        // redundantly setting CurrentDevice on the default mic resets AUHAL and adds latency.
        if let target, !target.isDefault, let au = inputNode.audioUnit {
            var devID = target.deviceID
            let status = AudioUnitSetProperty(
                au,
                kAudioOutputUnitProperty_CurrentDevice,
                kAudioUnitScope_Global,
                0,
                &devID,
                UInt32(MemoryLayout<AudioDeviceID>.size)
            )
            if status != noErr {
                NSLog("Hime Voice: AudioUnitSetProperty(CurrentDevice=%u) returned %d", devID, status)
            }
        }

        let hwFormat = inputNode.inputFormat(forBus: 0)
        guard hwFormat.sampleRate > 0, hwFormat.channelCount > 0 else {
            let err = NSError(
                domain: "HimeVoiceAudio",
                code: -1,
                userInfo: [NSLocalizedDescriptionKey: "未检测到可用的麦克风输入格式"]
            )
            NSLog("Hime Voice: invalid microphone input format (sr=%.1f ch=%u)", hwFormat.sampleRate, hwFormat.channelCount)
            return .failure(err)
        }

        let sr = UInt32(hwFormat.sampleRate.rounded())
        let tapFormat = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: hwFormat.sampleRate,
            channels: 1,
            interleaved: false
        ) ?? hwFormat

        lock.lock()
        currentSampleRate = sr
        maxPreRollSamples = Int(Double(sr) * 0.45)
        preRollRing.removeAll(keepingCapacity: true)
        lock.unlock()

        let bufferSize = AVAudioFrameCount(max(512, Int(hwFormat.sampleRate * 0.02)))
        inputNode.installTap(onBus: 0, bufferSize: bufferSize, format: tapFormat) { [weak self] buffer, _ in
            self?.handleBuffer(buffer)
        }

        let observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: eng,
            queue: nil
        ) { [weak self] _ in
            self?.handleEngineConfigurationChange(eng)
        }

        do {
            eng.prepare()
            try eng.start()
            let elapsedMs = Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
            NSLog(
                "Hime Voice: AVAudioEngine started in %dms (device=%@ sr=%u ch=%u)",
                elapsedMs,
                target?.name ?? "default",
                sr,
                hwFormat.channelCount
            )
            lock.lock()
            engine = eng
            configChangeObserver = observer
            isEngineRunning = true
            activeDeviceUID = targetUID
            lock.unlock()
            return .success(sr)
        } catch {
            NotificationCenter.default.removeObserver(observer)
            inputNode.removeTap(onBus: 0)
            NSLog("Hime Voice: AVAudioEngine start failed: %@", error.localizedDescription)
            return .failure(error)
        }
    }

    private func handleEngineConfigurationChange(_ changedEngine: AVAudioEngine) {
        lock.lock()
        guard engine === changedEngine else {
            lock.unlock()
            return
        }
        let recordingNow = isRecording
        let keepWarm = warmKeepAlive
        let pref = warmPreferredMic
        let avoidBT = warmAvoidBluetooth
        lock.unlock()

        NSLog("Hime Voice: AVAudioEngine configuration changed (recording=%d keepWarm=%d)", recordingNow ? 1 : 0, keepWarm ? 1 : 0)
        if !recordingNow {
            stopEngine()
            if keepWarm && Self.permissionStatus() == .authorized {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [weak self] in
                    guard let self else { return }
                    self.lock.lock()
                    let shouldWarm = self.warmKeepAlive && !self.isRecording
                    self.lock.unlock()
                    if shouldWarm {
                        _ = self.ensureEngineRunning(preferredMic: pref, avoidBluetooth: avoidBT)
                    }
                }
            }
        }
    }

    private func handleBuffer(_ buffer: AVAudioPCMBuffer) {
        let frames = Int(buffer.frameLength)
        guard frames > 0, let channelData = buffer.floatChannelData else { return }
        let channels = Int(buffer.format.channelCount)
        var mono = [Float](repeating: 0, count: frames)

        var mean: Float = 0
        if channels == 1 {
            let src = channelData[0]
            for i in 0..<frames {
                let s = src[i].isFinite ? src[i] : 0
                mono[i] = s
                mean += s
            }
        } else {
            let inv = 1.0 / Float(channels)
            for i in 0..<frames {
                var sum: Float = 0
                for c in 0..<channels {
                    let s = channelData[c][i]
                    if s.isFinite { sum += s }
                }
                let avg = sum * inv
                mono[i] = avg
                mean += avg
            }
        }
        mean /= Float(frames)

        var sumSq: Float = 0
        var peak: Float = 0
        for i in 0..<frames {
            let centered = mono[i] - mean
            sumSq += centered * centered
            let a = abs(centered)
            if a > peak { peak = a }
        }
        let rms = sqrt(sumSq / Float(frames))
        let dbfs: Float = rms <= 1e-6 ? -120.0 : max(-120.0, 20.0 * log10(rms))

        lock.lock()
        // Update warm pre-roll ring buffer.
        preRollRing.append(contentsOf: mono)
        if preRollRing.count > maxPreRollSamples {
            preRollRing.removeFirst(preRollRing.count - maxPreRollSamples)
        }
        let recordingNow = isRecording
        let sr = currentSampleRate
        if recordingNow {
            // Hard cap 30 min at 48 kHz to bound memory.
            if capturedSamples.count < Int(sr) * 1800 {
                capturedSamples.append(contentsOf: mono)
            }
        }
        lock.unlock()

        onMeter?(dbfs, peak)
        if recordingNow {
            onLiveChunk?(mono, sr)
        }
    }
}
