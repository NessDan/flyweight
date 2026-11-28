import Foundation

public struct FrameGrabTimeoutError: Error {
    public let message = "Getting a picture of this video took too long."
}

/// Pulls single pictures out of a video with ffmpeg, for choosing where to trim.
public final class FrameGrabber {
    private static let firstReach = 2.0
    private static let reachGrowth = 5.0
    private static let hair = 0.0000005

    private let ffmpeg: String
    private let ffprobe: String
    private let input: String
    private let media: MediaInfo
    private let streamIndex: Int

    private let stateLock = NSLock()
    private var _toneMap: Bool
    private var _lean = true
    private var _quickWorks = true

    public var timeLimitSeconds: TimeInterval = 30.0

    public var toneMaps: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _toneMap
    }

    public init(tools: FFmpegTools, input: String, media: MediaInfo) {
        self.ffmpeg = tools.ffmpeg
        self.ffprobe = tools.ffprobe
        self.input = input
        self.media = media
        self.streamIndex = media.video?.index ?? 0
        self._toneMap = media.video?.isHdr ?? false
    }

    public func grab(seconds: Double, height: Int, exact originalExact: Bool, cancel: CancelToken) throws -> Data? {
        if cancel.isCancelled { return nil }
        stateLock.lock()
        var exact = _quickWorks ? originalExact : true
        stateLock.unlock()

        while true {
            stateLock.lock()
            let toneMap = _toneMap
            let lean = _lean
            stateLock.unlock()

            let runUp = Seeking.runUp(media: media, seconds: seconds)
            let args = Self.buildArgs(
                input: input,
                streamIndex: streamIndex,
                seconds: seconds,
                height: height,
                exact: exact,
                toneMap: toneMap,
                lean: lean,
                runUp: runUp
            )
            let (data, worked) = try run(program: ffmpeg, args: args, cancel: cancel)
            if worked { return data.isEmpty ? nil : data }

            stateLock.lock()
            if !exact {
                _quickWorks = false
                exact = true
                stateLock.unlock()
            } else if toneMap {
                _toneMap = false
                stateLock.unlock()
            } else if lean {
                _lean = false
                stateLock.unlock()
            } else {
                stateLock.unlock()
                return nil
            }
        }
    }

    public static func buildArgs(
        input: String,
        streamIndex: Int,
        seconds rawSeconds: Double,
        height: Int,
        exact: Bool,
        toneMap: Bool,
        lean: Bool,
        runUp rawRunUp: Double
    ) -> [String] {
        var args = ["-hide_banner", "-nostdin", "-loglevel", "error"]
        let seconds = max(rawSeconds, 0)
        let runUp = exact ? rawRunUp : 0.0

        if lean { args.append(contentsOf: ["-probesize", "2M", "-analyzeduration", "200000"]) }
        if !exact { args.append(contentsOf: ["-skip_frame", "nokey", "-noaccurate_seek"]) }
        args.append(contentsOf: ["-ss", TrimRange.seconds(seconds - runUp), "-i", input])
        if runUp > 0 { args.append(contentsOf: ["-ss", TrimRange.seconds(runUp)]) }
        args.append(contentsOf: ["-map", "0:\(streamIndex)", "-an", "-sn", "-dn"])
        if !exact { args.append(contentsOf: ["-fps_mode", "passthrough"]) }

        let filters = "scale='max(2,round(oh*dar/2)*2)':'min(\(height),ih)',setsar=1"
            + (toneMap ? "," + CommandBuilder.toneMapToSdr : "")
            + ",format=bgr24"
        args.append(contentsOf: ["-frames:v", "1", "-vf", filters, "-f", "image2pipe", "-c:v", "bmp", "-"])
        return args
    }

    public func lastFrameBefore(_ seconds: Double, cancel: CancelToken) -> Double? {
        if cancel.isCancelled || seconds <= 0 { return nil }
        let fileStart = media.startSeconds
        var reach = Self.firstReach

        while true {
            let from = max(0, seconds - reach)
            let args = [
                "-v", "error", "-select_streams", String(streamIndex),
                "-read_intervals", "\(Self.clock(from + fileStart))%\(Self.clock(seconds + fileStart))",
                "-show_entries", "packet=pts_time", "-of", "csv=p=0", "-i", input
            ]
            guard let (data, worked) = try? run(program: ffprobe, args: args, cancel: cancel), worked else {
                return nil
            }
            let listed = String(data: data, encoding: .ascii) ?? ""
            var last: Double? = nil
            for line in listed.split(separator: "\n") {
                let first = line.split(separator: ",").first.map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) } ?? ""
                guard let onFileClock = Double(first) else { continue }
                let time = onFileClock - fileStart
                if time < seconds - Self.hair && (last == nil || time > last!) {
                    last = time
                }
            }
            if let last = last {
                return max(0, floor(last * 1000.0 + 0.001) / 1000.0)
            }
            if from <= 0 { return nil }
            reach *= Self.reachGrowth
        }
    }

    private static func clock(_ seconds: Double) -> String {
        let s = String(format: "%.6f", locale: Format.posixLocale, seconds)
        var end = s.endIndex
        while end > s.startIndex && s[s.index(before: end)] == "0" { end = s.index(before: end) }
        if end > s.startIndex && s[s.index(before: end)] == "." { end = s.index(before: end) }
        return String(s[..<end])
    }

    private func run(program: String, args: [String], cancel: CancelToken) throws -> (Data, Bool) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: program)
        process.arguments = args
        let outPipe = Pipe()
        process.standardOutput = outPipe
        process.standardError = FileHandle.nullDevice
        process.standardInput = FileHandle.nullDevice

        do {
            try process.run()
        } catch {
            return (Data(), false)
        }

        ChildProcessGuard.attach(process)
        cancel.onCancel { ChildProcessGuard.kill(process) }

        let timeoutLock = NSLock()
        var timedOut = false
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        timer.schedule(deadline: .now() + timeLimitSeconds)
        timer.setEventHandler {
            timeoutLock.lock()
            timedOut = true
            timeoutLock.unlock()
            ChildProcessGuard.kill(process)
        }
        timer.resume()

        let data = outPipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        timer.cancel()
        ChildProcessGuard.detach(process)

        if cancel.isCancelled { return (Data(), false) }
        timeoutLock.lock()
        let didTimeout = timedOut
        timeoutLock.unlock()
        if didTimeout { throw FrameGrabTimeoutError() }

        return (data, process.terminationStatus == 0)
    }
}
