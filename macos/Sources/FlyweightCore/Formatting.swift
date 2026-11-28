import Foundation

public enum Format {
    public static let posixLocale = Locale(identifier: "en_US_POSIX")
    private static let mb = 1024.0 * 1024.0
    private static let gb = mb * 1024.0

    public static func size(_ bytes: Int64) -> String {
        let b = Double(bytes)
        if b >= gb { return String(format: "%.1f GB", locale: posixLocale, b / gb) }
        if b >= 10 * mb { return String(format: "%.0f MB", locale: posixLocale, (b / mb).rounded(.toNearestOrAwayFromZero)) }
        if b >= mb { return String(format: "%.1f MB", locale: posixLocale, b / mb) }
        return String(format: "%.0f KB", locale: posixLocale, (b / 1024.0).rounded(.toNearestOrAwayFromZero))
    }

    public static func clock(_ seconds: Double) -> String {
        let total = Int(seconds.rounded(.toNearestOrEven))
        let hours = total / 3600
        let minutes = (total / 60) % 60
        let secs = total % 60
        return hours > 0
            ? String(format: "%d:%02d:%02d", locale: posixLocale, hours, minutes, secs)
            : String(format: "%d:%02d", locale: posixLocale, minutes, secs)
    }

    public static func timecode(_ seconds: Double, decimals: Int = 3) -> String {
        let clamped = max(seconds, 0)
        if decimals <= 0 {
            let total = Int(clamped.rounded(.toNearestOrAwayFromZero))
            let hours = total / 3600
            let minutes = (total / 60) % 60
            let secs = total % 60
            return hours > 0
                ? String(format: "%d:%02d:%02d", locale: posixLocale, hours, minutes, secs)
                : String(format: "%d:%02d", locale: posixLocale, minutes, secs)
        }
        let scale = Int64(pow(10.0, Double(decimals)).rounded())
        let ticks = Int64((clamped * Double(scale)).rounded(.toNearestOrAwayFromZero))
        let whole = ticks / scale
        let frac = ticks % scale
        let hours = Int(whole / 3600)
        let minutes = Int((whole / 60) % 60)
        let secs = Int(whole % 60)
        let fracStr = String(format: "%0\(decimals)lld", locale: posixLocale, frac)
        return hours > 0
            ? String(format: "%d:%02d:%02d.%@", locale: posixLocale, hours, minutes, secs, fracStr)
            : String(format: "%d:%02d.%@", locale: posixLocale, minutes, secs, fracStr)
    }

    public static func parseTimecode(_ text: String) -> Double? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return nil }
        let normalized = trimmed.replacingOccurrences(of: ",", with: ".")
        let parts = normalized.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        if parts.count > 3 { return nil }

        var total = 0.0
        for (i, part) in parts.enumerated() {
            if part.isEmpty { return nil }
            let isLast = i == parts.count - 1
            if isLast {
                let allowed = CharacterSet(charactersIn: "0123456789.")
                guard part.unicodeScalars.allSatisfy({ allowed.contains($0) }),
                      part.filter({ $0 == "." }).count <= 1,
                      let value = Double(part) else { return nil }
                if i > 0 && value >= 60 { return nil }
                total = total * 60 + value
            } else {
                let digits = CharacterSet(charactersIn: "0123456789")
                guard part.unicodeScalars.allSatisfy({ digits.contains($0) }),
                      let value = Double(part) else { return nil }
                if i > 0 && value >= 60 { return nil }
                total = total * 60 + value
            }
        }
        return total
    }

    public static func part(_ name: String, _ range: TrimRange?) -> String {
        guard let range = range else { return name }
        return "\(name) · \(clock(range.startSeconds)) to \(clock(range.endSeconds))"
    }

    public static func trimmed(_ keptSeconds: Double, bytes: Int64) -> String {
        "Trimmed to \(clock(keptSeconds)) · \(size(bytes))"
    }

    public static func savings(before: Int64, after: Int64) -> String {
        let percent = before > 0 ? Int(((1.0 - Double(after) / Double(before)) * 100.0).rounded(.toNearestOrEven)) : 0
        return "\(size(before)) → \(size(after)) · \(percent)% smaller"
    }
}

public enum OutputNamer {
    public static let suffix = "_compressed"
    public static let trimmedSuffix = "_trimmed"
    public static let croppedSuffix = "_cropped"

    public static func suggest(
        input: String,
        outputFolder: String?,
        exists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) },
        suffix: String = suffix
    ) -> String {
        let inputURL = URL(fileURLWithPath: input)
        let folder: String
        if let custom = outputFolder, !custom.isEmpty {
            folder = custom
        } else {
            folder = inputURL.deletingLastPathComponent().path
        }
        let stem = inputURL.deletingPathExtension().lastPathComponent + suffix
        var candidate = URL(fileURLWithPath: folder).appendingPathComponent("\(stem).mp4").path
        var n = 2
        while exists(candidate) {
            candidate = URL(fileURLWithPath: folder).appendingPathComponent("\(stem) (\(n)).mp4").path
            n += 1
        }
        return candidate
    }

    public static func partPath(_ output: String) -> String {
        output + ".part"
    }
}

public struct ProgressSnapshot: Equatable {
    public let seconds: Double
    public let speed: Double

    public func percent(durationSeconds: Double) -> Double {
        if durationSeconds <= 0 { return 0 }
        return max(0, min(100, seconds / durationSeconds * 100.0))
    }

    public func remaining(durationSeconds: Double) -> Double? {
        if speed <= 0 { return nil }
        return max(0, (durationSeconds - seconds) / speed)
    }
}

public final class ProgressParser {
    private var seconds = 0.0
    private var speed = 0.0

    public init() {}

    public func feed(_ line: String) -> ProgressSnapshot? {
        guard let eq = line.firstIndex(of: "="), eq > line.startIndex else { return nil }
        let key = String(line[..<eq])
        let value = String(line[line.index(after: eq)...]).trimmingCharacters(in: .whitespacesAndNewlines)

        switch key {
        case "out_time_us":
            if let micros = Double(value) { seconds = micros / 1_000_000.0 }
            return nil
        case "speed":
            let cleaned = value.hasSuffix("x") ? String(value.dropLast()) : value
            if let s = Double(cleaned) { speed = s }
            return nil
        case "progress":
            return ProgressSnapshot(seconds: seconds, speed: speed)
        default:
            return nil
        }
    }
}

public enum ProcessArgs {
    /// Splits typed-in options on spaces, treating double-quoted text as one piece.
    public static func split(_ text: String?) -> [String] {
        guard let text = text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return [] }
        var parts: [String] = []
        var current = ""
        var inQuotes = false
        var hasPart = false

        for ch in text {
            if ch == "\"" {
                inQuotes.toggle()
                hasPart = true
            } else if ch.isWhitespace && !inQuotes {
                if hasPart { parts.append(current) }
                current = ""
                hasPart = false
            } else {
                current.append(ch)
                hasPart = true
            }
        }
        if hasPart { parts.append(current) }
        return parts
    }
}

public enum VideoFiles {
    public static let extensions: [String] = [
        ".mp4", ".m4v", ".mov", ".mkv", ".avi", ".wmv", ".webm", ".mpg", ".mpeg", ".mpe", ".m2v",
        ".ts", ".mts", ".m2ts", ".flv", ".f4v", ".3gp", ".3g2", ".ogv", ".vob", ".mxf", ".asf", ".divx"
    ]

    public static let menuExtensions: [String] = extensions.filter { $0 != ".ts" && $0 != ".mts" }

    private static let extensionSet: Set<String> = Set(extensions)

    public static func isVideo(_ path: String) -> Bool {
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        return !ext.isEmpty && extensionSet.contains(".\(ext)")
    }

    public static func isMadeByThisApp(_ path: String) -> Bool {
        path.range(
            of: #"(_compressed|_trimmed)( \(\d+\))?\.mp4$"#,
            options: [.regularExpression, .caseInsensitive]
        ) != nil
    }

    public static func expand(_ paths: [String]) -> [String] {
        var seen: Set<String> = []
        var result: [String] = []
        let fm = FileManager.default

        for path in paths {
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: path, isDirectory: &isDir) else { continue }
            var candidates: [String] = []
            if isDir.boolValue {
                if let entries = try? fm.contentsOfDirectory(atPath: path) {
                    candidates = entries
                        .map { URL(fileURLWithPath: path).appendingPathComponent($0).path }
                        .filter { item in
                            var childDir: ObjCBool = false
                            return fm.fileExists(atPath: item, isDirectory: &childDir)
                                && !childDir.boolValue
                                && isVideo(item)
                                && !isMadeByThisApp(item)
                        }
                        .sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }
                }
            } else if isVideo(path) {
                candidates = [path]
            }

            for file in candidates {
                let key = file.lowercased()
                if seen.insert(key).inserted { result.append(file) }
            }
        }
        return result
    }
}

public enum WindowSizing {
    public static func width(saved: Double, min minWidth: Double, screen: Double) -> Double? {
        guard saved > 0, !saved.isInfinite, !saved.isNaN else { return nil }
        return max(minWidth, min(saved, screen))
    }
}

public enum CliMode: String, Equatable {
    case run = "Run"
    case install = "Install"
    case uninstall = "Uninstall"
}

public struct CliArgs: Equatable {
    private static let levelPrefix = "level="
    private static let presetPrefix = "preset="
    private static let trimPrefix = "trim="

    public var mode: CliMode = .run
    public var quiet: Bool = false
    public var level: LevelId? = nil
    public var presetId: String? = nil
    public var trim: Bool = false
    public var files: [String] = []

    public init(
        mode: CliMode = .run,
        quiet: Bool = false,
        level: LevelId? = nil,
        presetId: String? = nil,
        trim: Bool = false,
        files: [String] = []
    ) {
        self.mode = mode
        self.quiet = quiet
        self.level = level
        self.presetId = presetId
        self.trim = trim
        self.files = files
    }

    public static func parse(_ args: [String]) -> CliArgs {
        var result = CliArgs()
        var i = 0
        while i < args.count {
            switch args[i].lowercased() {
            case "--install":
                result.mode = .install
            case "--uninstall":
                result.mode = .uninstall
            case "--quiet":
                result.quiet = true
            case "--level":
                if i + 1 < args.count {
                    i += 1
                    result.level = LevelId.parse(args[i])
                }
            case "--preset":
                if i + 1 < args.count {
                    i += 1
                    result.presetId = args[i]
                }
            case "--trim":
                result.trim = true
            default:
                // macOS LaunchServices passes -psn_... when launched from Finder.
                if !args[i].hasPrefix("-psn_") {
                    result.files.append(args[i])
                }
            }
            i += 1
        }
        return result
    }

    public func toMessage() -> String {
        var lines = [
            Self.levelPrefix + (level?.displayName ?? ""),
            Self.presetPrefix + (presetId ?? "")
        ]
        if trim {
            lines.append(contentsOf: files.map { Self.trimPrefix + $0 })
        } else {
            lines.append(contentsOf: files)
        }
        return lines.joined(separator: "\n")
    }

    public static func fromMessage(_ message: String) -> CliArgs {
        var lines = message.split(separator: "\n", omittingEmptySubsequences: true).map(String.init)
        var result = CliArgs()
        if let first = lines.first, first.hasPrefix(levelPrefix) {
            result.level = LevelId.parse(String(first.dropFirst(levelPrefix.count)))
            lines.removeFirst()
        }
        if let first = lines.first, first.hasPrefix(presetPrefix) {
            let id = String(first.dropFirst(presetPrefix.count))
            result.presetId = id.isEmpty ? nil : id
            lines.removeFirst()
        }
        result.trim = !lines.isEmpty && lines.allSatisfy { $0.hasPrefix(trimPrefix) }
        result.files = result.trim ? lines.map { String($0.dropFirst(trimPrefix.count)) } : lines
        return result
    }
}
