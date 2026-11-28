import Foundation
import FlyweightCore

/// One row in the queue: mirrors Windows JobViewModel.cs word-for-word.
final class JobViewModel {
    private static let finishingPercent = 99.5

    let id = UUID()
    let inputPath: String
    let settings: LevelSettings
    let trim: TrimRange?
    let crop: CropArea?
    let cancelToken = CancelToken()

    var fileName: String { URL(fileURLWithPath: inputPath).lastPathComponent }
    var label: String { Format.part(fileName, trim) + (crop == nil ? "" : " · cropped") }

    private(set) var status: String = "Waiting…"
    private(set) var percent: Double = 0
    private(set) var isRunning: Bool = false
    private(set) var isFinished: Bool = false
    private(set) var failed: Bool = false
    private(set) var cancelRequested: Bool = false
    private(set) var resultPath: String?
    private(set) var details: String?

    var canCancel: Bool { !isFinished && !cancelRequested }
    var canShowFile: Bool { resultPath != nil }
    var hasDetails: Bool { !(details ?? "").isEmpty }

    var onChange: (() -> Void)?

    init(path: String, settings: LevelSettings, trim: TrimRange? = nil, crop: CropArea? = nil) {
        self.inputPath = path
        self.settings = settings
        self.trim = trim
        self.crop = crop
    }

    func markStarted() {
        isRunning = true
        status = "Starting…"
        onChange?()
    }

    func apply(progress: CompressionProgress) {
        if cancelRequested || isFinished { return }
        percent = progress.percent

        let state: String
        if progress.percent >= Self.finishingPercent {
            state = "Finishing…"
        } else {
            let pct = "\(Int(progress.percent.rounded()))%"
            if let rem = progress.remaining {
                state = "\(pct) · \(Format.clock(rem)) left"
            } else {
                state = pct
            }
        }
        status = progress.note == nil ? state : "\(progress.note!) · \(state)"
        onChange?()
    }

    func apply(result: CompressionResult) {
        switch result.outcome {
        case .done:
            percent = 100
            resultPath = result.outputPath
            let summary: String
            if let kept = result.keptSeconds {
                summary = Format.trimmed(kept, bytes: result.outputBytes)
            } else if result.cropped {
                summary = "Cropped · \(Format.size(result.outputBytes))"
            } else {
                summary = Format.savings(before: result.inputBytes, after: result.outputBytes)
            }
            if let msg = result.message, !msg.isEmpty {
                status = "\(summary) · \(msg)"
            } else {
                status = summary
            }
        case .alreadySmall:
            resultPath = inputPath
            status = result.message ?? "Already small"
        case .canceled:
            status = "Cancelled"
        case .failed:
            failed = true
            details = result.details
            status = result.message ?? "Couldn't compress this video."
        }
        finish()
    }

    func cancel() {
        guard canCancel else { return }
        cancelRequested = true
        cancelToken.cancel()
        if isRunning {
            status = "Cancelling…"
            onChange?()
        } else {
            status = "Cancelled"
            finish()
        }
    }

    private func finish() {
        isRunning = false
        isFinished = true
        onChange?()
    }
}
