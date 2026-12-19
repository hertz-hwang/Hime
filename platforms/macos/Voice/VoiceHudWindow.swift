// Hime macOS voice input — 120 Hz floating WaveMatrix HUD overlay + Notch
// Dynamic Island mode + Hover interactive controls (Lock / Submit / Cancel)
// + Live Streaming Transcript / Notice Pill.
//
// Non-activating NSPanel at CGShieldingWindowLevel so it floats cleanly across
// all Spaces and full-screen apps without stealing focus from the active editor.

import Cocoa
import QuartzCore

final class VoiceHudController {
    static let shared = VoiceHudController()

    private let panel: VoiceHudPanel
    private let hudView: VoiceWaveMatrixView
    private var displayLink: AnyObject? // CADisplayLink on macOS 14+
    private var fallbackTimer: Timer?
    private var lastTickTime: CFTimeInterval = 0

    private let meterLock = NSLock()
    private var pendingMeterDbfs: Float?

    private var position: VoiceIndicatorPosition = .top
    private var placement: VoiceIndicatorPlacement = .below
    private var liveText: String = ""
    private var noticeText: String?
    private var noticeClearWork: DispatchWorkItem?

    var onLockPressed: (() -> Void)?
    var onSubmitPressed: (() -> Void)?
    var onCancelPressed: (() -> Void)?

    private init() {
        let frame = NSRect(x: 0, y: 0, width: 340, height: 112)
        panel = VoiceHudPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        hudView = VoiceWaveMatrixView(frame: NSRect(origin: .zero, size: frame.size))
        panel.contentView = hudView
        hudView.onLock = { [weak self] in self?.onLockPressed?() }
        hudView.onSubmit = { [weak self] in self?.onSubmitPressed?() }
        hudView.onCancel = { [weak self] in self?.onCancelPressed?() }
    }

    func configure(
        position: VoiceIndicatorPosition,
        placement: VoiceIndicatorPlacement,
        processingStyle: VoiceHudProcessingStyle
    ) {
        self.position = position
        self.placement = placement
        VoiceFFI.sendHudEvent(["style": processingStyle.rawValue])
        hudView.placement = placement
        if position == .hidden {
            panel.orderOut(nil)
            stopFrameDriver()
        } else if panel.isVisible {
            repositionOnActiveScreen()
        }
    }

    func pushMeter(dbfs: Float) {
        meterLock.lock()
        pendingMeterDbfs = dbfs
        meterLock.unlock()
    }

    func setLiveTranscript(_ text: String) {
        DispatchQueue.main.async {
            self.liveText = text
            self.hudView.liveText = text
            self.hudView.needsDisplay = true
        }
    }

    func showNotice(_ message: String, duration: TimeInterval = 2.6) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.noticeClearWork?.cancel()
            self.noticeText = message
            self.hudView.noticeText = message
            self.hudView.needsDisplay = true
            self.showAndStartDriver()
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                self.noticeText = nil
                self.hudView.noticeText = nil
                self.hudView.needsDisplay = true
            }
            self.noticeClearWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + duration, execute: work)
        }
    }

    func sendEvent(_ payload: [String: Any]) {
        VoiceFFI.sendHudEvent(payload)
        DispatchQueue.main.async {
            if let ev = payload["event"] as? String,
               ev == "start" || ev == "demo_voice" || ev == "processing" || ev == "failed" {
                if ev == "start" {
                    self.liveText = ""
                    self.hudView.liveText = ""
                    self.noticeText = nil
                    self.hudView.noticeText = nil
                }
                self.showAndStartDriver()
            } else if !self.panel.isVisible {
                return
            }
        }
    }

    private func showAndStartDriver() {
        guard position != .hidden else { return }
        repositionOnActiveScreen()
        if !panel.isVisible {
            panel.orderFrontRegardless()
        }
        startFrameDriver()
    }

    private func activeScreen() -> NSScreen {
        let mouse = NSEvent.mouseLocation
        return NSScreen.screens.first(where: { $0.frame.contains(mouse) })
            ?? NSScreen.main
            ?? NSScreen.screens[0]
    }

    private func repositionOnActiveScreen() {
        let screen = activeScreen()
        let frame = screen.frame
        let visible = screen.visibleFrame
        let w: CGFloat = 340
        let h: CGFloat = 112
        let hasNotch: Bool
        if #available(macOS 12.0, *) {
            hasNotch = screen.safeAreaInsets.top > 0
        } else {
            hasNotch = false
        }
        hudView.hasNotch = hasNotch
        hudView.anchorBottom = (position == .bottom)

        let x = round(frame.midX - w / 2)
        let y: CGFloat
        switch position {
        case .bottom:
            y = visible.minY + 14
        case .top:
            switch placement {
            case .notch where hasNotch:
                y = frame.maxY - h
            case .menuBar:
                let menuBarH = max(24, frame.maxY - visible.maxY)
                y = frame.maxY - menuBarH - (h - menuBarH)
            default:
                y = visible.maxY - h - 4
            }
        case .hidden:
            y = visible.maxY - h - 4
        }
        panel.setFrame(NSRect(x: x, y: y, width: w, height: h), display: false)
    }

    private func startFrameDriver() {
        guard displayLink == nil && fallbackTimer == nil else { return }
        lastTickTime = CACurrentMediaTime()
        if #available(macOS 14.0, *) {
            let link = panel.displayLink(target: self, selector: #selector(onDisplayLink(_:)))
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
            link.add(to: .main, forMode: .common)
            displayLink = link
        } else {
            let timer = Timer(timeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
                self?.stepFrame()
            }
            RunLoop.main.add(timer, forMode: .common)
            fallbackTimer = timer
        }
    }

    private func stopFrameDriver() {
        if #available(macOS 14.0, *), let link = displayLink as? CADisplayLink {
            link.invalidate()
        }
        displayLink = nil
        fallbackTimer?.invalidate()
        fallbackTimer = nil
    }

    @available(macOS 14.0, *)
    @objc private func onDisplayLink(_ link: CADisplayLink) {
        stepFrame()
    }

    private func stepFrame() {
        let now = CACurrentMediaTime()
        let dt = Float(max(0.001, min(0.05, now - lastTickTime)))
        lastTickTime = now

        meterLock.lock()
        let meter = pendingMeterDbfs
        pendingMeterDbfs = nil
        meterLock.unlock()

        guard let frame = VoiceFFI.stepHud(dt: dt, meterDbfs: meter, hasMeter: meter != nil) else {
            return
        }
        hudView.frameData = frame
        hudView.needsDisplay = true

        // Keep panel interactive only while actively recording (for hover Lock / Submit / Cancel).
        let interactive = frame.phase == "recording"
        panel.ignoresMouseEvents = !interactive

        let keepVisible = frame.active || noticeText != nil
        if !keepVisible {
            panel.orderOut(nil)
            stopFrameDriver()
        }
    }
}

// MARK: - Non-Activating Transparent Panel

private final class VoiceHudPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    override init(
        contentRect: NSRect,
        styleMask style: NSWindow.StyleMask,
        backing backingStoreType: NSWindow.BackingStoreType,
        defer flag: Bool
    ) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        isMovable = false
        hidesOnDeactivate = false
        ignoresMouseEvents = true
    }
}

// MARK: - Custom CoreGraphics WaveMatrix & Dynamic Island View

private final class VoiceWaveMatrixView: NSView {
    var frameData: VoiceHudFrame?
    var placement: VoiceIndicatorPlacement = .below
    var hasNotch: Bool = false
    var anchorBottom: Bool = false
    var liveText: String = ""
    var noticeText: String?

    var onLock: (() -> Void)?
    var onSubmit: (() -> Void)?
    var onCancel: (() -> Void)?

    private var hoveringCapsule = false
    private var hoveredButton: HoverAction?
    private var trackingArea: NSTrackingArea?

    private enum HoverAction {
        case lock
        case submit
        case cancel
    }

    private var lockButtonRect: NSRect = .zero
    private var submitButtonRect: NSRect = .zero
    private var cancelButtonRect: NSRect = .zero
    private var activeCapsuleRect: NSRect = .zero

    override var isFlipped: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let expanded = activeCapsuleRect.insetBy(dx: -18, dy: -8)
        hoveringCapsule = expanded.contains(pt)
        if lockButtonRect.contains(pt) {
            hoveredButton = .lock
        } else if submitButtonRect.contains(pt) {
            hoveredButton = .submit
        } else if cancelButtonRect.contains(pt) {
            hoveredButton = .cancel
        } else {
            hoveredButton = nil
        }
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        hoveringCapsule = false
        hoveredButton = nil
        needsDisplay = true
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if lockButtonRect.contains(pt) {
            onLock?()
        } else if submitButtonRect.contains(pt) {
            onSubmit?()
        } else if cancelButtonRect.contains(pt) {
            onCancel?()
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        lockButtonRect = .zero
        submitButtonRect = .zero
        cancelButtonRect = .zero

        let useNotchIsland = (placement == .notch && hasNotch && !anchorBottom)

        if let data = frameData, data.visible {
            ctx.saveGState()
            ctx.setAlpha(CGFloat(data.opacity))

            if useNotchIsland {
                drawNotchIsland(ctx: ctx, data: data)
            } else {
                drawGlassDotCapsule(ctx: ctx, data: data)
            }

            ctx.restoreGState()
        }

        // Draw live streaming text or failure notice pill beneath/above the capsule.
        let caption = noticeText ?? (liveText.isEmpty ? nil : liveText)
        if let caption, !caption.isEmpty {
            let isNotice = noticeText != nil
            drawCaptionPill(ctx: ctx, text: caption, isError: isNotice)
        }
    }

    private func drawGlassDotCapsule(ctx: CGContext, data: VoiceHudFrame) {
        let isRecording = data.phase == "recording"
        let showControls = isRecording && hoveringCapsule
        let extraW: CGFloat = showControls ? (data.holding ? 56 : 94) : 0
        let capsuleW = CGFloat(data.width) + extraW
        let capsuleH = CGFloat(data.height)
        let centerY: CGFloat = anchorBottom ? (bounds.height - capsuleH * 0.5 - 12) : (capsuleH * 0.5 + 10)
        let rect = NSRect(
            x: round(bounds.midX - capsuleW * 0.5),
            y: round(centerY - capsuleH * 0.5),
            width: capsuleW,
            height: capsuleH
        )
        activeCapsuleRect = rect
        let radius = capsuleH * 0.5
        let path = CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)

        // Contact + ambient drop shadow
        ctx.saveGState()
        ctx.setShadow(
            offset: CGSize(width: 0, height: 3),
            blur: 10,
            color: NSColor.black.withAlphaComponent(0.36).cgColor
        )
        ctx.addPath(path)
        ctx.setFillColor(NSColor(calibratedRed: 0.08, green: 0.085, blue: 0.10, alpha: 0.94).cgColor)
        ctx.fillPath()
        ctx.restoreGState()

        // Dark outer seal hairline
        ctx.saveGState()
        ctx.addPath(path)
        ctx.setStrokeColor(NSColor.black.withAlphaComponent(0.45).cgColor)
        ctx.setLineWidth(1.0)
        ctx.strokePath()
        ctx.restoreGState()

        // Inner top-lit glass rim highlight
        let innerRect = rect.insetBy(dx: 0.6, dy: 0.6)
        let innerPath = CGPath(
            roundedRect: innerRect,
            cornerWidth: max(1, radius - 0.6),
            cornerHeight: max(1, radius - 0.6),
            transform: nil
        )
        ctx.saveGState()
        ctx.addPath(innerPath)
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.16).cgColor)
        ctx.setLineWidth(0.75)
        ctx.strokePath()
        ctx.restoreGState()

        // Clip interior for glow & WaveMatrix grid
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()

        let dotColor = activeDotColor(for: data)
        if data.glow > 0.02 {
            let glowAlpha = CGFloat(data.glow) * 0.20
            let glowCenter = CGPoint(x: rect.minX + CGFloat(data.width) * 0.5, y: rect.midY)
            let colors = [
                dotColor.withAlphaComponent(glowAlpha).cgColor,
                dotColor.withAlphaComponent(0.0).cgColor,
            ] as CFArray
            if let grad = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0, 1]) {
                ctx.drawRadialGradient(
                    grad,
                    startCenter: glowCenter,
                    startRadius: 2,
                    endCenter: glowCenter,
                    endRadius: CGFloat(data.width) * 0.62,
                    options: []
                )
            }
        }

        // Draw WaveMatrix grid centered in the left `data.width` region.
        let dotFieldOriginX = rect.minX + CGFloat(data.width) * 0.5
        let pitch: CGFloat = 2.55
        let cols = data.columns
        let rows = data.rows
        let halfC = CGFloat(cols - 1) * 0.5
        let halfR = CGFloat(rows - 1) * 0.5
        let halfFieldW = CGFloat(data.width) * 0.5 - 5.0

        for j in 0..<rows {
            let dy = (CGFloat(j) - halfR) * pitch
            let y = rect.midY + dy
            for i in 0..<cols {
                let dx = (CGFloat(i) - halfC) * pitch
                if abs(dx) > halfFieldW { continue }
                let idx = j * cols + i
                guard idx < data.brightness.count else { continue }
                let power = CGFloat(data.brightness[idx]) / 255.0
                let fresh = idx < data.freshness.count ? CGFloat(data.freshness[idx]) / 255.0 : 0.0
                let floorAlpha: CGFloat = 0.075 * (1.0 - 0.65 * min(1.0, abs(dy) / (capsuleH * 0.45)))
                let alpha = floorAlpha + (0.96 - floorAlpha) * pow(power, 0.85)
                let dotR = (0.24 + 0.19 * pow(power, 0.6)) * pitch
                let cx = dotFieldOriginX + dx

                let mixCore = min(0.88, power * power * 1.1) * (0.3 + 0.7 * fresh)
                let color = dotColor.blended(withFraction: mixCore, of: .white) ?? dotColor
                ctx.setFillColor(color.withAlphaComponent(alpha).cgColor)
                ctx.fillEllipse(in: CGRect(x: cx - dotR, y: y - dotR, width: dotR * 2, height: dotR * 2))
            }
        }

        // Hover interactive buttons inside the widened pill
        if showControls {
            let controlsX = rect.minX + CGFloat(data.width) + 2
            if data.holding {
                let btnRect = NSRect(x: controlsX, y: rect.minY + 4, width: 46, height: capsuleH - 8)
                lockButtonRect = btnRect
                drawPillButton(
                    ctx: ctx,
                    rect: btnRect,
                    title: "锁定",
                    tint: .systemOrange,
                    highlighted: hoveredButton == .lock
                )
            } else {
                let doneRect = NSRect(x: controlsX, y: rect.minY + 4, width: 42, height: capsuleH - 8)
                let cancelRect = NSRect(x: controlsX + 46, y: rect.minY + 4, width: 40, height: capsuleH - 8)
                submitButtonRect = doneRect
                cancelButtonRect = cancelRect
                drawPillButton(
                    ctx: ctx,
                    rect: doneRect,
                    title: "完成",
                    tint: .systemGreen,
                    highlighted: hoveredButton == .submit
                )
                drawPillButton(
                    ctx: ctx,
                    rect: cancelRect,
                    title: "取消",
                    tint: .systemRed,
                    highlighted: hoveredButton == .cancel
                )
            }
        }

        ctx.restoreGState()
    }

    private func drawNotchIsland(ctx: CGContext, data: VoiceHudFrame) {
        let notchW: CGFloat = 192
        let earW: CGFloat = 44
        let totalW = notchW + earW * 2
        let islandH: CGFloat = 34
        let rect = NSRect(
            x: round(bounds.midX - totalW * 0.5),
            y: 0,
            width: totalW,
            height: islandH
        )
        activeCapsuleRect = rect

        // Solid black housing extending seamlessly from the notch with rounded bottom corners
        let path = CGMutablePath()
        let r: CGFloat = 14
        path.move(to: CGPoint(x: rect.minX, y: 0))
        path.addLine(to: CGPoint(x: rect.maxX, y: 0))
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY - r))
        path.addArc(
            center: CGPoint(x: rect.maxX - r, y: rect.maxY - r),
            radius: r,
            startAngle: 0,
            endAngle: .pi * 0.5,
            clockwise: false
        )
        path.addLine(to: CGPoint(x: rect.minX + r, y: rect.maxY))
        path.addArc(
            center: CGPoint(x: rect.minX + r, y: rect.maxY - r),
            radius: r,
            startAngle: .pi * 0.5,
            endAngle: .pi,
            clockwise: false
        )
        path.closeSubpath()

        ctx.addPath(path)
        ctx.setFillColor(NSColor.black.cgColor)
        ctx.fillPath()

        // Left ear glyph (mic / spinner / checkmark / exclamation)
        let leftCenter = CGPoint(x: rect.minX + earW * 0.5 + 2, y: islandH * 0.5 + 1)
        let symbolName: String
        let symbolColor: NSColor
        switch data.phase {
        case "recording":
            symbolName = "mic.fill"
            symbolColor = .systemOrange
        case "processing":
            symbolName = "waveform.circle"
            symbolColor = .white
        case "done":
            symbolName = "checkmark.circle.fill"
            symbolColor = .systemGreen
        case "failed":
            symbolName = "exclamationmark.circle.fill"
            symbolColor = .systemRed
        default:
            symbolName = "mic.fill"
            symbolColor = .systemOrange
        }
        if let img = NSImage(systemSymbolName: symbolName, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 13, weight: .semibold)) {
            let tinted = img.tinted(with: symbolColor)
            let sz = NSSize(width: 15, height: 15)
            tinted.draw(in: NSRect(x: leftCenter.x - sz.width * 0.5, y: leftCenter.y - sz.height * 0.5, width: sz.width, height: sz.height))
        }

        // Right ear: 5 animated level bars
        let rightCenter = CGPoint(x: rect.maxX - earW * 0.5 - 2, y: islandH * 0.5 + 1)
        let profiles: [CGFloat] = [0.5, 0.85, 1.0, 0.78, 0.55]
        let heard = sqrt(CGFloat(max(0, min(1, data.level))))
        let clock = Double(data.clock)
        for i in 0..<5 {
            let wobble = 0.65 + 0.35 * sin(clock * 6.0 + Double(i) * 1.1)
            let barH: CGFloat
            let barColor: NSColor
            if data.phase == "recording" {
                barH = 3.0 + 12.0 * heard * profiles[i] * CGFloat(wobble)
                barColor = .systemOrange
            } else if data.phase == "processing" {
                let wave = 0.35 + 0.65 * pow(0.5 + 0.5 * cos(clock * 5.0 - Double(i) * 0.7), 2.0)
                barH = 4.0 + 5.0 * CGFloat(wave)
                barColor = NSColor.white.withAlphaComponent(CGFloat(wave))
            } else {
                barH = 3.0
                barColor = symbolColor.withAlphaComponent(0.75)
            }
            let bx = rightCenter.x + CGFloat(i - 2) * 4.5 - 1.1
            let barRect = CGRect(x: bx, y: rightCenter.y - barH * 0.5, width: 2.2, height: barH)
            let barPath = CGPath(roundedRect: barRect, cornerWidth: 1.1, cornerHeight: 1.1, transform: nil)
            ctx.addPath(barPath)
            ctx.setFillColor(barColor.cgColor)
            ctx.fillPath()
        }
    }

    private func drawPillButton(
        ctx: CGContext,
        rect: NSRect,
        title: String,
        tint: NSColor,
        highlighted: Bool
    ) {
        let r = rect.height * 0.5
        let path = CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
        ctx.addPath(path)
        ctx.setFillColor(tint.withAlphaComponent(highlighted ? 0.38 : 0.22).cgColor)
        ctx.fillPath()

        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 10.5, weight: .semibold),
            .foregroundColor: NSColor.white.withAlphaComponent(0.95),
        ]
        let size = (title as NSString).size(withAttributes: attrs)
        let tx = rect.midX - size.width * 0.5
        let ty = rect.midY - size.height * 0.5
        (title as NSString).draw(at: NSPoint(x: tx, y: ty), withAttributes: attrs)
    }

    private func drawCaptionPill(ctx: CGContext, text: String, isError: Bool) {
        let clipped = text.count > 44 ? "…" + String(text.suffix(43)) : text
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 12, weight: .medium),
            .foregroundColor: isError ? NSColor(calibratedRed: 1.0, green: 0.72, blue: 0.70, alpha: 1.0) : NSColor.white.withAlphaComponent(0.95),
        ]
        let textSize = (clipped as NSString).size(withAttributes: attrs)
        let pillW = min(bounds.width - 24, textSize.width + 24)
        let pillH: CGFloat = 26
        let y: CGFloat = anchorBottom ? 14 : 44
        let rect = NSRect(x: round(bounds.midX - pillW * 0.5), y: y, width: pillW, height: pillH)
        let path = CGPath(roundedRect: rect, cornerWidth: pillH * 0.5, cornerHeight: pillH * 0.5, transform: nil)

        ctx.saveGState()
        ctx.setShadow(
            offset: CGSize(width: 0, height: 2),
            blur: 8,
            color: NSColor.black.withAlphaComponent(0.32).cgColor
        )
        ctx.addPath(path)
        ctx.setFillColor(
            (isError
                ? NSColor(calibratedRed: 0.22, green: 0.08, blue: 0.08, alpha: 0.94)
                : NSColor(calibratedRed: 0.10, green: 0.11, blue: 0.13, alpha: 0.92)
            ).cgColor
        )
        ctx.fillPath()
        ctx.restoreGState()

        ctx.addPath(path)
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.12).cgColor)
        ctx.setLineWidth(0.75)
        ctx.strokePath()

        let drawRect = NSRect(
            x: rect.minX + 12,
            y: rect.midY - textSize.height * 0.5,
            width: pillW - 24,
            height: textSize.height
        )
        (clipped as NSString).draw(in: drawRect, withAttributes: attrs)
    }

    private func activeDotColor(for data: VoiceHudFrame) -> NSColor {
        if data.fail > 0.4 {
            return NSColor(calibratedRed: 1.0, green: 0.29, blue: 0.24, alpha: 1.0)
        }
        if data.done > 0.4 {
            return NSColor(calibratedRed: 0.22, green: 0.86, blue: 0.44, alpha: 1.0)
        }
        if data.cool > 0.5 {
            return NSColor(calibratedRed: 0.42, green: 0.78, blue: 1.0, alpha: 1.0)
        }
        return NSColor(calibratedRed: 1.0, green: 0.62, blue: 0.16, alpha: 1.0)
    }
}

private extension NSImage {
    func tinted(with color: NSColor) -> NSImage {
        let copy = self.copy() as! NSImage
        copy.lockFocus()
        color.set()
        NSRect(origin: .zero, size: copy.size).fill(using: .sourceAtop)
        copy.unlockFocus()
        copy.isTemplate = false
        return copy
    }
}
