import AppKit
import UniformTypeIdentifiers
import FlyweightCore

/// Drag-and-drop container that routes drops anywhere in the window to compress,
/// except when dropped directly over the "Trim or crop first" zone.
final class DropRootView: FlippedView {
    weak var dropZone: DropZoneView?
    weak var trimZone: DropZoneView?
    var isTrimming: () -> Bool = { false }
    var onDropFiles: (([String], Bool) -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) { fatalError() }

    private func isOverTrim(_ sender: NSDraggingInfo) -> Bool {
        guard let tz = trimZone, !tz.isHiddenOrHasHiddenAncestor else { return false }
        let pt = tz.convert(sender.draggingLocation, from: nil)
        return tz.bounds.contains(pt)
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        updateHighlight(sender)
        return .copy
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
        updateHighlight(sender)
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        clearHighlights()
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        let onTrim = isOverTrim(sender)
        clearHighlights()
        guard let urls = sender.draggingPasteboard.readObjects(
            forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]
        ) as? [URL], !urls.isEmpty else { return false }
        onDropFiles?(urls.map { $0.path }, onTrim)
        return true
    }

    private func updateHighlight(_ sender: NSDraggingInfo) {
        let overTrim = isOverTrim(sender)
        dropZone?.isDropHighlighted = !overTrim && !isTrimming()
        trimZone?.isDropHighlighted = overTrim
    }

    private func clearHighlights() {
        dropZone?.isDropHighlighted = false
        trimZone?.isDropHighlighted = false
    }
}

/// Queue row UI bound to one JobViewModel.
final class JobRowView: SurfaceBox {
    let job: JobViewModel
    private let titleLabel = NSTextField(labelWithString: "")
    private let statusLabel = NSTextField(wrappingLabelWithString: "")
    private let progressBar = NSProgressIndicator()
    private let showFileButton = StyledButton(title: "Show in Finder", style: .link)
    private let detailsButton = StyledButton(title: "Details", style: .link)
    private let cancelButton = StyledButton(title: "×", style: .iconClose)

    var onShowDetails: ((String) -> Void)?

    init(job: JobViewModel) {
        self.job = job
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        cornerRadius = 8
        fillColor = Theme.surface
        borderColor = Theme.line
        borderWidth = 1

        titleLabel.stringValue = job.label
        titleLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        titleLabel.textColor = Theme.ink
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.toolTip = job.inputPath

        statusLabel.font = .systemFont(ofSize: 12)
        statusLabel.textColor = Theme.inkMuted

        progressBar.style = .bar
        progressBar.isIndeterminate = false
        progressBar.minValue = 0
        progressBar.maxValue = 100
        progressBar.controlSize = .small

        let leftStack = NSStackView(views: [titleLabel, statusLabel, progressBar])
        leftStack.orientation = .vertical
        leftStack.alignment = .leading
        leftStack.spacing = 3
        leftStack.translatesAutoresizingMaskIntoConstraints = false
        progressBar.widthAnchor.constraint(equalTo: leftStack.widthAnchor).isActive = true

        cancelButton.toolTip = "Cancel"
        let rightStack = NSStackView(views: [showFileButton, detailsButton, cancelButton])
        rightStack.orientation = .horizontal
        rightStack.alignment = .centerY
        rightStack.spacing = 8
        rightStack.translatesAutoresizingMaskIntoConstraints = false

        let row = NSStackView(views: [leftStack, rightStack])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 10
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)

        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 11),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -11),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 8),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8)
        ])

        showFileButton.onClick = { [weak self] in
            guard let path = self?.job.resultPath else { return }
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
        }
        detailsButton.onClick = { [weak self] in
            if let details = self?.job.details { self?.onShowDetails?(details) }
        }
        cancelButton.onClick = { [weak self] in self?.job.cancel() }

        job.onChange = { [weak self] in self?.refresh() }
        refresh()
    }

    required init?(coder: NSCoder) { fatalError() }

    func refresh() {
        statusLabel.stringValue = job.status
        statusLabel.textColor = job.failed ? Theme.danger : Theme.inkMuted
        progressBar.doubleValue = job.percent
        progressBar.isHidden = !job.isRunning
        showFileButton.isHidden = !job.canShowFile
        detailsButton.isHidden = !job.hasDetails
        cancelButton.isHidden = !job.canCancel
    }
}

/// Complete native AppKit main window mirroring Windows MainWindow.xaml.cs & MainWindow.Trim.cs.
final class MainWindowController: NSWindowController, NSWindowDelegate, NSTextFieldDelegate {
    private static let autoCloseSeconds = 8
    private static let stayOnTopSeconds: TimeInterval = 4
    private static let maxQualityAv1 = 63
    private static let maxQualityOther = 51
    private static let minQuality = 10
    private static let fullWindowMinWidth: CGFloat = 480
    private static let fullWindowMinHeight: CGFloat = 300
    private static let wideLayoutWidth: CGFloat = 920
    private static let sidePanelWidth: CGFloat = 460
    private static let trimWidth: CGFloat = 592

    private let settings: AppSettings
    private let settingsPath: String
    private var tools: FFmpegTools?
    private var compressor: Compressor?
    private let onPresetsChanged: ((AppSettings) -> Void)?

    private var jobs: [JobViewModel] = []
    private var jobRows: [JobRowView] = []
    private var isCompact = false
    private var isQueueRunning = false
    private var isLoadingLevel = false
    private var closeWhenQueueStops = false
    private var autoCloseSecondsLeft = 0
    private var deleteArmed = false
    private var isClosed = false

    private var toTrim: [String] = []
    private var isAskingTrim = false
    private var openTrim: TrimPanelView?
    private var beforeTrimCompact = false
    private var beforeTrimWidth: CGFloat = 480
    private var beforeTrimTitle = "Flyweight"

    private var autoCloseTimer: Timer?
    private var stayOnTopTimer: Timer?

    // Layout & controls
    private let scrollView = NSScrollView()
    private let dropRoot = DropRootView()
    private let pageStack = NSStackView()
    private let mainColumn = NSStackView()
    private let sideSlot = NSStackView()
    private var sideWidthConstraint: NSLayoutConstraint!

    private let missingBanner = SurfaceBox()
    private let missingDetail = NSTextField(wrappingLabelWithString: "It's the free engine that does the compressing. Install via Homebrew, then click Check again.")
    private let installBrewButton = StyledButton(title: "Install with Homebrew", style: .primary)
    private let recheckToolsButton = StyledButton(title: "Check again", style: .link)

    private let mainControls = NSStackView()
    private let trimSlot = NSStackView()
    private let dropZonesRow = NSStackView()
    private let dropZone = DropZoneView(symbol: "↓", title: "Drop videos here", subtitle: "or click to choose files", titleSize: 16)
    private let trimZone = DropZoneView(symbol: "✂", title: "Trim or crop first", subtitle: "drop or click", titleSize: 14)
    private let dropHint = NSTextField(labelWithString: "That doesn't look like a video, so nothing was added.")

    private let lightCard = LevelCardView(title: "Light", caption: "Full resolution")
    private let balancedCard = LevelCardView(title: "Balanced", caption: "Up to 1080p")
    private let maximumCard = LevelCardView(title: "Maximum", caption: "720p, 30 fps")
    private let customCardsContainer = NSStackView()
    private var customCardViews: [(String, LevelCardView)] = []

    private let levelSummary = NSTextField(wrappingLabelWithString: "")
    private let advancedToggle = StyledButton(title: "▸ Advanced options", style: .link)
    private let resetButton = StyledButton(title: "Reset this level", style: .link)
    private let deletePresetButton = StyledButton(title: "Delete this preset", style: .link)
    private let newPresetButton = StyledButton(title: "+ New preset", style: .link)
    private var advancedExpanded = false
    private var lastBuiltInMenuStamp = ""

    private let stackedSlot = NSStackView()
    private let advancedPanel = SurfaceBox()
    private let presetNameRow = NSStackView()
    private let presetNameBox = NSTextField()
    private let codecPopup = NSPopUpButton()
    private let encoderPopup = NSPopUpButton()
    private let qualitySlider = NSSlider()
    private let qualityValueLabel = NSTextField(labelWithString: "34")
    private let resolutionPopup = NSPopUpButton()
    private let frameRatePopup = NSPopUpButton()
    private let audioPopup = NSPopUpButton()
    private let targetSizeBox = NSTextField()
    private let extraArgsBox = NSTextField()
    private let outputFolderText = NSTextField(labelWithString: "Same folder as the original")
    private let outputFolderClear = StyledButton(title: "Clear", style: .link)
    private let outputFolderChange = StyledButton(title: "Change…", style: .link)

    private let trimNote = NSTextField(labelWithString: "")
    private let queueArea = NSStackView()
    private let queueListStack = NSStackView()
    private let closingNote = NSTextField(labelWithString: "")

    private let codecValues: [VideoCodec] = [.hevc, .h264, .av1]
    private let encoderValues: [EncoderChoice] = [.auto, .cpu]
    private let resolutionValues = [0, 2160, 1440, 1080, 720, 480, 360]
    private let frameRateValues = [0, 60, 30, 24]
    private let audioValues = [LevelSettings.audioKeep, 192, 128, 96, 64, LevelSettings.audioRemove]

    init(settings: AppSettings, settingsPath: String, tools: FFmpegTools?, compact: Bool, onPresetsChanged: ((AppSettings) -> Void)?) {
        self.settings = settings
        self.settingsPath = settingsPath
        self.onPresetsChanged = onPresetsChanged

        let style: NSWindow.StyleMask = compact
            ? [.titled, .closable, .miniaturizable]
            : [.titled, .closable, .miniaturizable, .resizable]
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: Self.fullWindowMinWidth, height: 420),
            styleMask: style,
            backing: .buffered,
            defer: false
        )
        win.title = "Flyweight"
        win.backgroundColor = Theme.bg
        win.minSize = NSSize(width: Self.fullWindowMinWidth, height: Self.fullWindowMinHeight)
        win.isReleasedWhenClosed = false

        super.init(window: win)
        win.delegate = self

        isLoadingLevel = true
        buildUI()
        fillOptions()
        rebuildCustomCards()
        syncCards()
        isLoadingLevel = false
        lastBuiltInMenuStamp = builtInMenuStamp()
        loadLevelIntoPanel()
        refreshOutputFolder()

        setCompact(compact)
        if !compact {
            restoreWidth()
            fitHeightToContent()
            win.center()
        } else {
            fitHeightToContent()
            placeCompactWindow()
        }
        setTools(tools)
    }

    required init?(coder: NSCoder) { fatalError() }

    private var currentLevel: LevelSettings { settings.selected }
    private var currentCustom: CustomPreset? { settings.findCustom(settings.selectedCustomId) }
    private var isTrimming: Bool { openTrim != nil }

    // MARK: - Requests

    func showInitial(compact: Bool, cli: CliArgs) {
        if compact && cli.trim {
            trimFirst(cli.files)
            return
        }
        if compact {
            addPaths(cli.files, level: cli.level, presetId: cli.presetId)
            showWithoutTakingFocus()
        } else {
            window?.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    func handleRequest(_ request: CliArgs) {
        if !request.files.isEmpty && request.trim {
            trimFirst(request.files)
            return
        }
        if !request.files.isEmpty {
            addPaths(request.files, level: request.level, presetId: request.presetId)
            showWithoutTakingFocus()
            return
        }
        if isTrimming { beforeTrimCompact = false }
        setCompact(false)
        window?.deminiaturize(nil)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func showWithoutTakingFocus() {
        guard let win = window, !win.isMiniaturized else { return }
        win.level = .floating
        win.orderFrontRegardless()
        stayOnTopTimer?.invalidate()
        stayOnTopTimer = Timer.scheduledTimer(withTimeInterval: Self.stayOnTopSeconds, repeats: false) { [weak self] _ in
            self?.window?.level = .normal
        }
    }

    func addPaths(_ paths: [String], level: LevelId?, presetId: String? = nil) {
        let files = VideoFiles.expand(paths)
        if files.isEmpty {
            showNothingAdded()
            return
        }
        dropHint.isHidden = true
        let chosen = settings.findCustom(presetId)?.settings ?? (level != nil ? settings.get(level!) : settings.selected)
        for file in files {
            let job = JobViewModel(path: file, settings: chosen)
            appendJob(job)
        }
        fitHeightToContent()
        runQueue()
    }

    private func appendJob(_ job: JobViewModel) {
        jobs.append(job)
        let row = JobRowView(job: job)
        row.onShowDetails = { [weak self] details in
            let alert = NSAlert()
            alert.messageText = "What ffmpeg said"
            alert.informativeText = details
            alert.alertStyle = .informational
            if let win = self?.window { alert.beginSheetModal(for: win) } else { alert.runModal() }
        }
        jobRows.append(row)
        queueListStack.addArrangedSubview(row)
        row.widthAnchor.constraint(equalTo: queueListStack.widthAnchor).isActive = true
        queueArea.isHidden = jobs.isEmpty
    }

    // MARK: - Queue execution

    private func runQueue() {
        guard !isQueueRunning, let compressor = compressor else { return }
        isQueueRunning = true
        stopAutoClose()
        runNextJob(with: compressor)
    }

    private func runNextJob(with compressor: Compressor) {
        guard let current = jobs.first(where: { !$0.isFinished }) else {
            isQueueRunning = false
            NSApp.dockTile.badgeLabel = nil
            onQueueStopped()
            return
        }

        current.markStarted()
        updateDockBadge()
        let folder = settings.outputFolder

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let result = compressor.run(
                input: current.inputPath,
                settings: current.settings,
                outputFolder: folder,
                progress: { p in
                    DispatchQueue.main.async {
                        current.apply(progress: p)
                        self?.updateDockBadge()
                    }
                },
                cancel: current.cancelToken,
                trim: current.trim,
                crop: current.crop
            )
            DispatchQueue.main.async {
                guard let self = self else { return }
                current.apply(result: result)
                self.updateDockBadge()
                self.runNextJob(with: compressor)
            }
        }
    }

    private func updateDockBadge() {
        guard isQueueRunning, !jobs.isEmpty else {
            NSApp.dockTile.badgeLabel = nil
            return
        }
        let sum = jobs.reduce(0.0) { $0 + ($1.isFinished ? 100.0 : $1.percent) }
        let pct = Int((sum / Double(jobs.count)).rounded())
        NSApp.dockTile.badgeLabel = "\(pct)%"
    }

    private func onQueueStopped() {
        if closeWhenQueueStops {
            window?.close()
        } else if isCompact && !isAskingTrim && toTrim.isEmpty && jobs.allSatisfy({ !$0.failed }) {
            startAutoClose()
        }
    }

    private func startAutoClose() {
        autoCloseSecondsLeft = Self.autoCloseSeconds
        showClosingNote()
        autoCloseTimer?.invalidate()
        autoCloseTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            guard let self = self, let win = self.window else { return }
            let hovered = win.frame.contains(NSEvent.mouseLocation)
            self.autoCloseSecondsLeft = hovered ? Self.autoCloseSeconds : self.autoCloseSecondsLeft - 1
            if self.autoCloseSecondsLeft <= 0 {
                self.autoCloseTimer?.invalidate()
                win.close()
                return
            }
            self.showClosingNote()
        }
    }

    private func stopAutoClose() {
        autoCloseTimer?.invalidate()
        autoCloseTimer = nil
        closingNote.isHidden = true
    }

    private func showClosingNote() {
        closingNote.stringValue = "All done. Closing in \(autoCloseSecondsLeft)s."
        closingNote.isHidden = false
        fitHeightToContent()
    }

    // MARK: - Trim flow

    func trimFirst(_ paths: [String]) {
        let files = VideoFiles.expand(paths)
        if files.isEmpty {
            showNothingAdded()
            return
        }
        dropHint.isHidden = true
        toTrim.append(contentsOf: files)
        stopAutoClose()
        showHowManyWait()
        if tools == nil {
            window?.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        DispatchQueue.main.async { [weak self] in self?.askAboutTrims() }
    }

    private func askAboutTrims() {
        guard !isAskingTrim, let compressor = compressor, let tools = tools else { return }
        isAskingTrim = true
        askNextTrim(compressor: compressor, tools: tools)
    }

    private func askNextTrim(compressor: Compressor, tools: FFmpegTools) {
        guard !isClosed, !toTrim.isEmpty else {
            isAskingTrim = false
            afterTrimsAnswered()
            return
        }

        let file = toTrim.removeFirst()
        trimNote.stringValue = "Opening \(URL(fileURLWithPath: file).lastPathComponent)…"
        trimNote.isHidden = false
        fitHeightToContent()

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let probeResult: Result<MediaInfo, Error>
            do {
                probeResult = .success(try compressor.probeVideo(file))
            } catch {
                probeResult = .failure(error)
            }

            DispatchQueue.main.async {
                guard let self = self, !self.isClosed else { return }
                self.trimNote.isHidden = true

                switch probeResult {
                case .failure(let err):
                    let msg = (err as? CompressionError)?.message ?? "Something went wrong with this video."
                    let det = (err as? CompressionError)?.details ?? err.localizedDescription
                    let job = JobViewModel(path: file, settings: self.settings.selected)
                    job.apply(result: CompressionResult(outcome: .failed, message: msg, details: det))
                    self.appendJob(job)
                    self.fitHeightToContent()
                    self.askNextTrim(compressor: compressor, tools: tools)

                case .success(let media):
                    if media.pictureSeconds <= 0 {
                        let job = JobViewModel(path: file, settings: self.settings.selected)
                        job.apply(result: CompressionResult(
                            outcome: .failed,
                            message: "This video doesn't say how long it is, so it can't be trimmed or cropped here. Dropped on the main area, it can still be compressed."
                        ))
                        self.appendJob(job)
                        self.fitHeightToContent()
                        self.askNextTrim(compressor: compressor, tools: tools)
                        return
                    }

                    let screenH = self.window?.screen?.visibleFrame.height ?? NSScreen.main?.visibleFrame.height ?? 900
                    let panel = TrimPanelView(path: file, media: media, tools: tools, screenHeight: screenH)
                    panel.onFinished = { [weak self] confirmed, range, crop, skipRest in
                        guard let self = self, !self.isClosed else { return }
                        self.openTrim = nil
                        if skipRest { self.toTrim.removeAll() }
                        if confirmed {
                            self.appendJob(JobViewModel(path: file, settings: self.settings.selected, trim: range, crop: crop))
                            self.runQueue()
                        }
                        self.askNextTrim(compressor: compressor, tools: tools)
                    }
                    self.putUpTrim(panel)
                }
            }
        }
    }

    private func putUpTrim(_ panel: TrimPanelView) {
        if openTrim == nil {
            beforeTrimCompact = isCompact
            beforeTrimTitle = window?.title ?? "Flyweight"
            beforeTrimWidth = window?.frame.width ?? Self.fullWindowMinWidth
            if isCompact { setCompact(false) }
            dropZonesRow.isHidden = true
            trimSlot.isHidden = false
            let needed = advancedExpanded ? Self.trimWidth + Self.sidePanelWidth : Self.trimWidth
            if let win = window {
                let targetW = max(win.frame.width, min(needed, (win.screen?.visibleFrame.width ?? 1440) - 32))
                setWindowWidth(targetW)
            }
        }
        for sub in trimSlot.arrangedSubviews {
            trimSlot.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        openTrim = panel
        trimSlot.addArrangedSubview(panel)
        panel.widthAnchor.constraint(equalTo: trimSlot.widthAnchor).isActive = true
        showHowManyWait()
        arrangeForWidth()
        fitHeightToContent()
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func afterTrimsAnswered() {
        guard !isClosed else { return }
        for sub in trimSlot.arrangedSubviews {
            trimSlot.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        trimSlot.isHidden = true
        dropZonesRow.isHidden = false
        window?.title = beforeTrimTitle

        if beforeTrimCompact {
            setCompact(true)
            fitHeightToContent()
            placeCompactWindow()
            if jobs.isEmpty {
                window?.close()
                return
            }
            showWithoutTakingFocus()
        } else {
            setWindowWidth(beforeTrimWidth)
            arrangeForWidth()
            fitHeightToContent()
        }
        if !isQueueRunning { onQueueStopped() }
    }

    private func showHowManyWait() {
        guard let trim = openTrim else { return }
        let waiting = toTrim.count
        trim.showWaiting(waiting)
        let more = waiting > 0 ? " · \(waiting) more after this" : ""
        window?.title = "\(beforeTrimTitle) · trimming \(trim.fileName)\(more)"
    }

    // MARK: - ffmpeg tools

    func setTools(_ newTools: FFmpegTools?) {
        tools = newTools
        compressor = newTools.map { Compressor(tools: $0) }
        missingBanner.isHidden = newTools != nil
        fitHeightToContent()
        if newTools != nil && !jobs.isEmpty { runQueue() }
        if newTools != nil && !toTrim.isEmpty { askAboutTrims() }
    }

    private func installWithHomebrew() {
        let script = "tell application \"Terminal\" to do script \"brew install ffmpeg\""
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        proc.arguments = ["-e", script]
        try? proc.run()
        missingDetail.stringValue = "Opened Terminal to run 'brew install ffmpeg'. Click Check again once it finishes."
    }

    // MARK: - Window lifecycle & layout

    func windowDidResize(_ notification: Notification) {
        arrangeForWidth()
        if isCompact { placeCompactWindow() }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        rememberWidth()
        let unfinished = jobs.filter { !$0.isFinished }
        if unfinished.isEmpty { return true }

        let alert = NSAlert()
        alert.messageText = "Stop compressing and close?"
        alert.informativeText = "Your original videos aren't affected."
        alert.addButton(withTitle: "Stop and close")
        alert.addButton(withTitle: "Keep going")
        if alert.runModal() != .alertFirstButtonReturn { return false }

        for job in unfinished { job.cancel() }
        if isQueueRunning {
            closeWhenQueueStops = true
            return false
        }
        return true
    }

    func windowWillClose(_ notification: Notification) {
        isClosed = true
        autoCloseTimer?.invalidate()
        stayOnTopTimer?.invalidate()
        toTrim.removeAll()
        openTrim?.close()
        ChildProcessGuard.killAll()
    }

    private func setCompact(_ compact: Bool) {
        isCompact = compact
        mainControls.isHidden = compact
        if compact {
            window?.styleMask.remove(.resizable)
            setWindowWidth(Self.fullWindowMinWidth)
            placeCompactWindow()
        } else {
            window?.styleMask.insert(.resizable)
            stopAutoClose()
            stayOnTopTimer?.invalidate()
            window?.level = .normal
        }
        arrangeForWidth()
    }

    private func restoreWidth() {
        let screenW = Double(NSScreen.main?.visibleFrame.width ?? 1440)
        if let w = WindowSizing.width(saved: settings.windowWidth, min: Double(Self.fullWindowMinWidth), screen: screenW) {
            setWindowWidth(CGFloat(w))
        }
    }

    private func rememberWidth() {
        guard !isCompact, !isTrimming, let win = window else { return }
        let width = Double(win.frame.width.rounded())
        let chosen = width > Double(Self.fullWindowMinWidth) ? width : 0
        let remembered = settings.windowWidth > Double(Self.fullWindowMinWidth) ? settings.windowWidth : 0
        if chosen != remembered {
            settings.windowWidth = chosen
            save()
        }
    }

    private func setWindowWidth(_ width: CGFloat) {
        guard let win = window else { return }
        var frame = win.frame
        frame.size.width = width
        win.setFrame(frame, display: true)
    }

    private func fitHeightToContent() {
        guard let win = window else { return }
        dropRoot.layoutSubtreeIfNeeded()
        let contentH = pageStack.fittingSize.height + 26
        let maxH = (win.screen?.visibleFrame.height ?? NSScreen.main?.visibleFrame.height ?? 900) - 48
        let targetH = max(isCompact ? 96 : Self.fullWindowMinHeight, min(contentH, maxH))

        var frame = win.frame
        let oldTop = frame.maxY
        let newFrameSize = win.frameRect(forContentRect: NSRect(x: 0, y: 0, width: win.contentLayoutRect.width, height: targetH)).size
        frame.size.height = newFrameSize.height
        if !isCompact {
            frame.origin.y = oldTop - frame.size.height
        }
        win.setFrame(frame, display: true)
        if isCompact { placeCompactWindow() }
    }

    private func placeCompactWindow() {
        guard let win = window, let area = (win.screen ?? NSScreen.main)?.visibleFrame else { return }
        let x = area.maxX - win.frame.width - 16
        let y = area.minY + 16
        win.setFrameOrigin(NSPoint(x: x, y: y))
    }

    private func arrangeForWidth() {
        guard let win = window else { return }
        let wide = !isCompact && win.frame.width >= Self.wideLayoutWidth
        let showSide = wide && advancedExpanded

        let targetSlot = wide ? sideSlot : stackedSlot
        if advancedPanel.superview !== targetSlot {
            advancedPanel.removeFromSuperview()
            targetSlot.addArrangedSubview(advancedPanel)
            advancedPanel.widthAnchor.constraint(equalTo: targetSlot.widthAnchor).isActive = true
        }
        sideSlot.isHidden = !showSide
        sideWidthConstraint.constant = showSide ? Self.sidePanelWidth : 0
    }

    private func showNothingAdded() {
        if jobs.isEmpty { setCompact(false) }
        dropHint.isHidden = false
        fitHeightToContent()
    }

    // MARK: - Build UI

    private func buildUI() {
        guard let win = window, let content = win.contentView else { return }

        scrollView.hasVerticalScroller = true
        scrollView.drawsBackground = true
        scrollView.backgroundColor = Theme.bg
        scrollView.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(scrollView)
        NSLayoutConstraint.activate([
            scrollView.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            scrollView.topAnchor.constraint(equalTo: content.topAnchor),
            scrollView.bottomAnchor.constraint(equalTo: content.bottomAnchor)
        ])

        dropRoot.translatesAutoresizingMaskIntoConstraints = false
        dropRoot.dropZone = dropZone
        dropRoot.trimZone = trimZone
        dropRoot.isTrimming = { [weak self] in self?.isTrimming ?? false }
        dropRoot.onDropFiles = { [weak self] paths, onTrim in
            guard let self = self else { return }
            if onTrim || self.isTrimming { self.trimFirst(paths) }
            else { self.addPaths(paths, level: nil) }
        }
        scrollView.documentView = dropRoot

        pageStack.orientation = .horizontal
        pageStack.alignment = .top
        pageStack.spacing = 16
        pageStack.translatesAutoresizingMaskIntoConstraints = false
        dropRoot.addSubview(pageStack)

        mainColumn.orientation = .vertical
        mainColumn.alignment = .leading
        mainColumn.spacing = 12
        mainColumn.translatesAutoresizingMaskIntoConstraints = false

        sideSlot.orientation = .vertical
        sideSlot.alignment = .leading
        sideSlot.isHidden = true
        sideSlot.translatesAutoresizingMaskIntoConstraints = false
        sideWidthConstraint = sideSlot.widthAnchor.constraint(equalToConstant: 0)
        sideWidthConstraint.isActive = true

        pageStack.addArrangedSubview(mainColumn)
        pageStack.addArrangedSubview(sideSlot)

        NSLayoutConstraint.activate([
            dropRoot.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),
            pageStack.leadingAnchor.constraint(equalTo: dropRoot.leadingAnchor, constant: 16),
            pageStack.trailingAnchor.constraint(equalTo: dropRoot.trailingAnchor, constant: -16),
            pageStack.topAnchor.constraint(equalTo: dropRoot.topAnchor, constant: 16),
            pageStack.bottomAnchor.constraint(equalTo: dropRoot.bottomAnchor, constant: -10)
        ])

        // Missing ffmpeg banner
        missingBanner.fillColor = Theme.dangerSoft
        missingBanner.borderWidth = 0
        missingBanner.cornerRadius = 8
        missingBanner.isHidden = true
        missingBanner.translatesAutoresizingMaskIntoConstraints = false
        let bannerTitle = NSTextField(labelWithString: "ffmpeg is needed but isn't installed")
        bannerTitle.font = .systemFont(ofSize: 13, weight: .semibold)
        bannerTitle.textColor = Theme.ink
        missingDetail.font = .systemFont(ofSize: 12)
        missingDetail.textColor = Theme.inkMuted
        let bannerText = NSStackView(views: [bannerTitle, missingDetail])
        bannerText.orientation = .vertical
        bannerText.alignment = .leading
        bannerText.spacing = 2
        let bannerButtons = NSStackView(views: [installBrewButton, recheckToolsButton])
        bannerButtons.orientation = .vertical
        bannerButtons.alignment = .trailing
        bannerButtons.spacing = 4
        let bannerRow = NSStackView(views: [bannerText, bannerButtons])
        bannerRow.orientation = .horizontal
        bannerRow.alignment = .centerY
        bannerRow.spacing = 12
        bannerRow.translatesAutoresizingMaskIntoConstraints = false
        missingBanner.addSubview(bannerRow)
        NSLayoutConstraint.activate([
            bannerRow.leadingAnchor.constraint(equalTo: missingBanner.leadingAnchor, constant: 12),
            bannerRow.trailingAnchor.constraint(equalTo: missingBanner.trailingAnchor, constant: -12),
            bannerRow.topAnchor.constraint(equalTo: missingBanner.topAnchor, constant: 10),
            bannerRow.bottomAnchor.constraint(equalTo: missingBanner.bottomAnchor, constant: -10)
        ])
        installBrewButton.onClick = { [weak self] in self?.installWithHomebrew() }
        recheckToolsButton.onClick = { [weak self] in self?.setTools(FFmpegLocator.find()) }
        mainColumn.addArrangedSubview(missingBanner)
        missingBanner.widthAnchor.constraint(equalTo: mainColumn.widthAnchor).isActive = true

        // Main controls container
        mainControls.orientation = .vertical
        mainControls.alignment = .leading
        mainControls.spacing = 10
        mainControls.translatesAutoresizingMaskIntoConstraints = false
        mainColumn.addArrangedSubview(mainControls)
        mainControls.widthAnchor.constraint(equalTo: mainColumn.widthAnchor).isActive = true

        // Trim slot
        trimSlot.orientation = .vertical
        trimSlot.alignment = .leading
        trimSlot.isHidden = true
        trimSlot.translatesAutoresizingMaskIntoConstraints = false
        mainControls.addArrangedSubview(trimSlot)
        trimSlot.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        // Drop zones
        trimZone.toolTip = "Pick the part of a video to keep, or crop its picture, before it's compressed"
        trimZone.widthAnchor.constraint(equalToConstant: 124).isActive = true
        dropZone.onClick = { [weak self] in self?.chooseFiles(forTrim: false) }
        trimZone.onClick = { [weak self] in self?.chooseFiles(forTrim: true) }
        dropZonesRow.orientation = .horizontal
        dropZonesRow.spacing = 8
        dropZonesRow.addArrangedSubview(dropZone)
        dropZonesRow.addArrangedSubview(trimZone)
        dropZonesRow.translatesAutoresizingMaskIntoConstraints = false
        mainControls.addArrangedSubview(dropZonesRow)
        dropZonesRow.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        dropHint.font = .systemFont(ofSize: 12)
        dropHint.textColor = Theme.danger
        dropHint.isHidden = true
        mainControls.addArrangedSubview(dropHint)

        // Built-in level cards
        lightCard.onSelect = { [weak self] in self?.selectLevel(.light) }
        balancedCard.onSelect = { [weak self] in self?.selectLevel(.balanced) }
        maximumCard.onSelect = { [weak self] in self?.selectLevel(.maximum) }
        let levelsRow = NSStackView(views: [lightCard, balancedCard, maximumCard])
        levelsRow.orientation = .horizontal
        levelsRow.distribution = .fillEqually
        levelsRow.spacing = 8
        levelsRow.translatesAutoresizingMaskIntoConstraints = false
        mainControls.addArrangedSubview(levelsRow)
        levelsRow.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        // Custom preset cards container (rows of 3)
        customCardsContainer.orientation = .vertical
        customCardsContainer.alignment = .leading
        customCardsContainer.spacing = 8
        customCardsContainer.translatesAutoresizingMaskIntoConstraints = false
        mainControls.addArrangedSubview(customCardsContainer)
        customCardsContainer.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        // Summary line
        levelSummary.font = .systemFont(ofSize: 12)
        levelSummary.textColor = Theme.inkMuted
        mainControls.addArrangedSubview(levelSummary)
        levelSummary.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        // Action bar
        let actionSpacer = NSView()
        actionSpacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let actionBar = NSStackView(views: [advancedToggle, actionSpacer, resetButton, deletePresetButton, newPresetButton])
        actionBar.orientation = .horizontal
        actionBar.alignment = .centerY
        actionBar.spacing = 12
        actionBar.translatesAutoresizingMaskIntoConstraints = false
        mainControls.addArrangedSubview(actionBar)
        actionBar.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        advancedToggle.onClick = { [weak self] in self?.toggleAdvanced() }
        resetButton.onClick = { [weak self] in
            guard let self = self else { return }
            self.settings.reset(self.settings.selectedLevel)
            self.save()
            self.loadLevelIntoPanel()
            self.syncBuiltInMenuIfChanged()
        }
        deletePresetButton.onClick = { [weak self] in self?.deletePresetClicked() }
        newPresetButton.onClick = { [weak self] in self?.newPresetClicked() }

        // Stacked slot + Advanced panel
        buildAdvancedPanel()
        stackedSlot.orientation = .vertical
        stackedSlot.alignment = .leading
        stackedSlot.translatesAutoresizingMaskIntoConstraints = false
        stackedSlot.addArrangedSubview(advancedPanel)
        advancedPanel.widthAnchor.constraint(equalTo: stackedSlot.widthAnchor).isActive = true
        mainControls.addArrangedSubview(stackedSlot)
        stackedSlot.widthAnchor.constraint(equalTo: mainControls.widthAnchor).isActive = true

        // Trim opening note
        trimNote.font = .systemFont(ofSize: 12)
        trimNote.textColor = Theme.inkMuted
        trimNote.isHidden = true
        mainColumn.addArrangedSubview(trimNote)

        // Queue area
        queueArea.orientation = .vertical
        queueArea.alignment = .leading
        queueArea.spacing = 6
        queueArea.isHidden = true
        queueArea.translatesAutoresizingMaskIntoConstraints = false

        queueListStack.orientation = .vertical
        queueListStack.alignment = .leading
        queueListStack.spacing = 6
        queueListStack.translatesAutoresizingMaskIntoConstraints = false
        queueArea.addArrangedSubview(queueListStack)
        queueListStack.widthAnchor.constraint(equalTo: queueArea.widthAnchor).isActive = true

        closingNote.font = .systemFont(ofSize: 12)
        closingNote.textColor = Theme.inkMuted
        closingNote.isHidden = true
        queueArea.addArrangedSubview(closingNote)

        mainColumn.addArrangedSubview(queueArea)
        queueArea.widthAnchor.constraint(equalTo: mainColumn.widthAnchor).isActive = true
    }

    private func buildAdvancedPanel() {
        advancedPanel.fillColor = Theme.surface
        advancedPanel.borderColor = Theme.line
        advancedPanel.borderWidth = 1
        advancedPanel.cornerRadius = 8
        advancedPanel.isHidden = true
        advancedPanel.translatesAutoresizingMaskIntoConstraints = false

        let rows = NSStackView()
        rows.orientation = .vertical
        rows.alignment = .leading
        rows.spacing = 8
        rows.translatesAutoresizingMaskIntoConstraints = false
        advancedPanel.addSubview(rows)
        NSLayoutConstraint.activate([
            rows.leadingAnchor.constraint(equalTo: advancedPanel.leadingAnchor, constant: 14),
            rows.trailingAnchor.constraint(equalTo: advancedPanel.trailingAnchor, constant: -14),
            rows.topAnchor.constraint(equalTo: advancedPanel.topAnchor, constant: 12),
            rows.bottomAnchor.constraint(equalTo: advancedPanel.bottomAnchor, constant: -12)
        ])

        func makeRow(_ labelText: String, control: NSView) -> NSStackView {
            let lbl = NSTextField(labelWithString: labelText)
            lbl.font = .systemFont(ofSize: 13)
            lbl.textColor = Theme.inkMuted
            lbl.translatesAutoresizingMaskIntoConstraints = false
            lbl.widthAnchor.constraint(equalToConstant: 132).isActive = true
            let r = NSStackView(views: [lbl, control])
            r.orientation = .horizontal
            r.alignment = .centerY
            r.spacing = 10
            r.translatesAutoresizingMaskIntoConstraints = false
            return r
        }

        presetNameBox.delegate = self
        presetNameRow.orientation = .horizontal
        presetNameRow.alignment = .centerY
        presetNameRow.spacing = 10
        let nameLbl = NSTextField(labelWithString: "Preset name")
        nameLbl.font = .systemFont(ofSize: 13)
        nameLbl.textColor = Theme.inkMuted
        nameLbl.translatesAutoresizingMaskIntoConstraints = false
        nameLbl.widthAnchor.constraint(equalToConstant: 132).isActive = true
        presetNameRow.addArrangedSubview(nameLbl)
        presetNameRow.addArrangedSubview(presetNameBox)
        presetNameRow.isHidden = true
        rows.addArrangedSubview(presetNameRow)
        presetNameRow.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true

        codecPopup.target = self; codecPopup.action = #selector(codecChanged)
        encoderPopup.target = self; encoderPopup.action = #selector(advancedChanged)
        resolutionPopup.target = self; resolutionPopup.action = #selector(advancedChanged)
        frameRatePopup.target = self; frameRatePopup.action = #selector(advancedChanged)
        audioPopup.target = self; audioPopup.action = #selector(advancedChanged)

        // Quality row (left = Smaller, right = Better)
        let smallerLbl = NSTextField(labelWithString: "Smaller")
        smallerLbl.font = .systemFont(ofSize: 12); smallerLbl.textColor = Theme.inkMuted
        let betterLbl = NSTextField(labelWithString: "Better")
        betterLbl.font = .systemFont(ofSize: 12); betterLbl.textColor = Theme.inkMuted
        qualityValueLabel.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        qualityValueLabel.textColor = Theme.inkMuted
        qualityValueLabel.alignment = .right
        qualityValueLabel.translatesAutoresizingMaskIntoConstraints = false
        qualityValueLabel.widthAnchor.constraint(equalToConstant: 24).isActive = true
        qualitySlider.minValue = Double(Self.minQuality)
        qualitySlider.maxValue = Double(Self.maxQualityOther)
        qualitySlider.target = self
        qualitySlider.action = #selector(qualityChanged)
        let qualityRow = NSStackView(views: [smallerLbl, qualitySlider, betterLbl, qualityValueLabel])
        qualityRow.orientation = .horizontal
        qualityRow.alignment = .centerY
        qualityRow.spacing = 6

        // Fit under row
        targetSizeBox.delegate = self
        targetSizeBox.translatesAutoresizingMaskIntoConstraints = false
        targetSizeBox.widthAnchor.constraint(equalToConstant: 64).isActive = true
        let mbHint = NSTextField(labelWithString: "MB (leave empty for no limit)")
        mbHint.font = .systemFont(ofSize: 12); mbHint.textColor = Theme.inkMuted
        let fitRow = NSStackView(views: [targetSizeBox, mbHint])
        fitRow.orientation = .horizontal; fitRow.alignment = .centerY; fitRow.spacing = 8

        // Extra args
        extraArgsBox.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        extraArgsBox.delegate = self

        // Save to folder
        outputFolderText.font = .systemFont(ofSize: 12)
        outputFolderText.textColor = Theme.ink
        outputFolderText.lineBreakMode = .byTruncatingMiddle
        outputFolderClear.onClick = { [weak self] in
            self?.settings.outputFolder = nil
            self?.save()
            self?.refreshOutputFolder()
        }
        outputFolderChange.onClick = { [weak self] in self?.chooseOutputFolder() }
        let folderRow = NSStackView(views: [outputFolderText, outputFolderClear, outputFolderChange])
        folderRow.orientation = .horizontal; folderRow.alignment = .centerY; folderRow.spacing = 8

        let allRows = [
            makeRow("Format", control: codecPopup),
            makeRow("Encode with", control: encoderPopup),
            makeRow("Quality", control: qualityRow),
            makeRow("Max resolution", control: resolutionPopup),
            makeRow("Frame rate", control: frameRatePopup),
            makeRow("Audio", control: audioPopup),
            makeRow("Fit under", control: fitRow),
            makeRow("Extra ffmpeg options", control: extraArgsBox),
            makeRow("Save to", control: folderRow)
        ]
        for r in allRows {
            rows.addArrangedSubview(r)
            r.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
        }
    }

    private func fillOptions() {
        codecPopup.addItems(withTitles: [
            "H.265: smaller files, plays on most devices",
            "H.264: bigger files, plays on everything",
            "AV1: smallest files, newer devices only"
        ])
        encoderPopup.addItems(withTitles: [
            "Apple hardware: fast, leaves your Mac free",
            "Processor: smaller files, but slower and busier"
        ])
        resolutionPopup.addItems(withTitles: [
            "Same as original", "4K (2160p)", "1440p", "1080p", "720p", "480p", "360p"
        ])
        frameRatePopup.addItems(withTitles: ["Same as original", "60 fps", "30 fps", "24 fps"])
        audioPopup.addItems(withTitles: ["Keep original", "192 kbps", "128 kbps", "96 kbps", "64 kbps", "Remove audio"])
    }

    // MARK: - Levels & custom presets

    private func selectLevel(_ level: LevelId) {
        settings.selectLevel(level)
        afterSelectionChanged()
    }

    private func selectCustom(_ id: String) {
        settings.selectCustom(id)
        afterSelectionChanged()
    }

    private func afterSelectionChanged() {
        disarmDelete()
        syncCards()
        save()
        loadLevelIntoPanel()
    }

    private func syncCards() {
        let customId = settings.selectedCustomId
        lightCard.isSelected = customId == nil && settings.selectedLevel == .light
        balancedCard.isSelected = customId == nil && settings.selectedLevel == .balanced
        maximumCard.isSelected = customId == nil && settings.selectedLevel == .maximum
        for (id, card) in customCardViews {
            card.isSelected = id == customId
        }
    }

    private func rebuildCustomCards() {
        for sub in customCardsContainer.arrangedSubviews {
            customCardsContainer.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        customCardViews.removeAll()
        let presets = settings.customPresets
        customCardsContainer.isHidden = presets.isEmpty
        if presets.isEmpty { return }

        var idx = 0
        while idx < presets.count {
            let row = NSStackView()
            row.orientation = .horizontal
            row.distribution = .fillEqually
            row.spacing = 8
            row.translatesAutoresizingMaskIntoConstraints = false
            for col in 0..<3 {
                if idx + col < presets.count {
                    let preset = presets[idx + col]
                    let card = LevelCardView(title: preset.name, caption: LevelText.caption(preset.settings))
                    card.toolTip = preset.name
                    card.onSelect = { [weak self] in self?.selectCustom(preset.id) }
                    row.addArrangedSubview(card)
                    customCardViews.append((preset.id, card))
                } else {
                    let placeholder = NSView()
                    placeholder.translatesAutoresizingMaskIntoConstraints = false
                    row.addArrangedSubview(placeholder)
                }
            }
            customCardsContainer.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: customCardsContainer.widthAnchor).isActive = true
            idx += 3
        }
    }

    private func refreshCustomCard(_ preset: CustomPreset) {
        if let pair = customCardViews.first(where: { $0.0 == preset.id }) {
            pair.1.titleLabel.stringValue = preset.name
            pair.1.captionLabel.stringValue = LevelText.caption(preset.settings)
            pair.1.toolTip = preset.name
        }
    }

    private func newPresetClicked() {
        let preset = settings.addCustom(name: settings.suggestPresetName(), copyFrom: currentLevel)
        settings.selectCustom(preset.id)
        rebuildCustomCards()
        afterSelectionChanged()
        onPresetsChanged?(settings)
        if !advancedExpanded { toggleAdvanced() }
        window?.makeFirstResponder(presetNameBox)
        presetNameBox.selectText(nil)
    }

    private func deletePresetClicked() {
        if !deleteArmed {
            deleteArmed = true
            deletePresetButton.title = "Click again to delete"
            return
        }
        settings.removeCustom(settings.selectedCustomId)
        rebuildCustomCards()
        afterSelectionChanged()
        onPresetsChanged?(settings)
        fitHeightToContent()
    }

    private func disarmDelete() {
        deleteArmed = false
        deletePresetButton.title = "Delete this preset"
    }

    private func toggleAdvanced() {
        advancedExpanded.toggle()
        advancedToggle.title = advancedExpanded ? "▾ Advanced options" : "▸ Advanced options"
        advancedPanel.isHidden = !advancedExpanded
        if isTrimming, let win = window {
            let needed = advancedExpanded ? Self.trimWidth + Self.sidePanelWidth : Self.trimWidth
            let screenW = (win.screen?.visibleFrame.width ?? 1440) - 32
            if needed <= screenW { setWindowWidth(max(Self.trimWidth, needed)) }
        }
        arrangeForWidth()
        fitHeightToContent()
    }

    private func loadLevelIntoPanel() {
        let level = currentLevel
        isLoadingLevel = true
        presetNameBox.stringValue = currentCustom?.name ?? ""
        codecPopup.selectItem(at: codecValues.firstIndex(of: level.codec) ?? 0)
        encoderPopup.selectItem(at: encoderValues.firstIndex(of: level.encoder) ?? 0)

        let maxQ = level.codec == .av1 ? Self.maxQualityAv1 : Self.maxQualityOther
        qualitySlider.maxValue = Double(maxQ)
        qualitySlider.doubleValue = Double(maxQ + Self.minQuality - level.quality)

        resolutionPopup.selectItem(at: resolutionValues.firstIndex(of: level.maxShortSide) ?? 0)
        frameRatePopup.selectItem(at: frameRateValues.firstIndex(of: level.maxFps) ?? 0)
        audioPopup.selectItem(at: audioValues.firstIndex(of: level.audioKbps) ?? 0)
        targetSizeBox.stringValue = level.targetSizeMb > 0 ? String(level.targetSizeMb) : ""
        extraArgsBox.stringValue = level.extraArgs
        isLoadingLevel = false
        refreshLevelText()
    }

    private func refreshLevelText() {
        refreshBuiltInCards()
        if let custom = currentCustom {
            refreshCustomCard(custom)
            levelSummary.stringValue = LevelText.describe(custom.settings)
            levelSummary.textColor = Theme.inkMuted
            resetButton.isHidden = true
            deletePresetButton.isHidden = false
            presetNameRow.isHidden = false
        } else {
            let customBuiltIn = !settings.isDefault(settings.selectedLevel)
            levelSummary.stringValue = LevelText.summary(settings.selectedLevel, currentLevel)
            levelSummary.textColor = customBuiltIn ? Theme.ink : Theme.inkMuted
            resetButton.isHidden = !customBuiltIn
            deletePresetButton.isHidden = true
            presetNameRow.isHidden = true
        }
        qualityValueLabel.stringValue = String(currentLevel.quality)
        qualitySlider.isEnabled = currentLevel.targetSizeMb <= 0
    }

    private func refreshBuiltInCards() {
        let pairs: [(LevelId, LevelCardView)] = [(.light, lightCard), (.balanced, balancedCard), (.maximum, maximumCard)]
        for (level, card) in pairs {
            let s = settings.get(level)
            let isCustom = !settings.isDefault(level)
            card.titleLabel.stringValue = LevelText.cardTitle(level, s)
            card.titleLabel.textColor = isCustom ? Theme.accent : Theme.ink
            card.captionLabel.stringValue = LevelText.cardCaption(level, s)
            card.toolTip = isCustom ? LevelText.summary(level, s) : nil
        }
    }

    private func builtInMenuStamp() -> String {
        LevelId.allCases.map { LevelText.menuLabel($0, settings.get($0)) }.joined(separator: "|")
    }

    private func syncBuiltInMenuIfChanged() {
        let stamp = builtInMenuStamp()
        guard stamp != lastBuiltInMenuStamp else { return }
        lastBuiltInMenuStamp = stamp
        onPresetsChanged?(settings)
    }

    @objc private func codecChanged() {
        guard !isLoadingLevel else { return }
        let codec = codecValues[max(0, codecPopup.indexOfSelectedItem)]
        settings.updateSelected { s in
            s.codec = codec
            s.quality = Presets.defaultQuality(codec)
        }
        save()
        loadLevelIntoPanel()
        syncBuiltInMenuIfChanged()
    }

    @objc private func advancedChanged() { readPanel() }
    @objc private func qualityChanged() { readPanel() }

    func controlTextDidChange(_ obj: Notification) {
        guard !isLoadingLevel, let field = obj.object as? NSTextField else { return }
        if field === presetNameBox, let custom = currentCustom {
            let trimmed = String(field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines).prefix(40))
            settings.renameCustom(custom.id, to: trimmed.isEmpty ? "Untitled" : trimmed)
            save()
            if let updated = currentCustom { refreshCustomCard(updated) }
            onPresetsChanged?(settings)
            return
        }
        if field === targetSizeBox || field === extraArgsBox {
            readPanel()
        }
    }

    private func readPanel() {
        guard !isLoadingLevel else { return }
        let maxQ = Int(qualitySlider.maxValue)
        let quality = max(Self.minQuality, min(maxQ, maxQ + Self.minQuality - Int(qualitySlider.doubleValue.rounded())))
        let mb = Int(targetSizeBox.stringValue.trimmingCharacters(in: .whitespaces)) ?? 0
        let extra = extraArgsBox.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)

        settings.updateSelected { s in
            s.encoder = encoderValues[max(0, encoderPopup.indexOfSelectedItem)]
            s.quality = quality
            s.maxShortSide = resolutionValues[max(0, resolutionPopup.indexOfSelectedItem)]
            s.maxFps = frameRateValues[max(0, frameRatePopup.indexOfSelectedItem)]
            s.audioKbps = audioValues[max(0, audioPopup.indexOfSelectedItem)]
            s.targetSizeMb = mb > 0 ? mb : 0
            s.extraArgs = extra
        }
        save()
        refreshLevelText()
        syncBuiltInMenuIfChanged()
    }

    // MARK: - File & folder dialogs

    private func chooseFiles(forTrim: Bool) {
        let panel = NSOpenPanel()
        panel.title = forTrim ? "Choose a video to trim" : "Choose videos to compress"
        panel.allowsMultipleSelection = !forTrim
        panel.canChooseDirectories = false
        var types: [UTType] = [.movie, .mpeg4Movie, .quickTimeMovie, .avi]
        for ext in VideoFiles.extensions {
            if let ut = UTType(filenameExtension: String(ext.dropFirst())), !types.contains(ut) {
                types.append(ut)
            }
        }
        panel.allowedContentTypes = types
        guard let win = window else { return }
        panel.beginSheetModal(for: win) { [weak self] resp in
            guard resp == .OK else { return }
            let paths = panel.urls.map { $0.path }
            if forTrim { self?.trimFirst(paths) } else { self?.addPaths(paths, level: nil) }
        }
    }

    private func chooseOutputFolder() {
        let panel = NSOpenPanel()
        panel.title = "Where should compressed videos be saved?"
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        if let current = settings.outputFolder, !current.isEmpty {
            panel.directoryURL = URL(fileURLWithPath: current)
        }
        guard let win = window else { return }
        panel.beginSheetModal(for: win) { [weak self] resp in
            guard resp == .OK, let url = panel.url else { return }
            self?.settings.outputFolder = url.path
            self?.save()
            self?.refreshOutputFolder()
        }
    }

    private func refreshOutputFolder() {
        let hasFolder = !(settings.outputFolder ?? "").isEmpty
        outputFolderText.stringValue = hasFolder ? settings.outputFolder! : "Same folder as the original"
        outputFolderText.toolTip = hasFolder ? settings.outputFolder : nil
        outputFolderClear.isHidden = !hasFolder
    }

    private func save() {
        try? settings.save(to: settingsPath)
    }
}
