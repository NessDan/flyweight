import Foundation

public struct PixelRect: Equatable {
    public let x: Int
    public let y: Int
    public let width: Int
    public let height: Int

    public init(x: Int, y: Int, width: Int, height: Int) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

/// The part of the picture to keep, as fractions of the picture the way it's shown.
public struct CropArea: Equatable {
    public static let whole = try! CropArea(left: 0, top: 0, right: 1, bottom: 1)

    public let left: Double
    public let top: Double
    public let right: Double
    public let bottom: Double

    public init(left: Double, top: Double, right: Double, bottom: Double) throws {
        guard Self.isFraction(left), Self.isFraction(top), Self.isFraction(right), Self.isFraction(bottom),
              right > left, bottom > top else {
            throw CompressionError("A crop has to be a box inside the picture.")
        }
        self.left = Self.settle(left)
        self.top = Self.settle(top)
        self.right = Self.settle(right)
        self.bottom = Self.settle(bottom)
    }

    public var isWhole: Bool { left <= 0 && top <= 0 && right >= 1 && bottom >= 1 }

    public func `in`(width: Int, height: Int) -> PixelRect? {
        guard width >= 2, height >= 2 else { return nil }
        var x = Self.even(left * Double(width))
        var y = Self.even(top * Double(height))
        let w = max(2, right >= 1 ? Self.even(Double(width - x)) : Self.even((right - left) * Double(width)))
        let h = max(2, bottom >= 1 ? Self.even(Double(height - y)) : Self.even((bottom - top) * Double(height)))
        x = min(x, Self.even(Double(width - w)))
        y = min(y, Self.even(Double(height - h)))

        if x == 0 && y == 0 && w >= Self.even(Double(width)) && h >= Self.even(Double(height)) {
            return nil
        }
        return PixelRect(x: x, y: y, width: w, height: h)
    }

    public func shareOf(width: Int, height: Int) -> Double {
        guard let keep = self.in(width: width, height: height), width > 0, height > 0 else { return 1 }
        return Double(keep.width) * Double(keep.height) / (Double(width) * Double(height))
    }

    private static func even(_ value: Double) -> Int {
        Int(floor(value / 2.0 + 1e-6)) * 2
    }

    private static func settle(_ fraction: Double) -> Double {
        fraction < 1e-9 ? 0 : (fraction > 1 - 1e-9 ? 1 : fraction)
    }

    private static func isFraction(_ value: Double) -> Bool {
        value >= 0 && value <= 1
    }
}

/// The part of a video to keep, in seconds from its start, to the millisecond.
public struct TrimRange: Equatable {
    private static let shortestSeconds = 0.001

    public let startSeconds: Double
    public let endSeconds: Double
    public var lengthSeconds: Double { Self.roundMs(endSeconds - startSeconds) }

    public init(startSeconds: Double, endSeconds: Double) throws {
        guard !startSeconds.isNaN, !startSeconds.isInfinite, startSeconds >= 0,
              !endSeconds.isNaN, !endSeconds.isInfinite else {
            throw CompressionError("Invalid trim time.")
        }
        let s = Self.roundMs(startSeconds)
        let e = Self.roundMs(endSeconds)
        guard e - s >= Self.shortestSeconds / 2.0 else {
            throw CompressionError("The end has to come after the start.")
        }
        self.startSeconds = s
        self.endSeconds = e
    }

    public func clampTo(_ durationSeconds: Double) -> TrimRange? {
        if durationSeconds <= 0 || endSeconds <= durationSeconds { return self }
        let end = Self.roundMs(durationSeconds)
        if end - startSeconds < Self.shortestSeconds { return nil }
        return try? TrimRange(startSeconds: startSeconds, endSeconds: end)
    }

    /// A time the way ffmpeg reads it ("0.###" in invariant culture).
    public static func seconds(_ seconds: Double) -> String {
        let rounded = roundMs(seconds)
        let normalized = rounded == 0 ? 0.0 : rounded
        let s = String(format: "%.3f", locale: Format.posixLocale, normalized)
        var end = s.endIndex
        while end > s.startIndex && s[s.index(before: end)] == "0" {
            end = s.index(before: end)
        }
        if end > s.startIndex && s[s.index(before: end)] == "." {
            end = s.index(before: end)
        }
        return String(s[..<end])
    }

    private static func roundMs(_ seconds: Double) -> Double {
        (seconds * 1000.0).rounded(.toNearestOrAwayFromZero) / 1000.0
    }
}

public enum TrimHandle: Equatable {
    case start
    case end
}

public final class TrimSelection {
    private static let assumedFps = 30.0
    private static let shortestSeconds = 0.1
    private static let slack = 1e-6

    public let duration: Double
    public let frameSeconds: Double
    public let minLength: Double
    public private(set) var start: Double = 0
    public private(set) var end: Double

    public var length: Double { Self.roundMs(end - start) }
    public var isWholeVideo: Bool { start <= 0 && end >= duration }

    public init(durationSeconds: Double, fps: Double) {
        self.duration = Self.roundMs(max(durationSeconds, 0))
        self.frameSeconds = 1.0 / (fps > 0 ? fps : Self.assumedFps)
        self.minLength = min(self.duration, Self.roundMs(max(self.frameSeconds, Self.shortestSeconds)))
        self.end = self.duration
    }

    public subscript(_ handle: TrimHandle) -> Double {
        handle == .start ? start : end
    }

    public func move(_ handle: TrimHandle, to seconds: Double) {
        if seconds.isNaN { return }
        if handle == .start {
            start = Self.roundMs(max(0, min(seconds, end - minLength)))
        } else {
            end = Self.roundMs(min(duration, max(seconds, start + minLength)))
        }
    }

    public func nudge(_ handle: TrimHandle, frames: Int) {
        let frame = ceil(self[handle] / frameSeconds - Self.slack) + Double(frames)
        move(handle, to: Self.justBefore(frame * frameSeconds))
    }

    public func moveOnto(_ handle: TrimHandle, seconds: Double) {
        if handle == .start {
            move(handle, to: Self.justBefore(seconds))
        } else {
            move(handle, to: Self.justBefore((ceil(seconds / frameSeconds - Self.slack) + 1) * frameSeconds))
        }
    }

    public func frameShown(at seconds: Double, picturesPerSecond: Double) -> Double {
        Self.justBefore((ceil(Self.nextPicture(seconds, picturesPerSecond) / frameSeconds - Self.slack) - 1) * frameSeconds)
    }

    public func moveOntoShown(_ handle: TrimHandle, seconds: Double, picturesPerSecond: Double) {
        let target = handle == .start
            ? frameShown(at: seconds, picturesPerSecond: picturesPerSecond)
            : Self.justBefore(Self.nextPicture(seconds, picturesPerSecond))
        move(handle, to: target)
    }

    public func previewTime(_ handle: TrimHandle) -> Double {
        handle == .start ? start : max(0, Self.justBefore(end - frameSeconds))
    }

    public func toRange(fileSeconds: Double = 0) -> TrimRange? {
        if isWholeVideo { return nil }
        let targetEnd = end >= duration ? max(end, fileSeconds) : end
        return try? TrimRange(startSeconds: start, endSeconds: targetEnd)
    }

    private static func nextPicture(_ seconds: Double, _ picturesPerSecond: Double) -> Double {
        seconds + 0.5 / picturesPerSecond
    }

    private static func justBefore(_ seconds: Double) -> Double {
        floor(seconds * 1000.0 + slack) / 1000.0
    }

    private static func roundMs(_ seconds: Double) -> Double {
        (seconds * 1000.0).rounded(.toNearestOrAwayFromZero) / 1000.0
    }
}

public enum Seeking {
    public static let longestRunUp = 10.0

    public static func runUp(media: MediaInfo?, seconds: Double) -> Double {
        if let media = media, media.hasKeyframeIndex { return 0 }
        return max(0, min(seconds, longestRunUp))
    }
}
