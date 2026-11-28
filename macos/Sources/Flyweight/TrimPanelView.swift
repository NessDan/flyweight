import AppKit
import CoreGraphics
import QuartzCore
import FlyweightCore

/// Complete trim and crop controls matching Windows TrimPanel (spec/UI.md).
final class TrimPanelView: NSView, NSTextFieldDelegate {
    private static let previewHeight = 540
    private static let tallPreviewHeight = 720
    private static let widePreviewBox: CGFloat = 315
    private static let tallPreviewBox: CGFloat = 440
    private static let tallFromRatio = 1.2
    private static let roomUnderTallPreview: CGFloat = 430
    private static let stripHeight = 72
    private static let stripAtOnce = 4
    private static let looksBack = 5
    private static let exactStripUpToSeconds = 120.0
    private static let endRunIn = 3.0
    private static let mostDotsToAPoint: CGFloat = 2.0

    let fileName: String
    let selection: TrimSelection
    private let fileSeconds: Double
    private let grabber: FrameGrabber
    private let player: PartPlayer
    private let isTall: Bool
    private let videoWidth: Int
    private let videoHeight: Int

    private let closing = CancelToken()
    private var exactFetchCancel: CancelToken?
    private var started = false
    private var fetching = false
    private var wanted: FetchRequest?
    private var asked: FetchRequest?
    private var shownSeconds: Double?
    private var playingFrom = 0.0
    private var pausedAt: Double?
    private var playhead = 0.0
    private var isShowingItMove = false
    private var playbackTimer: Timer?
    private var keyMonitor: Any?
    private var answered = false

    private(set) var confirmed = false
    private(set) var range: TrimRange?
    private(set) var crop: CropArea?
    private(set) var skipRest = false

    var onFinished: ((Bool, TrimRange?, CropArea?, Bool) -> Void)?

    private struct FetchRequest {
        var seconds: Double
        var exact: Bool
        var before: Double?
        var height: Int = 0
        var pausedAt: Double?
    }

    // Views
    private let previewBox = SurfaceBox()
    private var previewHeightConstraint: NSLayoutConstraint!
    private let pictureLayer = FlippedView()
    private let previewImageView = NSImageView()
    private let previewNote = NSTextField(labelWithString: "Getting the picture…")
    private let cropper = CropBoxView()
    private let startHereButton = StyledButton(title: "[", style: .onPicture)
    private let playButton = StyledButton(title: "▶ Play", style: .onPicture)
    private let endHereButton = StyledButton(title: "]", style: .onPicture)
    private let previewLabelPill = SurfaceBox()
    private let previewLabel = NSTextField(labelWithString: "")

    private let strip = TrimStripView()
    private let startBox = NSTextField()
    private let endBox = NSTextField()
    private let cropSizeText = NSTextField(labelWithString: "")
    private let resetCropButton = StyledButton(title: "Reset crop", style: .link)
    private let playNote = NSTextField(wrappingLabelWithString: "This video couldn't be played here. It can still be trimmed, cropped and compressed.")

    private let keepsText = NSTextField(labelWithString: "")
    private let cancelButton = StyledButton(title: "Cancel", style: .secondary)
    private let confirmButton = StyledButton(title: "Trim and compress", style: .primary)
    private let waitingRow = NSStackView()
    private let waitingText = NSTextField(labelWithString: "")
    private let skipAllButton = StyledButton(title: "Skip them all", style: .link)

    init(path: String, media: MediaInfo, tools: FFmpegTools, screenHeight: CGFloat) {
        self.fileName = URL(fileURLWithPath: path).lastPathComponent
        let video = media.video!
        self.videoWidth = video.displayWidth
        self.videoHeight = video.displayHeight
        self.selection = TrimSelection(durationSeconds: media.pictureSeconds, fps: video.fps)
        self.fileSeconds = media.durationSeconds
        self.grabber = FrameGrabber(tools: tools, input: path, media: media)
        self.player = PartPlayer(tools: tools, input: path, media: media)
        self.isTall = Double(video.displayHeight) >= Double(video.displayWidth) * Self.tallFromRatio

        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false

        buildUI(video: video, screenHeight: screenHeight)
        wireEvents()
        showTimes()
        showLabel(.start)
        park(selection.start)
        showPlayState()
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit {
        close()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            installKeyMonitor()
            start()
        } else {
            removeKeyMonitor()
            stopPlaying()
        }
    }

    override func layout() {
        super.layout()
        if !isTall && bounds.width > 0 {
            let h = min(Self.widePreviewBox, (bounds.width * 9.0 / 16.0).rounded())
            if abs(previewHeightConstraint.constant - h) > 0.5 {
                previewHeightConstraint.constant = h
            }
        }
    }

    func showWaiting(_ count: Int) {
        waitingText.stringValue = count == 1 ? "1 more video after this one." : "\(count) more videos after this one."
        waitingRow.isHidden = count <= 0
        cancelButton.title = count > 0 ? "Skip this one" : "Cancel"
    }

    func close() {
        stopPlaying()
        removeKeyMonitor()
        closing.cancel()
        exactFetchCancel?.cancel()
        if !answered {
            answered = true
            onFinished?(confirmed, range, crop, skipRest)
        }
    }

    // MARK: - UI setup

    private func buildUI(video: VideoStreamInfo, screenHeight: CGFloat) {
        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 0
        root.translatesAutoresizingMaskIntoConstraints = false
        addSubview(root)
        NSLayoutConstraint.activate([
            root.leadingAnchor.constraint(equalTo: leadingAnchor),
            root.trailingAnchor.constraint(equalTo: trailingAnchor),
            root.topAnchor.constraint(equalTo: topAnchor),
            root.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])

        // Preview box
        previewBox.fillColor = Theme.previewBg
        previewBox.borderWidth = 0
        previewBox.cornerRadius = 8
        previewBox.wantsLayer = true
        previewBox.layer?.masksToBounds = true
        previewBox.translatesAutoresizingMaskIntoConstraints = false

        let initialHeight = isTall
            ? max(Self.widePreviewBox, min(Self.tallPreviewBox, screenHeight - Self.roomUnderTallPreview))
            : Self.widePreviewBox
        previewHeightConstraint = previewBox.heightAnchor.constraint(equalToConstant: initialHeight)
        previewHeightConstraint.isActive = true

        previewNote.textColor = NSColor(white: 1, alpha: 0.6)
        previewNote.font = .systemFont(ofSize: 13)
        previewNote.translatesAutoresizingMaskIntoConstraints = false
        previewBox.addSubview(previewNote)

        pictureLayer.wantsLayer = true
        pictureLayer.translatesAutoresizingMaskIntoConstraints = false
        previewBox.addSubview(pictureLayer)

        previewImageView.imageScaling = .scaleProportionallyUpOrDown
        previewImageView.imageAlignment = .alignCenter
        previewImageView.translatesAutoresizingMaskIntoConstraints = false
        pictureLayer.addSubview(previewImageView)

        cropper.aspect = CGFloat(video.shownAspect)
        cropper.videoWidth = videoWidth
        cropper.videoHeight = videoHeight
        cropper.translatesAutoresizingMaskIntoConstraints = false
        pictureLayer.addSubview(cropper)

        // Overlay buttons
        startHereButton.toolTip = "Start the part here (I)"
        playButton.toolTip = "Space plays and pauses. A click on the strip plays from there."
        endHereButton.toolTip = "End the part here (O)"

        let buttonRow = NSStackView(views: [startHereButton, playButton, endHereButton])
        buttonRow.orientation = .horizontal
        buttonRow.spacing = 4
        buttonRow.translatesAutoresizingMaskIntoConstraints = false
        previewBox.addSubview(buttonRow)

        previewLabelPill.fillColor = NSColor(white: 0, alpha: 0.7)
        previewLabelPill.borderWidth = 0
        previewLabelPill.cornerRadius = 6
        previewLabelPill.translatesAutoresizingMaskIntoConstraints = false
        previewLabel.textColor = .white
        previewLabel.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        previewLabel.translatesAutoresizingMaskIntoConstraints = false
        previewLabelPill.addSubview(previewLabel)
        previewBox.addSubview(previewLabelPill)

        NSLayoutConstraint.activate([
            previewNote.centerXAnchor.constraint(equalTo: previewBox.centerXAnchor),
            previewNote.centerYAnchor.constraint(equalTo: previewBox.centerYAnchor),

            pictureLayer.leadingAnchor.constraint(equalTo: previewBox.leadingAnchor),
            pictureLayer.trailingAnchor.constraint(equalTo: previewBox.trailingAnchor),
            pictureLayer.topAnchor.constraint(equalTo: previewBox.topAnchor),
            pictureLayer.bottomAnchor.constraint(equalTo: previewBox.bottomAnchor),

            previewImageView.leadingAnchor.constraint(equalTo: pictureLayer.leadingAnchor),
            previewImageView.trailingAnchor.constraint(equalTo: pictureLayer.trailingAnchor),
            previewImageView.topAnchor.constraint(equalTo: pictureLayer.topAnchor),
            previewImageView.bottomAnchor.constraint(equalTo: pictureLayer.bottomAnchor),

            cropper.leadingAnchor.constraint(equalTo: pictureLayer.leadingAnchor),
            cropper.trailingAnchor.constraint(equalTo: pictureLayer.trailingAnchor),
            cropper.topAnchor.constraint(equalTo: pictureLayer.topAnchor),
            cropper.bottomAnchor.constraint(equalTo: pictureLayer.bottomAnchor),

            buttonRow.centerXAnchor.constraint(equalTo: previewBox.centerXAnchor),
            buttonRow.bottomAnchor.constraint(equalTo: previewBox.bottomAnchor, constant: -8),

            previewLabel.leadingAnchor.constraint(equalTo: previewLabelPill.leadingAnchor, constant: 8),
            previewLabel.trailingAnchor.constraint(equalTo: previewLabelPill.trailingAnchor, constant: -8),
            previewLabel.topAnchor.constraint(equalTo: previewLabelPill.topAnchor, constant: 4),
            previewLabel.bottomAnchor.constraint(equalTo: previewLabelPill.bottomAnchor, constant: -4),

            previewLabelPill.leadingAnchor.constraint(equalTo: buttonRow.trailingAnchor, constant: 6),
            previewLabelPill.centerYAnchor.constraint(equalTo: buttonRow.centerYAnchor)
        ])

        root.addArrangedSubview(previewBox)
        previewBox.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true

        // Strip
        strip.translatesAutoresizingMaskIntoConstraints = false
        strip.heightAnchor.constraint(equalToConstant: 52).isActive = true
        strip.attach(selection)
        root.addArrangedSubview(strip)
        root.setCustomSpacing(12, after: previewBox)
        strip.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true

        // Time boxes + crop status row
        let startLbl = NSTextField(labelWithString: "Start")
        startLbl.textColor = Theme.ink
        startLbl.font = .systemFont(ofSize: 13)
        let endLbl = NSTextField(labelWithString: "End")
        endLbl.textColor = Theme.ink
        endLbl.font = .systemFont(ofSize: 13)

        for box in [startBox, endBox] {
            box.font = .monospacedDigitSystemFont(ofSize: 13, weight: .regular)
            box.delegate = self
            box.toolTip = "Up and Down step one frame. Hold Shift for one second."
            box.translatesAutoresizingMaskIntoConstraints = false
            box.widthAnchor.constraint(equalToConstant: 92).isActive = true
        }

        cropSizeText.font = .systemFont(ofSize: 12)
        cropSizeText.textColor = Theme.inkMuted
        cropSizeText.isHidden = true
        resetCropButton.isHidden = true

        let spacer1 = NSView()
        spacer1.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let timeRow = NSStackView(views: [startLbl, startBox, endLbl, endBox, spacer1, cropSizeText, resetCropButton])
        timeRow.orientation = .horizontal
        timeRow.alignment = .centerY
        timeRow.spacing = 8
        timeRow.setCustomSpacing(16, after: startBox)
        timeRow.translatesAutoresizingMaskIntoConstraints = false
        root.addArrangedSubview(timeRow)
        root.setCustomSpacing(10, after: strip)
        timeRow.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true

        // Play error note
        playNote.font = .systemFont(ofSize: 12)
        playNote.textColor = Theme.inkMuted
        playNote.isHidden = true
        root.addArrangedSubview(playNote)
        root.setCustomSpacing(6, after: timeRow)
        playNote.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true

        // Footer row
        keepsText.font = .systemFont(ofSize: 12)
        keepsText.textColor = Theme.inkMuted
        keepsText.lineBreakMode = .byTruncatingTail
        let spacer2 = NSView()
        spacer2.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let footerRow = NSStackView(views: [keepsText, spacer2, cancelButton, confirmButton])
        footerRow.orientation = .horizontal
        footerRow.alignment = .centerY
        footerRow.spacing = 8
        footerRow.translatesAutoresizingMaskIntoConstraints = false
        root.addArrangedSubview(footerRow)
        root.setCustomSpacing(12, after: playNote)
        footerRow.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true

        // Waiting row
        waitingText.font = .systemFont(ofSize: 12)
        waitingText.textColor = Theme.inkMuted
        let spacer3 = NSView()
        spacer3.setContentHuggingPriority(.defaultLow, for: .horizontal)
        waitingRow.orientation = .horizontal
        waitingRow.alignment = .centerY
        waitingRow.addArrangedSubview(waitingText)
        waitingRow.addArrangedSubview(spacer3)
        waitingRow.addArrangedSubview(skipAllButton)
        waitingRow.isHidden = true
        waitingRow.translatesAutoresizingMaskIntoConstraints = false
        root.addArrangedSubview(waitingRow)
        root.setCustomSpacing(10, after: footerRow)
        waitingRow.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true
    }

    private func wireEvents() {
        strip.onMoved = { [weak self] handle, settled in self?.onMoved(handle, settled: settled) }
        strip.onPicked = { [weak self] seconds in self?.playFrom(seconds) }

        cropper.onChanged = { [weak self] _ in self?.showCrop() }
        cropper.onZoomChanged = { [weak self] in self?.showZoom() }

        startHereButton.onClick = { [weak self] in self?.moveHere(.start) }
        playButton.onClick = { [weak self] in self?.playOrPause() }
        endHereButton.onClick = { [weak self] in self?.moveHere(.end) }
        resetCropButton.onClick = { [weak self] in self?.cropper.reset() }
        cancelButton.onClick = { [weak self] in self?.close() }
        confirmButton.onClick = { [weak self] in self?.confirm() }
        skipAllButton.onClick = { [weak self] in
            guard let self = self else { return }
            if !self.answered { self.skipRest = true }
            self.close()
        }
    }

    // MARK: - Cropping

    private var keptRect: PixelRect? { cropper.area.in(width: videoWidth, height: videoHeight) }
    private var isCropped: Bool { keptRect != nil }

    private func showCrop() {
        if let kept = keptRect {
            cropSizeText.stringValue = "Cropped to \(kept.width) × \(kept.height)"
            cropSizeText.isHidden = false
            resetCropButton.isHidden = false
        } else {
            cropSizeText.stringValue = ""
            cropSizeText.isHidden = true
            resetCropButton.isHidden = true
        }
        showKeeps()
        showWhatConfirmDoes()
    }

    private func showKeeps() {
        let whole = Format.timecode(selection.duration, decimals: 1)
        if !selection.isWholeVideo {
            keepsText.stringValue = "Keeps \(Format.timecode(selection.length, decimals: 1)) of \(whole)"
        } else if isCropped {
            keepsText.stringValue = "Keeps the whole length (\(whole))"
        } else {
            keepsText.stringValue = "Keeps the whole video (\(whole))"
        }
    }

    private func showWhatConfirmDoes() {
        let trimmed = willTrim()
        if trimmed && isCropped {
            confirmButton.title = "Trim, crop and compress"
        } else if trimmed {
            confirmButton.title = "Trim and compress"
        } else if isCropped {
            confirmButton.title = "Crop and compress"
        } else {
            confirmButton.title = "Compress"
        }
    }

    private func willTrim() -> Bool {
        let start = Format.parseTimecode(startBox.stringValue) ?? selection.start
        let end = Format.parseTimecode(endBox.stringValue) ?? selection.end
        let rs = (start * 1000.0).rounded() / 1000.0
        let re = (end * 1000.0).rounded() / 1000.0
        return rs > 0 || re < selection.duration
    }

    private func showZoom() {
        let zoom = cropper.zoom
        if zoom > 1 {
            let at = cropper.zoomedAt
            var t = CATransform3DIdentity
            t = CATransform3DTranslate(t, at.x, at.y, 0)
            t = CATransform3DScale(t, zoom, zoom, 1)
            t = CATransform3DTranslate(t, -at.x, -at.y, 0)
            pictureLayer.layer?.transform = t
            sharpen()
        } else {
            pictureLayer.layer?.transform = CATransform3DIdentity
        }
    }

    // MARK: - Time inputs & keyboard

    private func onMoved(_ handle: TrimHandle, settled: Bool) {
        stopPlaying()
        parkFor(handle)
        showTimes()
        showLabel(handle)
        showPlayState()
        want(handle, exact: settled)
    }

    private func showTimes() {
        startBox.stringValue = Format.timecode(selection.start)
        endBox.stringValue = Format.timecode(selection.end)
        showKeeps()
        showWhatConfirmDoes()
        strip.refresh()
    }

    private func showLabel(_ handle: TrimHandle) {
        previewLabel.stringValue = (handle == .start ? "Start" : "End") + " · " + Format.timecode(selection[handle])
    }

    private func step(_ handle: TrimHandle, direction: Int, bySecond: Bool) {
        if bySecond {
            selection.move(handle, to: selection[handle] + Double(direction))
        } else {
            selection.nudge(handle, frames: direction)
        }
        onMoved(handle, settled: true)
    }

    private func handleOf(_ box: NSTextField) -> TrimHandle {
        box === startBox ? .start : .end
    }

    private func takeIn(_ box: NSTextField) {
        let handle = handleOf(box)
        let current = Format.timecode(selection[handle])
        if box.stringValue == current { return }
        if let seconds = Format.parseTimecode(box.stringValue) {
            selection.move(handle, to: seconds)
            onMoved(handle, settled: true)
        } else {
            box.stringValue = current
        }
    }

    func controlTextDidChange(_ obj: Notification) {
        showWhatConfirmDoes()
    }

    func controlTextDidEndEditing(_ obj: Notification) {
        if let box = obj.object as? NSTextField, (box === startBox || box === endBox) {
            takeIn(box)
        }
    }

    private func installKeyMonitor() {
        guard keyMonitor == nil else { return }
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self = self, event.window === self.window else { return event }
            return self.handleKeyDown(event) ? nil : event
        }
    }

    private func removeKeyMonitor() {
        if let m = keyMonitor {
            NSEvent.removeMonitor(m)
            keyMonitor = nil
        }
    }

    private func focusedTimeBox() -> NSTextField? {
        guard let responder = window?.firstResponder else { return nil }
        if responder === startBox || responder === startBox.currentEditor() { return startBox }
        if responder === endBox || responder === endBox.currentEditor() { return endBox }
        return nil
    }

    private func isOtherTextFieldFocused() -> Bool {
        guard let responder = window?.firstResponder else { return false }
        if responder === startBox || responder === startBox.currentEditor() ||
           responder === endBox || responder === endBox.currentEditor() {
            return false
        }
        return responder is NSTextView
    }

    private func handleKeyDown(_ event: NSEvent) -> Bool {
        if let box = focusedTimeBox() {
            let bySecond = event.modifierFlags.contains(.shift)
            switch event.keyCode {
            case 36, 76: // Return / Enter
                takeIn(box)
                box.selectText(nil)
                return true
            case 53: // Escape
                let current = Format.timecode(selection[handleOf(box)])
                if box.stringValue != current {
                    box.stringValue = current
                    box.selectText(nil)
                    return true
                }
                close()
                return true
            case 126: // Up
                takeIn(box)
                step(handleOf(box), direction: 1, bySecond: bySecond)
                return true
            case 125: // Down
                takeIn(box)
                step(handleOf(box), direction: -1, bySecond: bySecond)
                return true
            case 49: // Space
                if !event.isARepeat { playOrPause() }
                return true
            case 34: // I
                if !event.isARepeat { moveHere(.start) }
                return true
            case 31: // O
                if !event.isARepeat { moveHere(.end) }
                return true
            default:
                return false
            }
        }

        if isOtherTextFieldFocused() || event.isARepeat { return false }

        switch event.keyCode {
        case 36, 76: confirm(); return true
        case 53: close(); return true
        case 49: playOrPause(); return true
        case 34: moveHere(.start); return true
        case 31: moveHere(.end); return true
        default: return false
        }
    }

    private func confirm() {
        guard !answered else { return }
        takeIn(startBox)
        takeIn(endBox)
        range = selection.toRange(fileSeconds: fileSeconds)
        crop = isCropped ? cropper.area : nil
        confirmed = true
        close()
    }

    // MARK: - Still pictures & strip

    private func start() {
        guard !started else { return }
        started = true
        want(.start, exact: true)
        loadStrip()
    }

    private func want(_ handle: TrimHandle, exact: Bool) {
        ask(FetchRequest(
            seconds: selection.previewTime(handle),
            exact: exact,
            before: handle == .end ? selection.end : nil
        ))
    }

    private func ask(_ rawRequest: FetchRequest) {
        guard started, !closing.isCancelled else { return }
        var request = rawRequest
        if request.exact && cropper.zoom > 1 {
            let scale = window?.backingScaleFactor ?? 2.0
            request.height = Self.dots(points: cropper.pictureRect.height * cropper.zoom, scale: scale)
        }
        wanted = request
        asked = request
        exactFetchCancel?.cancel()
        if !fetching { fetchPreviews() }
    }

    private func sharpen() {
        guard !player.isPlaying else { return }
        if let paused = pausedAt {
            ask(FetchRequest(seconds: selection.frameShown(at: paused, picturesPerSecond: player.framesPerSecond), exact: true, pausedAt: paused))
        } else if let prev = asked {
            ask(FetchRequest(seconds: prev.seconds, exact: true, before: prev.before))
        }
    }

    private func fetchPreviews() {
        fetching = true
        fetchNextPreview()
    }

    private func fetchNextPreview() {
        guard let request = wanted, !closing.isCancelled else {
            fetching = false
            return
        }
        wanted = nil
        let token = CancelToken()
        closing.onCancel { token.cancel() }
        exactFetchCancel = request.exact ? token : nil

        let full = isTall ? Self.tallPreviewHeight : Self.previewHeight
        let targetHeight = request.exact ? max(full, request.height) : full / 2
        let grabber = self.grabber
        let frameSeconds = selection.frameSeconds

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var secs = request.seconds
            if request.exact, let end = request.before,
               let last = grabber.lastFrameBefore(end, cancel: token) {
                secs = last
            }
            var step = frameSeconds
            var img: NSImage? = nil
            var finalAt = secs
            for tries in 0...Self.looksBack {
                if token.isCancelled { break }
                finalAt = secs
                if let data = try? grabber.grab(seconds: finalAt, height: targetHeight, exact: request.exact, cancel: token),
                   let decoded = NSImage(data: data) {
                    img = decoded
                    break
                }
                if !request.exact || tries == Self.looksBack || secs <= 0 { break }
                secs = max(0, secs - step)
                step *= 2
            }

            DispatchQueue.main.async {
                guard let self = self else { return }
                self.exactFetchCancel = nil
                if !token.isCancelled {
                    self.showStill(image: img, seconds: finalAt, pausedAt: request.pausedAt)
                }
                self.fetchNextPreview()
            }
        }
    }

    private func showStill(image: NSImage?, seconds: Double, pausedAt reqPausedAt: Double?) {
        guard !closing.isCancelled, !player.isPlaying, self.pausedAt == reqPausedAt else { return }
        if let img = image {
            isShowingItMove = false
            previewImageView.image = img
            previewNote.isHidden = true
            shownSeconds = seconds
        } else if previewImageView.image == nil {
            previewNote.stringValue = "No picture to show for this video."
        }
    }

    private func loadStrip() {
        let duration = selection.duration
        fillStrip(exact: false) { [weak self] in
            guard let self = self, !self.closing.isCancelled else { return }
            if duration <= Self.exactStripUpToSeconds {
                self.fillStrip(exact: true, completion: {})
            }
        }
    }

    private func fillStrip(exact: Bool, completion: @escaping () -> Void) {
        let token = closing
        let grabber = self.grabber
        let duration = selection.duration
        let sem = DispatchSemaphore(value: Self.stripAtOnce)
        let group = DispatchGroup()

        for cell in 0..<TrimStripView.cells {
            group.enter()
            DispatchQueue.global(qos: .utility).async { [weak self] in
                sem.wait()
                defer {
                    sem.signal()
                    group.leave()
                }
                guard !token.isCancelled else { return }
                let secs = (Double(cell) + 0.5) / Double(TrimStripView.cells) * duration
                guard let data = try? grabber.grab(seconds: secs, height: Self.stripHeight, exact: exact, cancel: token),
                      let img = NSImage(data: data) else { return }
                DispatchQueue.main.async {
                    guard let self = self, !token.isCancelled else { return }
                    self.strip.setPicture(cell: cell, image: img)
                }
            }
        }
        group.notify(queue: .main, execute: completion)
    }

    // MARK: - Live playback

    private func moveHere(_ handle: TrimHandle) {
        let shown = isShowingItMove ? shownSeconds : pausedAt
        let line = playhead
        takeIn(startBox)
        takeIn(endBox)

        if let shown = shown {
            selection.moveOntoShown(handle, seconds: shown, picturesPerSecond: player.framesPerSecond)
        } else {
            selection.moveOnto(handle, seconds: line)
        }

        if handle == .start && player.isPlaying {
            showTimes()
            return
        }
        onMoved(handle, settled: true)
    }

    private func playOrPause() {
        if player.isPlaying {
            let heldThere = isShowingItMove && shownSeconds == playingFrom
            let at = (isShowingItMove || heldThere) ? shownSeconds : nil
            stopPlaying()
            if let at = at {
                pausedAt = at
                park(at)
                if cropper.zoom > 1 { sharpen() }
            }
            showPlayState()
            return
        }
        takeIn(startBox)
        takeIn(endBox)
        playFrom(playhead)
    }

    private func park(_ seconds: Double) {
        playhead = seconds
        strip.position = seconds
    }

    private func parkFor(_ handle: TrimHandle) {
        park(handle == .end ? max(selection.start, selection.end - Self.endRunIn) : selection.start)
    }

    private func playFrom(_ seconds: Double) {
        stopPlaying()
        guard !closing.isCancelled else { return }
        playNote.isHidden = true

        let until = selection.end >= selection.duration ? max(selection.end, fileSeconds) : selection.end
        playingFrom = max(0, min(seconds, until - selection.minLength))
        playhead = playingFrom

        let scale = window?.backingScaleFactor ?? 2.0
        let pic = cropper.pictureRect
        let w = Self.dots(points: pic.isEmpty ? previewBox.bounds.width : pic.width, scale: scale)
        let h = Self.dots(points: pic.isEmpty ? previewBox.bounds.height : pic.height, scale: scale)

        player.play(from: playingFrom, length: until - playingFrom, width: w, height: h, toneMap: grabber.toneMaps)
        playbackTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
            self?.showWhatIsDue()
        }
        showPlayState()
    }

    private func showWhatIsDue() {
        if let bytes = player.nextPicture(),
           let img = Self.imageFromBgr0(bytes: bytes, width: player.width, height: player.height) {
            previewImageView.image = img
            previewNote.isHidden = true
            isShowingItMove = true
            shownSeconds = playingFrom + player.seconds
            strip.position = shownSeconds
            showPlayState()
        }

        if player.hasFailed {
            stopPlaying()
            playNote.isHidden = false
        } else if player.hasEnded {
            playhead = selection.start
            stopPlaying()
            showLabel(.end)
            want(.end, exact: true)
        }
    }

    private func stopPlaying() {
        pausedAt = nil
        isShowingItMove = false
        playbackTimer?.invalidate()
        playbackTimer = nil
        if player.isPlaying {
            player.stop()
        }
        strip.position = playhead
        showPlayState()
    }

    private func showPlayState() {
        playButton.title = player.isPlaying ? "❚❚ Pause" : "▶ Play"
        if isShowingItMove {
            previewLabel.stringValue = "Playing · " + Format.timecode(shownSeconds ?? 0)
        } else if let paused = pausedAt {
            previewLabel.stringValue = "Paused · " + Format.timecode(paused)
        }
    }

    private static func dots(points: CGFloat, scale: CGFloat) -> Int {
        max(2, Int(points * min(scale, mostDotsToAPoint) / 2.0) * 2)
    }

    private static func imageFromBgr0(bytes: [UInt8], width: Int, height: Int) -> NSImage? {
        let data = Data(bytes)
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let bitmapInfo = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        guard let cg = CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        ) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: width, height: height))
    }
}
