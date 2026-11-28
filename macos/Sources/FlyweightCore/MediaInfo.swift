import Foundation

public struct VideoStreamInfo: Equatable {
    public var index: Int
    public var codec: String?
    public var width: Int
    public var height: Int
    public var rotation: Int
    public var fps: Double
    public var pixFmt: String?
    public var colorRange: String?
    public var colorTransfer: String?
    public var colorPrimaries: String?
    public var fieldOrder: String?
    public var endSeconds: Double
    public var startSeconds: Double
    public var pixelAspect: Double

    public init(
        index: Int = 0,
        codec: String? = nil,
        width: Int = 0,
        height: Int = 0,
        rotation: Int = 0,
        fps: Double = 0,
        pixFmt: String? = nil,
        colorRange: String? = nil,
        colorTransfer: String? = nil,
        colorPrimaries: String? = nil,
        fieldOrder: String? = nil,
        endSeconds: Double = 0,
        startSeconds: Double = 0,
        pixelAspect: Double = 1
    ) {
        self.index = index
        self.codec = codec
        self.width = width
        self.height = height
        self.rotation = rotation
        self.fps = fps
        self.pixFmt = pixFmt
        self.colorRange = colorRange
        self.colorTransfer = colorTransfer
        self.colorPrimaries = colorPrimaries
        self.fieldOrder = fieldOrder
        self.endSeconds = endSeconds
        self.startSeconds = startSeconds
        self.pixelAspect = pixelAspect
    }

    private var isSideways: Bool { abs(rotation) % 180 == 90 }

    public var displayWidth: Int { isSideways ? height : width }
    public var displayHeight: Int { isSideways ? width : height }

    public var shownAspect: Double {
        if displayWidth <= 0 || displayHeight <= 0 { return 16.0 / 9.0 }
        return isSideways
            ? Double(displayWidth) / (Double(displayHeight) * pixelAspect)
            : Double(displayWidth) * pixelAspect / Double(displayHeight)
    }

    public func croppedTo(displayWidth: Int, displayHeight: Int) -> VideoStreamInfo {
        var copy = self
        copy.width = isSideways ? displayHeight : displayWidth
        copy.height = isSideways ? displayWidth : displayHeight
        return copy
    }

    public var isFullRange: Bool {
        colorRange == "pc" || (pixFmt?.hasPrefix("yuvj") ?? false)
    }

    public var isHdr: Bool {
        colorTransfer == "smpte2084" || colorTransfer == "arib-std-b67"
    }

    public var isHighBitDepth: Bool {
        guard let fmt = pixFmt else { return false }
        return fmt.range(of: #"(9|1[0-6]|48|64)(le|be)$"#, options: .regularExpression) != nil
    }

    public var isInterlaced: Bool {
        fieldOrder == "tt" || fieldOrder == "bb" || fieldOrder == "tb" || fieldOrder == "bt"
    }
}

public struct AudioStreamInfo: Equatable {
    public var index: Int
    public var codec: String?
    public var channels: Int
    public var bitrateBps: Int64

    public init(index: Int = 0, codec: String? = nil, channels: Int = 0, bitrateBps: Int64 = 0) {
        self.index = index
        self.codec = codec
        self.channels = channels
        self.bitrateBps = bitrateBps
    }
}

public struct MediaInfo: Equatable {
    private static let textSubtitleCodecs: Set<String> = [
        "subrip", "srt", "ass", "ssa", "mov_text", "webvtt", "text"
    ]
    private static let indexedFormats: Set<String> = [
        "mov", "mp4", "matroska", "webm", "avi", "flv", "asf"
    ]

    public var video: VideoStreamInfo?
    public var durationSeconds: Double
    public var startSeconds: Double
    public var formatName: String?
    public var audio: [AudioStreamInfo]
    public var textSubtitleIndexes: [Int]

    public init(
        video: VideoStreamInfo? = nil,
        durationSeconds: Double = 0,
        startSeconds: Double = 0,
        formatName: String? = nil,
        audio: [AudioStreamInfo] = [],
        textSubtitleIndexes: [Int] = []
    ) {
        self.video = video
        self.durationSeconds = durationSeconds
        self.startSeconds = startSeconds
        self.formatName = formatName
        self.audio = audio
        self.textSubtitleIndexes = textSubtitleIndexes
    }

    public var hasKeyframeIndex: Bool {
        (formatName ?? "").split(separator: ",").contains { Self.indexedFormats.contains(String($0)) }
    }

    public func withVideo(_ video: VideoStreamInfo) -> MediaInfo {
        var copy = self
        copy.video = video
        return copy
    }

    public var pictureSeconds: Double {
        guard let video = video, video.endSeconds > 0 else { return durationSeconds }
        return durationSeconds > 0 ? min(durationSeconds, video.endSeconds) : video.endSeconds
    }

    public static func parse(_ json: String) throws -> MediaInfo {
        guard let data = json.data(using: .utf8) else {
            throw CompressionError("This file couldn't be read as a video.")
        }
        let root: ProbeRoot
        do {
            root = try JSONDecoder().decode(ProbeRoot.self, from: data)
        } catch {
            throw CompressionError("This file couldn't be read as a video.")
        }

        let streams = root.streams ?? []
        let videoStream = streams.first { $0.codecType == "video" && ($0.disposition?.attachedPic ?? 0) != 1 }
        let fileStart = parseDouble(root.format?.startTime)

        return MediaInfo(
            video: videoStream.map { toVideo($0, fileStart: fileStart) },
            durationSeconds: parseDouble(root.format?.duration),
            startSeconds: fileStart,
            formatName: root.format?.formatName,
            audio: streams.filter { $0.codecType == "audio" }.map(toAudio),
            textSubtitleIndexes: streams
                .filter { $0.codecType == "subtitle" && $0.codecName.map { Self.textSubtitleCodecs.contains($0) } == true }
                .map { $0.index }
        )
    }

    private static func toVideo(_ s: ProbeStream, fileStart: Double) -> VideoStreamInfo {
        var fps = parseRate(s.avgFrameRate)
        if fps <= 0 { fps = parseRate(s.rFrameRate) }
        var length = parseDouble(s.duration)
        if length <= 0, let tagDur = s.tags?.duration, let tagged = Format.parseTimecode(tagDur) {
            length = tagged
        }
        let rotation = s.sideDataList?.first(where: { $0.rotation != nil })?.rotation ?? 0
        let streamStart = parseDouble(s.startTime)

        return VideoStreamInfo(
            index: s.index,
            codec: s.codecName,
            width: s.width ?? 0,
            height: s.height ?? 0,
            rotation: Int(rotation.rounded()),
            fps: fps,
            pixFmt: s.pixFmt,
            colorRange: s.colorRange,
            colorTransfer: s.colorTransfer,
            colorPrimaries: s.colorPrimaries,
            fieldOrder: s.fieldOrder,
            endSeconds: length > 0 ? max(0, streamStart - fileStart) + length : 0,
            startSeconds: streamStart,
            pixelAspect: parseAspect(s.sampleAspectRatio)
        )
    }

    private static func toAudio(_ s: ProbeStream) -> AudioStreamInfo {
        AudioStreamInfo(
            index: s.index,
            codec: s.codecName,
            channels: s.channels ?? 0,
            bitrateBps: Int64(parseDouble(s.bitRate))
        )
    }

    private static func parseDouble(_ text: String?) -> Double {
        guard let text = text else { return 0 }
        return Double(text.trimmingCharacters(in: .whitespaces)) ?? 0
    }

    private static func parseAspect(_ ratio: String?) -> Double {
        let parts = (ratio ?? "").split(separator: ":")
        guard parts.count == 2 else { return 1 }
        let w = parseDouble(String(parts[0]))
        let h = parseDouble(String(parts[1]))
        return w > 0 && h > 0 ? w / h : 1
    }

    private static func parseRate(_ rate: String?) -> Double {
        guard let rate = rate, !rate.isEmpty else { return 0 }
        let parts = rate.split(separator: "/")
        let num = parseDouble(String(parts[0]))
        let den = parts.count > 1 ? parseDouble(String(parts[1])) : 1
        return den > 0 ? num / den : 0
    }

    private struct ProbeRoot: Decodable {
        let streams: [ProbeStream]?
        let format: ProbeFormat?
    }

    private struct ProbeFormat: Decodable {
        let duration: String?
        let startTime: String?
        let formatName: String?

        enum CodingKeys: String, CodingKey {
            case duration
            case startTime = "start_time"
            case formatName = "format_name"
        }
    }

    private struct ProbeStream: Decodable {
        let index: Int
        let codecType: String?
        let codecName: String?
        let width: Int?
        let height: Int?
        let pixFmt: String?
        let colorRange: String?
        let colorTransfer: String?
        let colorPrimaries: String?
        let fieldOrder: String?
        let sampleAspectRatio: String?
        let avgFrameRate: String?
        let rFrameRate: String?
        let bitRate: String?
        let startTime: String?
        let duration: String?
        let tags: ProbeTags?
        let channels: Int?
        let disposition: ProbeDisposition?
        let sideDataList: [ProbeSideData]?

        enum CodingKeys: String, CodingKey {
            case index
            case codecType = "codec_type"
            case codecName = "codec_name"
            case width, height
            case pixFmt = "pix_fmt"
            case colorRange = "color_range"
            case colorTransfer = "color_transfer"
            case colorPrimaries = "color_primaries"
            case fieldOrder = "field_order"
            case sampleAspectRatio = "sample_aspect_ratio"
            case avgFrameRate = "avg_frame_rate"
            case rFrameRate = "r_frame_rate"
            case bitRate = "bit_rate"
            case startTime = "start_time"
            case duration, tags, channels, disposition
            case sideDataList = "side_data_list"
        }
    }

    private struct ProbeTags: Decodable {
        let duration: String?
        enum CodingKeys: String, CodingKey { case duration = "DURATION" }
    }

    private struct ProbeDisposition: Decodable {
        let attachedPic: Int?
        enum CodingKeys: String, CodingKey { case attachedPic = "attached_pic" }
    }

    private struct ProbeSideData: Decodable {
        let rotation: Double?
    }
}
