import Foundation

public enum JobOutcome: Equatable {
    case done
    case alreadySmall
    case canceled
    case failed
}

public struct CompressionResult: Equatable {
    public var outcome: JobOutcome
    public var outputPath: String?
    public var inputBytes: Int64 = 0
    public var outputBytes: Int64 = 0
    public var message: String?
    public var details: String?
    public var encoderUsed: EncoderKind?
    public var keptSeconds: Double?
    public var cropped: Bool = false

    public init(
        outcome: JobOutcome,
        outputPath: String? = nil,
        inputBytes: Int64 = 0,
        outputBytes: Int64 = 0,
        message: String? = nil,
        details: String? = nil,
        encoderUsed: EncoderKind? = nil,
        keptSeconds: Double? = nil,
        cropped: Bool = false
    ) {
        self.outcome = outcome
        self.outputPath = outputPath
        self.inputBytes = inputBytes
        self.outputBytes = outputBytes
        self.message = message
        self.details = details
        self.encoderUsed = encoderUsed
        self.keptSeconds = keptSeconds
        self.cropped = cropped
    }
}

public struct CompressionProgress: Equatable {
    public var percent: Double
    public var remaining: Double?
    public var note: String?

    public init(percent: Double, remaining: Double? = nil, note: String? = nil) {
        self.percent = percent
        self.remaining = remaining
        self.note = note
    }
}

/// Compresses one video. Blocking, so run it off the main thread.
public final class Compressor {
    private static let errorLinesKept = 20
    private static let overshootRetryMargin = 0.97
    private static let worthwhileRatio = 0.9
    private static let tryHarderStep = 4

    private let tools: FFmpegTools
    private let cpuThreads = max(1, ProcessInfo.processInfo.processorCount)

    public init(tools: FFmpegTools) {
        self.tools = tools
    }

    public func run(
        input: String,
        settings: LevelSettings,
        outputFolder: String?,
        progress: ((CompressionProgress) -> Void)?,
        cancel: CancelToken,
        trim: TrimRange? = nil,
        crop: CropArea? = nil
    ) -> CompressionResult {
        var part: String? = nil
        var inputBytes: Int64 = 0

        do {
            if cancel.isCancelled { return CompressionResult(outcome: .canceled) }
            if let attrs = try? FileManager.default.attributesOfItem(atPath: input),
               let size = attrs[.size] as? NSNumber {
                inputBytes = size.int64Value
            }

            let media = try probeVideo(input)
            var activeTrim = trim
            if let t = activeTrim {
                guard let clamped = t.clampTo(media.durationSeconds) else {
                    throw CompressionError("The part to keep is past the end of this video.")
                }
                activeTrim = clamped
            }

            let video = media.video!
            let width = video.displayWidth
            let height = video.displayHeight
            var activeCrop = crop
            if activeCrop?.in(width: width, height: height) == nil {
                activeCrop = nil
            }
            let edited = activeTrim != nil || activeCrop != nil

            var comparableBytes = activeTrim == nil
                ? inputBytes
                : keptBytes(input: input, media: media, trim: activeTrim!, inputBytes: inputBytes, cancel: cancel)
            if let c = activeCrop {
                comparableBytes = Int64((Double(comparableBytes) * c.shareOf(width: width, height: height)).rounded(.toNearestOrEven))
            }

            let targetBytes = Int64(settings.targetSizeMb) * 1_000_000
            if !edited && targetBytes > 0 && inputBytes <= targetBytes {
                return CompressionResult(
                    outcome: .alreadySmall,
                    inputBytes: inputBytes,
                    message: "Already under \(settings.targetSizeMb) MB, so the original was left as is"
                )
            }

            if let folder = outputFolder, !folder.isEmpty {
                try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
            }
            let suffix = activeTrim != nil ? OutputNamer.trimmedSuffix : activeCrop != nil ? OutputNamer.croppedSuffix : OutputNamer.suffix
            let output = OutputNamer.suggest(input: input, outputFolder: outputFolder, suffix: suffix)
            part = OutputNamer.partPath(output)

            let limitIsLoose = edited && targetBytes > 0 && comparableBytes <= targetBytes
            var firstTry = settings
            if limitIsLoose {
                firstTry.targetSizeMb = 0
            }

            let encoder = try encodeWithFallback(
                input: input,
                part: part!,
                media: media,
                settings: firstTry,
                trim: activeTrim,
                crop: activeCrop,
                progress: progress,
                cancel: cancel
            )
            var outputBytes = fileSize(part!)

            if activeCrop == nil && Self.shouldTryHarder(settings: firstTry, inputBytes: comparableBytes, outputBytes: outputBytes) {
                var harder = firstTry
                harder.quality += Self.tryHarderStep
                try encode(
                    encoder: encoder,
                    input: input,
                    part: part!,
                    media: media,
                    settings: harder,
                    trim: activeTrim,
                    crop: activeCrop,
                    targetScale: 1.0,
                    progress: progress,
                    cancel: cancel,
                    note: "Already quite compressed, trying harder"
                )
                outputBytes = fileSize(part!)
            }

            var caveat: String? = nil
            if limitIsLoose && outputBytes > targetBytes {
                try encode(
                    encoder: encoder,
                    input: input,
                    part: part!,
                    media: media,
                    settings: settings,
                    trim: activeTrim,
                    crop: activeCrop,
                    targetScale: 1.0,
                    progress: progress,
                    cancel: cancel,
                    note: "Getting it under \(settings.targetSizeMb) MB"
                )
                outputBytes = fileSize(part!)
            }
            if targetBytes > 0 && outputBytes > targetBytes {
                let scale = Double(targetBytes) / Double(outputBytes) * Self.overshootRetryMargin
                try encode(
                    encoder: encoder,
                    input: input,
                    part: part!,
                    media: media,
                    settings: settings,
                    trim: activeTrim,
                    crop: activeCrop,
                    targetScale: scale,
                    progress: progress,
                    cancel: cancel,
                    note: "Getting it under \(settings.targetSizeMb) MB"
                )
                outputBytes = fileSize(part!)
                if outputBytes > targetBytes {
                    caveat = "Couldn't quite get under \(settings.targetSizeMb) MB"
                }
            }

            if !edited && outputBytes >= inputBytes {
                tryDelete(part)
                return CompressionResult(
                    outcome: .alreadySmall,
                    inputBytes: inputBytes,
                    message: "Already well compressed, so the original was left as is",
                    encoderUsed: encoder
                )
            }

            try FileManager.default.moveItem(atPath: part!, toPath: output)
            copyDates(from: input, to: output)

            return CompressionResult(
                outcome: .done,
                outputPath: output,
                inputBytes: inputBytes,
                outputBytes: outputBytes,
                message: caveat,
                encoderUsed: encoder,
                keptSeconds: activeTrim?.lengthSeconds,
                cropped: activeCrop != nil
            )
        } catch is CancellationMarker {
            tryDelete(part)
            return CompressionResult(outcome: .canceled, inputBytes: inputBytes)
        } catch let err as CompressionError {
            tryDelete(part)
            return CompressionResult(outcome: .failed, inputBytes: inputBytes, message: err.message, details: err.details)
        } catch {
            tryDelete(part)
            return CompressionResult(outcome: .failed, inputBytes: inputBytes, message: "Couldn't save the compressed video.", details: error.localizedDescription)
        }
    }

    public static func shouldTryHarder(settings: LevelSettings, inputBytes: Int64, outputBytes: Int64) -> Bool {
        settings.targetSizeMb <= 0
            && Presets.isPresetQuality(settings.codec, quality: settings.quality)
            && Double(outputBytes) >= Double(inputBytes) * worthwhileRatio
    }

    public func probeVideo(_ input: String) throws -> MediaInfo {
        guard FileManager.default.fileExists(atPath: input) else {
            throw CompressionError("This file no longer exists.")
        }
        let media = try probe(input)
        guard media.video != nil else {
            throw CompressionError("This file doesn't contain a video.")
        }
        return media
    }

    public func probe(_ input: String) throws -> MediaInfo {
        var output = ""
        let (exitCode, errors) = try runProcess(
            executable: tools.ffprobe,
            args: ["-v", "error", "-show_streams", "-show_format", "-of", "json", "-i", input],
            onOutputLine: { line in output += line + "\n" },
            cancel: CancelToken()
        )
        if exitCode != 0 {
            throw CompressionError("This file couldn't be read as a video.", details: errors)
        }
        return try MediaInfo.parse(output)
    }

    private func keptBytes(input: String, media: MediaInfo, trim: TrimRange, inputBytes: Int64, cancel: CancelToken) -> Int64 {
        let byLength = Self.shareOf(inputBytes: inputBytes, keptSeconds: trim.lengthSeconds, durationSeconds: media.durationSeconds)
        let from = trim.startSeconds + media.startSeconds
        let to = trim.endSeconds + media.startSeconds
        var total: Int64 = 0
        var counted = 0
        let lock = NSLock()

        let interval = "\(Self.onFileClock(from))%\(Self.onFileClock(to + 1))"
        guard let (exitCode, _) = try? runProcess(
            executable: tools.ffprobe,
            args: ["-v", "error", "-read_intervals", interval, "-show_entries", "packet=pts_time,dts_time,size", "-of", "csv=p=0", "-i", input],
            onOutputLine: { line in
                let fields = line.split(separator: ",", omittingEmptySubsequences: false).map(String.init)
                guard fields.count >= 3, let size = Int64(fields[2].trimmingCharacters(in: .whitespaces)) else { return }
                let time = Double(fields[0].trimmingCharacters(in: .whitespaces))
                    ?? Double(fields[1].trimmingCharacters(in: .whitespaces))
                guard let t = time, t >= from && t < to else { return }
                lock.lock()
                total += size
                counted += 1
                lock.unlock()
            },
            cancel: cancel
        ) else {
            return byLength
        }
        return exitCode == 0 && counted > 0 ? total : byLength
    }

    private static func onFileClock(_ seconds: Double) -> String {
        let s = String(format: "%.6f", locale: Format.posixLocale, seconds)
        var end = s.endIndex
        while end > s.startIndex && s[s.index(before: end)] == "0" { end = s.index(before: end) }
        if end > s.startIndex && s[s.index(before: end)] == "." { end = s.index(before: end) }
        return String(s[..<end])
    }

    public static func shareOf(inputBytes: Int64, keptSeconds: Double, durationSeconds: Double) -> Int64 {
        if durationSeconds <= 0 || keptSeconds >= durationSeconds { return inputBytes }
        return Int64((Double(inputBytes) * keptSeconds / durationSeconds).rounded(.toNearestOrEven))
    }

    private func encodeWithFallback(
        input: String,
        part: String,
        media: MediaInfo,
        settings: LevelSettings,
        trim: TrimRange?,
        crop: CropArea?,
        progress: ((CompressionProgress) -> Void)?,
        cancel: CancelToken
    ) throws -> EncoderKind {
        if settings.encoder == .cpu || settings.codec == .av1 {
            try encode(encoder: .cpu, input: input, part: part, media: media, settings: settings, trim: trim, crop: crop, targetScale: 1.0, progress: progress, cancel: cancel)
            return .cpu
        }

        do {
            try encode(encoder: .videoToolbox, input: input, part: part, media: media, settings: settings, trim: trim, crop: crop, targetScale: 1.0, progress: progress, cancel: cancel)
            return .videoToolbox
        } catch let err as CompressionError where !Self.isEnvironmentProblem(err) {
            let note = "Graphics card unavailable, using the processor"
            progress?(CompressionProgress(percent: 0, remaining: nil, note: note))
            try encode(encoder: .cpu, input: input, part: part, media: media, settings: settings, trim: trim, crop: crop, targetScale: 1.0, progress: progress, cancel: cancel, note: note)
            return .cpu
        }
    }

    private static func isEnvironmentProblem(_ err: CompressionError) -> Bool {
        let details = (err.details ?? "").lowercased()
        return details.contains("no space left") || details.contains("permission denied")
    }

    private func encode(
        encoder: EncoderKind,
        input: String,
        part: String,
        media: MediaInfo,
        settings: LevelSettings,
        trim: TrimRange?,
        crop: CropArea?,
        targetScale: Double,
        progress: ((CompressionProgress) -> Void)?,
        cancel: CancelToken,
        note: String? = nil
    ) throws {
        let args = try CommandBuilder.build(
            input: input,
            output: part,
            media: media,
            settings: settings,
            encoder: encoder,
            cpuThreads: cpuThreads,
            targetScale: targetScale,
            trim: trim,
            crop: crop
        )
        let parser = ProgressParser()
        let seconds = trim?.lengthSeconds ?? media.durationSeconds
        var lastPercent = 0.0

        let (exitCode, errors) = try runProcess(
            executable: tools.ffmpeg,
            args: args,
            onOutputLine: { line in
                guard let snap = parser.feed(line) else { return }
                lastPercent = max(lastPercent, snap.percent(durationSeconds: seconds))
                progress?(CompressionProgress(
                    percent: lastPercent,
                    remaining: snap.remaining(durationSeconds: seconds),
                    note: note
                ))
            },
            cancel: cancel
        )
        if exitCode != 0 {
            throw CompressionError(Self.friendlyMessage(errors), details: errors)
        }
    }

    private static func friendlyMessage(_ errors: String) -> String {
        let lower = errors.lowercased()
        if lower.contains("no space left") { return "The disk is full." }
        if lower.contains("permission denied") { return "macOS wouldn't allow saving to that folder." }
        return "Couldn't compress this video."
    }

    private struct CancellationMarker: Error {}

    private func runProcess(
        executable: String,
        args: [String],
        onOutputLine: @escaping (String) -> Void,
        cancel: CancelToken
    ) throws -> (Int32, String) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = args

        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe
        process.standardInput = FileHandle.nullDevice

        let errLock = NSLock()
        var errorTail: [String] = []
        let group = DispatchGroup()

        do {
            try process.run()
        } catch {
            throw CompressionError("Couldn't start ffmpeg.", details: error.localizedDescription)
        }

        ChildProcessGuard.attach(process)
        ChildProcessGuard.lowerPriority(process)
        cancel.onCancel { ChildProcessGuard.kill(process) }

        group.enter()
        DispatchQueue.global(qos: .utility).async {
            Self.readLines(from: stdoutPipe.fileHandleForReading, handler: onOutputLine)
            group.leave()
        }

        group.enter()
        DispatchQueue.global(qos: .utility).async {
            Self.readLines(from: stderrPipe.fileHandleForReading) { line in
                errLock.lock()
                errorTail.append(line)
                if errorTail.count > Self.errorLinesKept { errorTail.removeFirst() }
                errLock.unlock()
            }
            group.leave()
        }

        process.waitUntilExit()
        group.wait()
        ChildProcessGuard.detach(process)

        if cancel.isCancelled { throw CancellationMarker() }
        errLock.lock()
        let errText = errorTail.joined(separator: "\n")
        errLock.unlock()
        return (process.terminationStatus, errText)
    }

    private static func readLines(from handle: FileHandle, handler: (String) -> Void) {
        var buffer = Data()
        while true {
            let chunk = handle.availableData
            if chunk.isEmpty { break }
            buffer.append(chunk)
            while let nl = buffer.firstIndex(of: 0x0A) {
                let lineData = buffer[..<nl]
                buffer = Data(buffer[buffer.index(after: nl)...])
                if var line = String(data: lineData, encoding: .utf8) {
                    if line.hasSuffix("\r") { line.removeLast() }
                    handler(line)
                }
            }
        }
        if !buffer.isEmpty, var line = String(data: buffer, encoding: .utf8) {
            if line.hasSuffix("\r") { line.removeLast() }
            handler(line)
        }
    }

    private func fileSize(_ path: String) -> Int64 {
        (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? NSNumber)?.int64Value ?? 0
    }

    private func tryDelete(_ path: String?) {
        guard let path = path else { return }
        try? FileManager.default.removeItem(atPath: path)
    }

    private func copyDates(from: String, to: String) {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: from) else { return }
        var updates: [FileAttributeKey: Any] = [:]
        if let created = attrs[.creationDate] { updates[.creationDate] = created }
        if let modified = attrs[.modificationDate] { updates[.modificationDate] = modified }
        if !updates.isEmpty {
            try? FileManager.default.setAttributes(updates, ofItemAtPath: to)
        }
    }
}
