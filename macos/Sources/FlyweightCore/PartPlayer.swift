import Foundation
import Darwin

/// Plays one part of a video with its sound for the trim controls to draw.
/// Uses two ffmpeg processes: raw BGRA (`bgr0`) video frames + 48 kHz stereo PCM audio,
/// paced by the CoreAudio playback clock.
public final class PartPlayer {
    public static let surround = "0x101010"
    private static let ahead = 4
    private static let patience = 0.25
    private static let mostFramesASecond = 60.0
    private static let fewestSteadyFramesASecond = 20.0
    private static let assumedFramesASecond = 30.0

    private final class Picture {
        var dots: [UInt8]
        var index: Int = 0
        init(byteCount: Int) { self.dots = [UInt8](repeating: 0, count: byteCount) }
    }

    private final class BlockingQueue<T> {
        private let condition = NSCondition()
        private var items: [T] = []
        private var closed = false

        func add(_ item: T) {
            condition.lock()
            items.append(item)
            condition.signal()
            condition.unlock()
        }

        func tryTake() -> T? {
            condition.lock()
            defer { condition.unlock() }
            return items.isEmpty ? nil : items.removeFirst()
        }

        func take(cancel: CancelToken) -> T? {
            condition.lock()
            defer { condition.unlock() }
            while items.isEmpty && !closed && !cancel.isCancelled {
                condition.wait(until: Date(timeIntervalSinceNow: 0.02))
            }
            if closed || cancel.isCancelled || items.isEmpty { return nil }
            return items.removeFirst()
        }

        var count: Int {
            condition.lock()
            defer { condition.unlock() }
            return items.count
        }

        func close() {
            condition.lock()
            closed = true
            condition.broadcast()
            condition.unlock()
        }
    }

    private final class Run {
        let lock = NSLock()
        let stopping = CancelToken()
        let spare = BlockingQueue<Picture>()
        let ready = BlockingQueue<Picture>()

        var dueIndex: Int = 0
        var hasPlentyReady: Bool = false
        var pictures: Process?
        var sounds: Process?
        var sound: SoundOut?
        var picturesRead: Int = 0
        var picturesOver: Bool = false
        var couldNotRead: Bool = false
        var soundReady: Bool = false
    }

    private let tools: FFmpegTools
    private let input: String
    private let media: MediaInfo

    public var newSound: () -> SoundOut? = { SoundOut() }
    public let framesPerSecond: Double
    public private(set) var width: Int = 0
    public private(set) var height: Int = 0
    public private(set) var seconds: Double = 0

    private var run: Run?
    private var length: Double = 0
    private var started = false
    private var waiting = false
    private var heard = 0.0
    private var clockFrom = 0.0
    private var watchStart: DispatchTime?
    private var watchElapsed = 0.0
    private var next: Picture?
    private var showing: Picture?

    public init(tools: FFmpegTools, input: String, media: MediaInfo) {
        self.tools = tools
        self.input = input
        self.media = media
        self.framesPerSecond = Self.rateFor(media.video?.fps ?? 0)
    }

    deinit {
        stop()
    }

    public var isPlaying: Bool { run != nil }

    public var hasEnded: Bool {
        guard let run = run else { return false }
        if started { return now(run) >= length }
        run.lock.lock()
        let ended = run.picturesOver && run.picturesRead == 0 && !run.couldNotRead
        run.lock.unlock()
        return ended
    }

    public var hasFailed: Bool {
        guard let run = run else { return false }
        run.lock.lock()
        let failed = run.picturesOver && run.couldNotRead
        run.lock.unlock()
        return failed
    }

    public func play(from: Double, length: Double, width: Int, height: Int, toneMap: Bool? = nil) {
        stop()

        let currentRun = Run()
        self.width = width
        self.height = height
        self.length = length
        let byteCount = width * height * 4
        for _ in 0..<(Self.ahead + 2) {
            currentRun.spare.add(Picture(byteCount: byteCount))
        }

        let useToneMap = toneMap ?? (media.video?.isHdr ?? false)
        let pictureArgs = Self.pictureArgs(
            input: input, media: media, from: from, length: length,
            width: width, height: height, fps: framesPerSecond, toneMap: useToneMap
        )
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            self?.readPictures(run: currentRun, args: pictureArgs)
        }

        if !media.audio.isEmpty {
            let soundArgs = Self.soundArgs(input: input, media: media, from: from, length: length)
            DispatchQueue.global(qos: .userInteractive).async { [weak self] in
                self?.feedSound(run: currentRun, args: soundArgs)
            }
        } else {
            currentRun.lock.lock()
            currentRun.soundReady = true
            currentRun.lock.unlock()
        }

        self.run = currentRun
    }

    /// Returns the raw `bgr0` frame bytes due right now, or nil if the current picture is still due.
    public func nextPicture() -> [UInt8]? {
        guard let run = run else { return nil }

        if !started {
            run.lock.lock()
            let sReady = run.soundReady
            run.lock.unlock()
            if run.ready.count == 0 || !sReady { return nil }
            started = true
            go(run)
        }

        let currentNow = now(run)
        run.lock.lock()
        run.dueIndex = Int(currentNow * framesPerSecond)
        let hadPlentyReady = run.hasPlentyReady
        let picturesOver = run.picturesOver
        run.lock.unlock()

        var newest: Picture? = nil
        while true {
            if next == nil {
                guard let taken = run.ready.tryTake() else { break }
                next = taken
            }
            if Double(next!.index) / framesPerSecond > currentNow { break }
            if let prev = newest { run.spare.add(prev) }
            newest = next
            next = nil
        }

        if let newest = newest {
            if let prev = showing { run.spare.add(prev) }
            showing = newest
            seconds = Double(newest.index) / framesPerSecond
        }

        let awaited = showing == nil ? 0 : showing!.index + 1
        let late = !hadPlentyReady && next == nil && !picturesOver && currentNow > Double(awaited) / framesPerSecond + Self.patience
        if late != waiting {
            waiting = late
            if late { hold(run) } else { go(run) }
        }
        return newest?.dots
    }

    public func stop() {
        let currentRun = run
        run = nil
        started = false
        waiting = false
        next = nil
        showing = nil
        heard = 0
        clockFrom = 0
        seconds = 0
        watchStart = nil
        watchElapsed = 0

        guard let run = currentRun else { return }
        run.stopping.cancel()
        run.spare.close()
        run.ready.close()

        run.lock.lock()
        let picProc = run.pictures
        let sndProc = run.sounds
        let snd = run.sound
        run.pictures = nil
        run.sounds = nil
        run.sound = nil
        run.lock.unlock()

        if let p = picProc { ChildProcessGuard.kill(p) }
        if let s = sndProc { ChildProcessGuard.kill(s) }
        snd?.close()
    }

    private func go(_ run: Run) {
        if watchStart == nil { watchStart = .now() }
        run.lock.lock()
        let snd = run.sound
        run.lock.unlock()
        snd?.resume()
    }

    private func hold(_ run: Run) {
        if let start = watchStart {
            watchElapsed += Double(DispatchTime.now().uptimeNanoseconds - start.uptimeNanoseconds) / 1e9
            watchStart = nil
        }
        run.lock.lock()
        let snd = run.sound
        run.lock.unlock()
        snd?.pause()
    }

    private func elapsedWatch() -> Double {
        guard let start = watchStart else { return watchElapsed }
        return watchElapsed + Double(DispatchTime.now().uptimeNanoseconds - start.uptimeNanoseconds) / 1e9
    }

    private func now(_ run: Run) -> Double {
        run.lock.lock()
        let snd = run.sound
        run.lock.unlock()
        let currentHeard = snd?.seconds ?? 0
        if currentHeard != heard {
            if currentHeard > heard {
                clockFrom += currentHeard - heard
                watchElapsed = 0
                if watchStart != nil { watchStart = .now() }
            }
            heard = currentHeard
        }
        return clockFrom + elapsedWatch()
    }

    private func readPictures(run: Run, args: [String]) {
        defer {
            run.lock.lock()
            run.picturesOver = true
            let proc = run.pictures
            run.pictures = nil
            run.lock.unlock()
            if let p = proc { ChildProcessGuard.kill(p) }
        }

        guard let (ffmpeg, stdoutFd) = startProcess(run: run, args: args, isPicture: true) else {
            run.lock.lock()
            run.couldNotRead = !run.stopping.isCancelled
            run.lock.unlock()
            return
        }

        var index = 0
        var more = true
        while more && !run.stopping.isCancelled {
            var picture = run.spare.tryTake()
            let hadToWait = picture == nil
            if hadToWait {
                run.lock.lock()
                run.hasPlentyReady = true
                run.lock.unlock()
                picture = run.spare.take(cancel: run.stopping)
                run.lock.lock()
                run.hasPlentyReady = false
                run.lock.unlock()
            }
            guard let pic = picture else { break }

            repeat {
                let got = Self.fill(fd: stdoutFd, buffer: &pic.dots, count: pic.dots.count)
                more = got == pic.dots.count
                if !more { break }
                pic.index = index
                index += 1
                run.lock.lock()
                run.picturesRead += 1
                let due = run.dueIndex
                run.lock.unlock()
                if !(hadToWait && pic.index < due) { break }
            } while !run.stopping.isCancelled

            if more { run.ready.add(pic) }
        }

        ffmpeg.waitUntilExit()
        ChildProcessGuard.detach(ffmpeg)
        run.lock.lock()
        run.couldNotRead = run.picturesRead == 0 && ffmpeg.terminationStatus != 0
        run.lock.unlock()
    }

    private func feedSound(run: Run, args: [String]) {
        defer {
            run.lock.lock()
            run.soundReady = true
            let proc = run.sounds
            run.sounds = nil
            run.lock.unlock()
            if let p = proc { ChildProcessGuard.kill(p) }
        }

        guard let sound = newSound(), sound.open() else { return }
        run.lock.lock()
        if run.stopping.isCancelled {
            run.lock.unlock()
            sound.close()
            return
        }
        run.sound = sound
        run.lock.unlock()

        guard let (ffmpeg, stdoutFd) = startProcess(run: run, args: args, isPicture: false) else { return }
        var block = [UInt8](repeating: 0, count: SoundOut.blockBytes)
        while !run.stopping.isCancelled {
            let filled = Self.fill(fd: stdoutFd, buffer: &block, count: block.count)
            if filled <= 0 { break }
            if !sound.write(block, count: filled, cancel: run.stopping) { break }
            run.lock.lock()
            run.soundReady = true
            run.lock.unlock()
        }
        ChildProcessGuard.detach(ffmpeg)
    }

    private func startProcess(run: Run, args: [String], isPicture: Bool) -> (Process, Int32)? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tools.ffmpeg)
        process.arguments = args
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        process.standardInput = FileHandle.nullDevice

        do {
            try process.run()
        } catch {
            return nil
        }

        ChildProcessGuard.attach(process)
        run.lock.lock()
        if run.stopping.isCancelled {
            run.lock.unlock()
            ChildProcessGuard.kill(process)
            return nil
        }
        if isPicture { run.pictures = process } else { run.sounds = process }
        run.lock.unlock()
        return (process, pipe.fileHandleForReading.fileDescriptor)
    }

    private static func fill(fd: Int32, buffer: inout [UInt8], count: Int) -> Int {
        var filled = 0
        buffer.withUnsafeMutableBytes { raw in
            guard let base = raw.baseAddress else { return }
            while filled < count {
                let n = Darwin.read(fd, base.advanced(by: filled), count - filled)
                if n <= 0 {
                    if n < 0 && errno == EINTR { continue }
                    break
                }
                filled += n
            }
        }
        return filled
    }

    public static func rateFor(_ fps: Double) -> Double {
        fps >= fewestSteadyFramesASecond ? min(fps, mostFramesASecond) : assumedFramesASecond
    }

    public static func pictureArgs(
        input: String,
        media: MediaInfo,
        from: Double,
        length: Double,
        width: Int,
        height: Int,
        fps: Double,
        toneMap: Bool
    ) -> [String] {
        let (baseArgs, end) = reading(input: input, media: media, from: from, length: length)
        var args = baseArgs
        args.append(contentsOf: ["-map", "0:\(media.video?.index ?? 0)", "-an", "-sn", "-dn"])

        let fpsStr = TrimRange.seconds(fps)
        let wider = "gt(dar,\(width)/\(height))"
        let filters = "trim=end=\(end),fps=\(fpsStr):start_time=0,"
            + "scale='if(\(wider),\(width),max(2,round(\(height)*dar/2)*2))':'if(\(wider),max(2,round(\(width)/dar/2)*2),\(height))',setsar=1"
            + (toneMap ? "," + CommandBuilder.toneMapToSdr : "")
            + ",format=bgr0,pad=\(width):\(height):(ow-iw)/2:(oh-ih)/2:color=\(surround)"
        args.append(contentsOf: ["-vf", filters, "-f", "rawvideo", "-"])
        return args
    }

    public static func soundArgs(input: String, media: MediaInfo, from: Double, length: Double) -> [String] {
        let (baseArgs, _) = reading(input: input, media: media, from: from, length: length)
        var args = baseArgs
        args.append(contentsOf: ["-map", "0:\(media.audio[0].index)", "-vn", "-sn", "-dn"])
        args.append(contentsOf: [
            "-af", "aresample=async=1:first_pts=0", "-ac", "2", "-ar", String(SoundOut.rate),
            "-f", "s16le", "-"
        ])
        return args
    }

    private static func reading(input: String, media: MediaInfo, from: Double, length: Double) -> ([String], String) {
        let runUp = Seeking.runUp(media: media, seconds: from)
        let end = TrimRange.seconds(runUp + length)
        var args = [
            "-hide_banner", "-nostdin", "-loglevel", "error",
            "-ss", TrimRange.seconds(from - runUp), "-t", end, "-i", input
        ]
        if runUp > 0 { args.append(contentsOf: ["-ss", TrimRange.seconds(runUp)]) }
        return (args, end)
    }
}
