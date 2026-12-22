import Foundation

/// A problem worth showing to the user as-is. The message must make sense on its own.
public struct CompressionError: Error, LocalizedError, Equatable {
    public let message: String
    public let details: String?

    public init(_ message: String, details: String? = nil) {
        self.message = message
        self.details = details
    }

    public var errorDescription: String? { message }
}

public enum LevelId: Int, Codable, CaseIterable, Equatable {
    case light = 0
    case balanced = 1
    case maximum = 2

    public var displayName: String {
        switch self {
        case .light: return "Light"
        case .balanced: return "Balanced"
        case .maximum: return "Maximum"
        }
    }

    public var cliName: String {
        switch self {
        case .light: return "light"
        case .balanced: return "balanced"
        case .maximum: return "maximum"
        }
    }

    public static func parse(_ text: String) -> LevelId? {
        switch text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "light": return .light
        case "balanced": return .balanced
        case "maximum": return .maximum
        default: return nil
        }
    }
}

public enum VideoCodec: Int, Codable, CaseIterable, Equatable {
    case h264 = 0
    case hevc = 1
    case av1 = 2
}

/// What the user asked for. Auto means Apple hardware (VideoToolbox), falling back to the processor.
public enum EncoderChoice: Int, Codable, Equatable {
    case auto = 0
    case cpu = 1
}

/// The encoder actually used for an attempt.
public enum EncoderKind: Equatable {
    case videoToolbox
    case nvenc
    case cpu
}

/// Everything a compression level does.
public struct LevelSettings: Codable, Equatable {
    public static let audioKeep = 0
    public static let audioRemove = -1

    public var codec: VideoCodec
    public var encoder: EncoderChoice
    /// On the GPU constant-quality scale; lower is better and bigger.
    public var quality: Int
    /// Limit for the shorter side in pixels. 0 keeps the original.
    public var maxShortSide: Int
    /// 0 keeps the original.
    public var maxFps: Int
    /// Stereo AAC bitrate limit, or audioKeep (0), or audioRemove (-1).
    public var audioKbps: Int
    /// When above 0, aim for this file size instead of a quality.
    public var targetSizeMb: Int
    public var extraArgs: String

    enum CodingKeys: String, CodingKey {
        case codec = "Codec"
        case encoder = "Encoder"
        case quality = "Quality"
        case maxShortSide = "MaxShortSide"
        case maxFps = "MaxFps"
        case audioKbps = "AudioKbps"
        case targetSizeMb = "TargetSizeMb"
        case extraArgs = "ExtraArgs"
    }

    public init(
        codec: VideoCodec = .hevc,
        encoder: EncoderChoice = .auto,
        quality: Int = 34,
        maxShortSide: Int = 0,
        maxFps: Int = 0,
        audioKbps: Int = 128,
        targetSizeMb: Int = 0,
        extraArgs: String = ""
    ) {
        self.codec = codec
        self.encoder = encoder
        self.quality = quality
        self.maxShortSide = maxShortSide
        self.maxFps = maxFps
        self.audioKbps = audioKbps
        self.targetSizeMb = targetSizeMb
        self.extraArgs = extraArgs
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        codec = try c.decodeIfPresent(VideoCodec.self, forKey: .codec) ?? .hevc
        encoder = try c.decodeIfPresent(EncoderChoice.self, forKey: .encoder) ?? .auto
        quality = try c.decodeIfPresent(Int.self, forKey: .quality) ?? Presets.defaultQuality(codec)
        maxShortSide = try c.decodeIfPresent(Int.self, forKey: .maxShortSide) ?? 0
        maxFps = try c.decodeIfPresent(Int.self, forKey: .maxFps) ?? 0
        audioKbps = try c.decodeIfPresent(Int.self, forKey: .audioKbps) ?? 128
        targetSizeMb = try c.decodeIfPresent(Int.self, forKey: .targetSizeMb) ?? 0
        extraArgs = try c.decodeIfPresent(String.self, forKey: .extraArgs) ?? ""
    }

    public func sameAs(_ other: LevelSettings?) -> Bool {
        guard let other = other else { return false }
        return self == other
    }
}

/// A preset the user made, such as "Discord", alongside the three built-in levels.
public struct CustomPreset: Codable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var settings: LevelSettings

    enum CodingKeys: String, CodingKey {
        case id = "Id"
        case name = "Name"
        case settings = "Settings"
    }

    public init(id: String, name: String, settings: LevelSettings) {
        self.id = id
        self.name = name
        self.settings = settings
    }
}

public enum Presets {
    private static let defaultCodec: VideoCodec = .hevc
    private static let defaultAudioKbps = 128

    // Order: H.264, H.265, AV1. Matches Windows VMAF-tuned defaults.
    private static let qualityByCodec = [32, 34, 44]
    private static let cpuCrfOffset = [-6, -7, 3]

    public static func defaultQuality(_ codec: VideoCodec) -> Int {
        qualityByCodec[codec.rawValue]
    }

    public static func cpuCrf(_ codec: VideoCodec, quality: Int) -> Int {
        quality + cpuCrfOffset[codec.rawValue]
    }

    /// Maps Flyweight's GPU quality scale (lower = better) onto Apple VideoToolbox's
    /// -q:v scale (1..100, higher = better). Initial mapping tuned near VMAF parity;
    /// calibrate against real footage on Apple Silicon.
    public static func videoToolboxQuality(_ codec: VideoCodec, quality: Int) -> Int {
        let base = codec == .h264 ? 58 : 56
        let delta = defaultQuality(codec) - quality
        return max(1, min(100, base + delta * 2))
    }

    public static func isPresetQuality(_ codec: VideoCodec, quality: Int) -> Bool {
        defaultQuality(codec) == quality
    }

    public static func isRetiredDefault(_ level: LevelId, _ settings: LevelSettings) -> Bool {
        var retired = LevelSettings(codec: .hevc, encoder: .auto, quality: 0, maxShortSide: 0, maxFps: 0, audioKbps: 0, targetSizeMb: 0, extraArgs: "")
        switch level {
        case .light:
            retired.quality = 28
            retired.audioKbps = 192
        case .balanced:
            retired.quality = 31
            retired.maxShortSide = 1080
            retired.audioKbps = 128
        case .maximum:
            retired.quality = 34
            retired.maxShortSide = 720
            retired.maxFps = 30
            retired.audioKbps = 96
        }
        return settings.sameAs(retired)
    }

    public static func `default`(_ level: LevelId) -> LevelSettings {
        var settings = LevelSettings(
            codec: defaultCodec,
            encoder: .auto,
            quality: defaultQuality(defaultCodec),
            maxShortSide: 0,
            maxFps: 0,
            audioKbps: defaultAudioKbps,
            targetSizeMb: 0,
            extraArgs: ""
        )
        switch level {
        case .light:
            break
        case .balanced:
            settings.maxShortSide = 1080
        case .maximum:
            settings.maxShortSide = 720
            settings.maxFps = 30
        }
        return settings
    }
}

public enum LevelText {
    public static func caption(_ settings: LevelSettings) -> String {
        let muted = settings.audioKbps == LevelSettings.audioRemove
        if settings.targetSizeMb > 0 {
            return muted ? "Under \(settings.targetSizeMb) MB, no audio" : "Under \(settings.targetSizeMb) MB"
        }
        let hasFps = settings.maxFps > 0
        var text = settings.maxShortSide > 0
            ? (hasFps || muted ? "\(settings.maxShortSide)p" : "Up to \(settings.maxShortSide)p")
            : "Full resolution"
        if hasFps { text += ", \(settings.maxFps) fps" }
        if muted { text += ", no audio" }
        return text
    }

    public static func levelName(_ level: LevelId) -> String {
        level.displayName
    }

    public static func cardTitle(_ level: LevelId, _ settings: LevelSettings) -> String {
        let name = levelName(level)
        return settings.sameAs(Presets.default(level)) ? name : "\(name) · custom"
    }

    public static func cardCaption(_ level: LevelId, _ settings: LevelSettings) -> String {
        let def = Presets.default(level)
        let cap = caption(settings)
        if settings.sameAs(def) || cap != caption(def) { return cap }

        var extras: [String] = []
        if settings.codec != def.codec { extras.append(codecName(settings.codec)) }
        if settings.encoder == .cpu { extras.append("processor") }
        if settings.audioKbps != def.audioKbps && settings.audioKbps != LevelSettings.audioRemove {
            extras.append(settings.audioKbps == LevelSettings.audioKeep ? "original audio" : "\(settings.audioKbps) kbps audio")
        }
        if settings.quality != Presets.defaultQuality(settings.codec) { extras.append("quality \(settings.quality)") }
        if !settings.extraArgs.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { extras.append("extra options") }

        return extras.isEmpty ? cap : "\(cap) · \(extras.joined(separator: ", "))"
    }

    public static func menuLabel(_ level: LevelId, _ settings: LevelSettings) -> String {
        let name = levelName(level)
        let cap = cardCaption(level, settings)
        let detail = "\(cap.prefix(1).lowercased())\(cap.dropFirst())"
        return settings.sameAs(Presets.default(level))
            ? "\(name) (\(detail))"
            : "\(name) (custom: \(detail))"
    }

    public static func summary(_ level: LevelId, _ settings: LevelSettings) -> String {
        if settings.sameAs(Presets.default(level)) {
            switch level {
            case .light: return "Keeps the full resolution and frame rate, and still shrinks the file a lot."
            case .balanced: return "Keeps the frame rate, and brings anything larger down to 1080p."
            case .maximum: return "The smallest files: brings video down to 720p at 30 fps."
            }
        }
        return "Custom: " + describe(settings)
    }

    public static func describe(_ settings: LevelSettings) -> String {
        var parts = [codecName(settings.codec)]
        parts.append(settings.maxShortSide > 0 ? "up to \(settings.maxShortSide)p" : "full resolution")
        if settings.maxFps > 0 { parts.append("\(settings.maxFps) fps") }
        if settings.audioKbps == LevelSettings.audioRemove {
            parts.append("no audio")
        } else if settings.audioKbps == LevelSettings.audioKeep {
            parts.append("original audio")
        } else {
            parts.append("\(settings.audioKbps) kbps audio")
        }
        if settings.targetSizeMb > 0 { parts.append("under \(settings.targetSizeMb) MB") }
        if settings.encoder == .cpu { parts.append("on the processor") }
        return parts.joined(separator: " · ")
    }

    private static func codecName(_ codec: VideoCodec) -> String {
        switch codec {
        case .h264: return "H.264"
        case .hevc: return "H.265"
        case .av1: return "AV1"
        }
    }
}
