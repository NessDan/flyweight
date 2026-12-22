import XCTest
@testable import FlyweightCore

final class ContractSpecTests: XCTestCase {
    private static var spec: SpecRoot!

    override class func setUp() {
        super.setUp()
        var dir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        while dir.path != "/" {
            let candidate = dir.appendingPathComponent("spec/contracts.json")
            if FileManager.default.fileExists(atPath: candidate.path),
               let data = try? Data(contentsOf: candidate) {
                spec = try! JSONDecoder().decode(SpecRoot.self, from: data)
                return
            }
            dir = dir.deletingLastPathComponent()
        }
        fatalError("Could not locate spec/contracts.json")
    }

    func testPresetsMatchContract() {
        let p = Self.spec.presets
        XCTAssertEqual(p.defaults.Light.toSettings(), Presets.default(.light))
        XCTAssertEqual(p.defaults.Balanced.toSettings(), Presets.default(.balanced))
        XCTAssertEqual(p.defaults.Maximum.toSettings(), Presets.default(.maximum))

        XCTAssertEqual(p.defaultQuality.H264, Presets.defaultQuality(.h264))
        XCTAssertEqual(p.defaultQuality.Hevc, Presets.defaultQuality(.hevc))
        XCTAssertEqual(p.defaultQuality.Av1, Presets.defaultQuality(.av1))

        for c in p.cpuCrf {
            XCTAssertEqual(c.expected, Presets.cpuCrf(parseCodec(c.codec), quality: c.quality))
        }
        for c in p.retiredDefaults {
            XCTAssertEqual(c.expected, Presets.isRetiredDefault(parseLevel(c.level), c.settings.toSettings()))
        }
        for c in p.levelText {
            let level = parseLevel(c.level)
            let s = c.settings.toSettings()
            XCTAssertEqual(c.caption, LevelText.caption(s))
            XCTAssertEqual(c.cardTitle, LevelText.cardTitle(level, s))
            XCTAssertEqual(c.cardCaption, LevelText.cardCaption(level, s))
            XCTAssertEqual(c.menuLabel, LevelText.menuLabel(level, s))
            XCTAssertEqual(c.summary, LevelText.summary(level, s))
            XCTAssertEqual(c.describe, LevelText.describe(s))
        }
    }

    func testMediaInfoMatchesContract() throws {
        for c in Self.spec.mediaInfo {
            let info = try MediaInfo.parse(c.ffprobeJson)
            XCTAssertEqual(c.expected.hasVideo, info.video != nil, c.name)
            let v = try XCTUnwrap(info.video)
            XCTAssertEqual(c.expected.videoIndex, v.index, c.name)
            XCTAssertEqual(c.expected.displayWidth, v.displayWidth, c.name)
            XCTAssertEqual(c.expected.displayHeight, v.displayHeight, c.name)
            XCTAssertEqual(c.expected.shownAspect, v.shownAspect, accuracy: 1e-6, c.name)
            XCTAssertEqual(c.expected.fps, v.fps, accuracy: 1e-6, c.name)
            XCTAssertEqual(c.expected.isHdr, v.isHdr, c.name)
            XCTAssertEqual(c.expected.isHighBitDepth, v.isHighBitDepth, c.name)
            XCTAssertEqual(c.expected.isFullRange, v.isFullRange, c.name)
            XCTAssertEqual(c.expected.isInterlaced, v.isInterlaced, c.name)
            XCTAssertEqual(c.expected.hasKeyframeIndex, info.hasKeyframeIndex, c.name)
            XCTAssertEqual(c.expected.durationSeconds, info.durationSeconds, accuracy: 1e-6, c.name)
            XCTAssertEqual(c.expected.startSeconds, info.startSeconds, accuracy: 1e-6, c.name)
            XCTAssertEqual(c.expected.pictureSeconds, info.pictureSeconds, accuracy: 1e-6, c.name)
            XCTAssertEqual(c.expected.audioCount, info.audio.count, c.name)
            XCTAssertEqual(c.expected.textSubtitleIndexes, info.textSubtitleIndexes, c.name)
        }
    }

    func testCommandBuilderMatchesContract() throws {
        for c in Self.spec.commandBuilder {
            let media = c.media.toMediaInfo()
            let settings = c.settings.toSettings()
            let encoder = parseEncoderKind(c.encoder)
            let trim = try c.trim.map { try TrimRange(startSeconds: $0.start, endSeconds: $0.end) }
            let crop = try c.crop.map { try CropArea(left: $0.left, top: $0.top, right: $0.right, bottom: $0.bottom) }

            let actual = try CommandBuilder.build(
                input: c.input,
                output: c.output,
                media: media,
                settings: settings,
                encoder: encoder,
                cpuThreads: c.cpuThreads,
                targetScale: c.targetScale,
                trim: trim,
                crop: crop
            )
            XCTAssertEqual(c.expectedArgs, actual, "Case '\(c.name)' mismatch")
        }
    }

    func testVideoToolboxCommandBuilder() throws {
        let media = MediaInfo(
            video: VideoStreamInfo(index: 0, width: 3840, height: 2160, fps: 60, pixFmt: "yuv420p10le", colorTransfer: "smpte2084"),
            durationSeconds: 30,
            formatName: "mov,mp4",
            audio: [AudioStreamInfo(index: 1, codec: "aac", channels: 2, bitrateBps: 128_000)]
        )
        let args = try CommandBuilder.build(
            input: "in.mov",
            output: "out.mp4",
            media: media,
            settings: Presets.default(.balanced),
            encoder: .videoToolbox,
            cpuThreads: 8
        )
        XCTAssertTrue(args.contains("-hwaccel"))
        XCTAssertTrue(args.contains("videotoolbox"))
        XCTAssertTrue(args.contains("hevc_videotoolbox"))
        XCTAssertTrue(args.contains("main10"))
        XCTAssertTrue(args.contains("-q:v"))
        XCTAssertTrue(args.contains("hvc1"))
        XCTAssertTrue(args.contains("scale=1920:1080:flags=lanczos,format=p010le"))
    }

    func testCropAreaMatchesContract() throws {
        for c in Self.spec.cropArea {
            let crop = try CropArea(left: c.left, top: c.top, right: c.right, bottom: c.bottom)
            let kept = crop.in(width: c.width, height: c.height)
            if let exp = c.expected {
                XCTAssertEqual(PixelRect(x: exp.x, y: exp.y, width: exp.width, height: exp.height), kept)
            } else {
                XCTAssertNil(kept)
            }
            XCTAssertEqual(c.share, crop.shareOf(width: c.width, height: c.height), accuracy: 1e-6)
        }
    }

    func testTrimRangeAndSelectionMatchContract() throws {
        for c in Self.spec.trimRange {
            let range = try TrimRange(startSeconds: c.start, endSeconds: c.end)
            XCTAssertEqual(c.expectedStart, range.startSeconds, accuracy: 1e-6)
            XCTAssertEqual(c.expectedEnd, range.endSeconds, accuracy: 1e-6)
            XCTAssertEqual(c.expectedLength, range.lengthSeconds, accuracy: 1e-6)
            XCTAssertEqual(c.formattedStart, TrimRange.seconds(range.startSeconds))

            let clamped = range.clampTo(c.clampTo)
            if let expEnd = c.clampedEnd {
                XCTAssertEqual(expEnd, try XCTUnwrap(clamped).endSeconds, accuracy: 1e-6)
            } else {
                XCTAssertNil(clamped)
            }
        }

        let ts = Self.spec.trimSelection
        let sel = TrimSelection(durationSeconds: ts.duration, fps: ts.fps)
        XCTAssertEqual(ts.initialMinLength, sel.minLength, accuracy: 1e-6)
        XCTAssertTrue(sel.isWholeVideo)
        XCTAssertNil(sel.toRange(fileSeconds: ts.tailPreservedFileSeconds))

        sel.nudge(.start, frames: 1)
        XCTAssertEqual(ts.nudgeStartPlusOne, sel.start, accuracy: 1e-6)
        XCTAssertEqual(ts.tailPreservedFileSeconds, try XCTUnwrap(sel.toRange(fileSeconds: ts.tailPreservedFileSeconds)).endSeconds, accuracy: 1e-6)

        sel.move(.end, to: 5.0)
        XCTAssertEqual(ts.moveEndTo5ThenPreview, sel.previewTime(.end), accuracy: 1e-6)

        XCTAssertEqual(ts.frameShownAt1s30fps, sel.frameShown(at: 1.0, picturesPerSecond: 30.0), accuracy: 1e-6)
        sel.moveOntoShown(.start, seconds: 1.0, picturesPerSecond: 30.0)
        XCTAssertEqual(ts.moveStartOntoShownAt1s, sel.start, accuracy: 1e-6)
        sel.moveOntoShown(.end, seconds: 2.0, picturesPerSecond: 30.0)
        XCTAssertEqual(ts.moveEndOntoShownAt2s, sel.end, accuracy: 1e-6)
    }

    func testHelpersMatchContract() {
        for c in Self.spec.seeking {
            let media = MediaInfo(formatName: c.formatName)
            XCTAssertEqual(c.expected, Seeking.runUp(media: media, seconds: c.seconds), accuracy: 1e-6)
        }
        for c in Self.spec.format.size { XCTAssertEqual(c.expected, Format.size(c.bytes)) }
        for c in Self.spec.format.clock { XCTAssertEqual(c.expected, Format.clock(c.seconds)) }
        for c in Self.spec.format.timecode { XCTAssertEqual(c.expected, Format.timecode(c.seconds, decimals: c.decimals)) }
        for c in Self.spec.format.parseTimecode {
            let parsed = Format.parseTimecode(c.text)
            XCTAssertEqual(c.ok, parsed != nil, c.text)
            if let v = parsed { XCTAssertEqual(c.seconds, v, accuracy: 1e-6, c.text) }
        }
        for c in Self.spec.format.savings { XCTAssertEqual(c.expected, Format.savings(before: c.before, after: c.after)) }

        let parser = ProgressParser()
        var snaps: [ProgressSnapshot] = []
        for line in Self.spec.progressParser.lines {
            if let s = parser.feed(line) { snaps.append(s) }
        }
        XCTAssertEqual(Self.spec.progressParser.expected.count, snaps.count)
        for (exp, act) in zip(Self.spec.progressParser.expected, snaps) {
            XCTAssertEqual(exp.seconds, act.seconds, accuracy: 1e-6)
            XCTAssertEqual(exp.speed, act.speed, accuracy: 1e-6)
            XCTAssertEqual(exp.percent, act.percent(durationSeconds: Self.spec.progressParser.durationSeconds), accuracy: 1e-6)
            XCTAssertEqual(exp.remainingSeconds, act.remaining(durationSeconds: Self.spec.progressParser.durationSeconds) ?? -1, accuracy: 1e-6)
        }

        for c in Self.spec.cliArgs {
            let parsed = CliArgs.parse(c.argv)
            XCTAssertEqual(c.mode, parsed.mode.rawValue)
            XCTAssertEqual(c.quiet, parsed.quiet)
            XCTAssertEqual(c.level, parsed.level?.displayName)
            XCTAssertEqual(c.presetId, parsed.presetId)
            XCTAssertEqual(c.trim, parsed.trim)
            XCTAssertEqual(c.files, parsed.files)
            XCTAssertEqual(c.message, parsed.toMessage())

            let round = CliArgs.fromMessage(c.message)
            XCTAssertEqual(c.level, round.level?.displayName)
            XCTAssertEqual(c.presetId, round.presetId)
            XCTAssertEqual(c.trim, round.trim)
            XCTAssertEqual(c.files, round.files)
        }

        for c in Self.spec.windowSizing {
            XCTAssertEqual(c.expected, WindowSizing.width(saved: c.saved, min: c.min, screen: c.screen))
        }

        for c in Self.spec.frameGrabberArgs {
            let actual = FrameGrabber.buildArgs(
                input: c.input, streamIndex: c.streamIndex, seconds: c.seconds,
                height: c.height, exact: c.exact, toneMap: c.toneMap, lean: c.lean, runUp: c.runUp
            )
            XCTAssertEqual(c.expectedArgs, actual, c.name)
        }

        for c in Self.spec.partPlayer.rateFor {
            XCTAssertEqual(c.expected, PartPlayer.rateFor(c.fps), accuracy: 1e-6)
        }

        for c in Self.spec.shouldTryHarder {
            let s = LevelSettings(codec: parseCodec(c.codec), quality: c.quality, targetSizeMb: c.targetSizeMb)
            XCTAssertEqual(c.expected, Compressor.shouldTryHarder(settings: s, inputBytes: c.inputBytes, outputBytes: c.outputBytes))
        }
    }

    func testSettingsSaveAndReload() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("flyweight-test-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let path = dir.appendingPathComponent("settings.json").path

        let settings = AppSettings()
        var customSettings = Presets.default(.balanced)
        customSettings.codec = .h264
        customSettings.targetSizeMb = 10
        let preset = settings.addCustom(name: "Discord", copyFrom: customSettings)
        settings.selectCustom(preset.id)
        settings.windowWidth = 960
        try settings.save(to: path)

        let reloaded = AppSettings.load(from: path)
        XCTAssertEqual(reloaded.selectedCustomId, preset.id)
        XCTAssertEqual(reloaded.customPresets.count, 1)
        XCTAssertEqual(reloaded.customPresets[0].name, "Discord")
        XCTAssertEqual(reloaded.customPresets[0].settings.targetSizeMb, 10)
        XCTAssertEqual(reloaded.windowWidth, 960)
    }

    func testQuickActionsInstallAndUninstall() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("flyweight-svc-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }

        let custom = CustomPreset(id: "abc12345", name: "Discord", settings: Presets.default(.balanced))
        try QuickActions.install(appExecutablePath: "/Applications/Flyweight.app/Contents/MacOS/Flyweight", customPresets: [custom], servicesDir: dir)
        XCTAssertTrue(QuickActions.isInstalled(servicesDir: dir))
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.appendingPathComponent("Compress video (Discord).workflow/Contents/Info.plist").path))

        try QuickActions.uninstall(servicesDir: dir)
        XCTAssertFalse(QuickActions.isInstalled(servicesDir: dir))
    }

    private func parseLevel(_ s: String) -> LevelId {
        switch s {
        case "Light": return .light
        case "Balanced": return .balanced
        default: return .maximum
        }
    }

    private func parseCodec(_ s: String) -> VideoCodec {
        switch s {
        case "H264": return .h264
        case "Hevc": return .hevc
        default: return .av1
        }
    }

    private func parseEncoderKind(_ s: String) -> EncoderKind {
        switch s {
        case "Nvenc": return .nvenc
        case "VideoToolbox": return .videoToolbox
        default: return .cpu
        }
    }

    // MARK: - Spec DTOs
    private struct SpecRoot: Decodable {
        let presets: PresetsSpec
        let mediaInfo: [MediaInfoCase]
        let commandBuilder: [CommandBuilderCase]
        let cropArea: [CropAreaCase]
        let trimRange: [TrimRangeCase]
        let trimSelection: TrimSelectionSpec
        let seeking: [SeekingCase]
        let format: FormatSpec
        let progressParser: ProgressSpec
        let cliArgs: [CliArgsCase]
        let windowSizing: [WindowSizingCase]
        let frameGrabberArgs: [FrameGrabberCase]
        let partPlayer: PartPlayerSpec
        let shouldTryHarder: [ShouldTryHarderCase]
    }

    private struct PresetsSpec: Decodable {
        let defaults: DefaultsSpec
        let defaultQuality: DefaultQualitySpec
        let cpuCrf: [CpuCrfCase]
        let retiredDefaults: [RetiredDefaultCase]
        let levelText: [LevelTextCase]
    }
    private struct DefaultsSpec: Decodable { let Light, Balanced, Maximum: SettingsDto }
    private struct DefaultQualitySpec: Decodable { let H264, Hevc, Av1: Int }
    private struct SettingsDto: Decodable {
        let codec, encoder: String
        let quality, maxShortSide, maxFps, audioKbps, targetSizeMb: Int
        let extraArgs: String
        func toSettings() -> LevelSettings {
            LevelSettings(
                codec: codec == "H264" ? .h264 : codec == "Hevc" ? .hevc : .av1,
                encoder: encoder == "Cpu" ? .cpu : .auto,
                quality: quality, maxShortSide: maxShortSide, maxFps: maxFps,
                audioKbps: audioKbps, targetSizeMb: targetSizeMb, extraArgs: extraArgs
            )
        }
    }
    private struct CpuCrfCase: Decodable { let codec: String; let quality, expected: Int }
    private struct RetiredDefaultCase: Decodable { let level: String; let settings: SettingsDto; let expected: Bool }
    private struct LevelTextCase: Decodable { let level: String; let settings: SettingsDto; let caption, cardTitle, cardCaption, menuLabel, summary, describe: String }

    private struct MediaInfoCase: Decodable { let name, ffprobeJson: String; let expected: MediaInfoExpected }
    private struct MediaInfoExpected: Decodable {
        let hasVideo: Bool
        let videoIndex, displayWidth, displayHeight: Int
        let shownAspect, fps: Double
        let isHdr, isHighBitDepth, isFullRange, isInterlaced, hasKeyframeIndex: Bool
        let durationSeconds, startSeconds, pictureSeconds: Double
        let audioCount: Int
        let textSubtitleIndexes: [Int]
    }

    private struct CommandBuilderCase: Decodable {
        let name, input, output, encoder: String
        let cpuThreads: Int
        let targetScale: Double
        let media: MediaDto
        let settings: SettingsDto
        let trim: TrimDto?
        let crop: CropDto?
        let expectedArgs: [String]
    }
    private struct MediaDto: Decodable {
        let durationSeconds: Double
        let formatName: String?
        let video: VideoDto
        let audio: [AudioDto]
        let textSubtitleIndexes: [Int]
        func toMediaInfo() -> MediaInfo {
            MediaInfo(
                video: VideoStreamInfo(
                    index: video.index, width: video.width, height: video.height,
                    rotation: video.rotation ?? 0, fps: video.fps, pixFmt: video.pixFmt,
                    colorRange: video.colorRange, colorTransfer: video.colorTransfer, fieldOrder: video.fieldOrder
                ),
                durationSeconds: durationSeconds,
                formatName: formatName,
                audio: audio.map { AudioStreamInfo(index: $0.index, codec: $0.codec, channels: $0.channels, bitrateBps: $0.bitrateBps) },
                textSubtitleIndexes: textSubtitleIndexes
            )
        }
    }
    private struct VideoDto: Decodable {
        let index, width, height: Int
        let rotation: Int?
        let fps: Double
        let pixFmt, colorRange, colorTransfer, fieldOrder: String?
    }
    private struct AudioDto: Decodable { let index: Int; let codec: String?; let channels: Int; let bitrateBps: Int64 }
    private struct TrimDto: Decodable { let start, end: Double }
    private struct CropDto: Decodable { let left, top, right, bottom: Double }

    private struct CropAreaCase: Decodable {
        let left, top, right, bottom: Double
        let width, height: Int
        let expected: PixelRectDto?
        let share: Double
    }
    private struct PixelRectDto: Decodable { let x, y, width, height: Int }

    private struct TrimRangeCase: Decodable {
        let start, end, clampTo, expectedStart, expectedEnd, expectedLength: Double
        let clampedEnd: Double?
        let formattedStart: String
    }
    private struct TrimSelectionSpec: Decodable {
        let duration, fps, initialMinLength, nudgeStartPlusOne, moveEndTo5ThenPreview: Double
        let frameShownAt1s30fps, moveStartOntoShownAt1s, moveEndOntoShownAt2s, tailPreservedFileSeconds: Double
    }
    private struct SeekingCase: Decodable { let formatName: String; let seconds, expected: Double }
    private struct FormatSpec: Decodable {
        let size: [SizeCase]; let clock: [ClockCase]; let timecode: [TimecodeCase]
        let parseTimecode: [ParseTimecodeCase]; let savings: [SavingsCase]
    }
    private struct SizeCase: Decodable { let bytes: Int64; let expected: String }
    private struct ClockCase: Decodable { let seconds: Double; let expected: String }
    private struct TimecodeCase: Decodable { let seconds: Double; let decimals: Int; let expected: String }
    private struct ParseTimecodeCase: Decodable { let text: String; let ok: Bool; let seconds: Double }
    private struct SavingsCase: Decodable { let before, after: Int64; let expected: String }
    private struct ProgressSpec: Decodable { let lines: [String]; let durationSeconds: Double; let expected: [ProgressExpected] }
    private struct ProgressExpected: Decodable { let seconds, speed, percent, remainingSeconds: Double }
    private struct CliArgsCase: Decodable {
        let argv: [String]; let mode: String; let quiet: Bool
        let level, presetId: String?; let trim: Bool; let files: [String]; let message: String
    }
    private struct WindowSizingCase: Decodable { let saved, min, screen: Double; let expected: Double? }
    private struct FrameGrabberCase: Decodable {
        let name, input: String; let streamIndex: Int; let seconds: Double; let height: Int
        let exact, toneMap, lean: Bool; let runUp: Double; let expectedArgs: [String]
    }
    private struct PartPlayerSpec: Decodable { let rateFor: [RateForCase] }
    private struct RateForCase: Decodable { let fps, expected: Double }
    private struct ShouldTryHarderCase: Decodable {
        let codec: String; let quality, targetSizeMb: Int; let inputBytes, outputBytes: Int64; let expected: Bool
    }
}
