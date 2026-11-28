import Foundation

/// Turns a probed video and a level's settings into ffmpeg arguments. Has no side effects.
public enum CommandBuilder {
    public static let toneMapToSdr =
        "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"

    private static let copyWithinCap: Set<String> = ["aac", "mp3"]
    private static let copyWhenKeeping: Set<String> = ["aac", "mp3", "ac3", "eac3"]
    private static let keepFallbackKbps = 256
    private static let copyTolerance = 1.1

    public static func build(
        input: String,
        output: String,
        media originalMedia: MediaInfo,
        settings: LevelSettings,
        encoder: EncoderKind,
        cpuThreads: Int,
        targetScale: Double = 1.0,
        trim: TrimRange? = nil,
        crop: CropArea? = nil
    ) throws -> [String] {
        guard var video = originalMedia.video else {
            throw CompressionError("This file doesn't contain a video.")
        }
        var media = originalMedia

        let keep = crop?.in(width: video.displayWidth, height: video.displayHeight)
        if let keep = keep {
            video = video.croppedTo(displayWidth: keep.width, displayHeight: keep.height)
            media = media.withVideo(video)
        }

        let plan = try TargetPlan.compute(
            media: media,
            settings: settings,
            scale: targetScale,
            lengthSeconds: trim?.lengthSeconds ?? media.durationSeconds
        )

        var args = ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats"]
        if encoder == .nvenc {
            args.append(contentsOf: ["-hwaccel", "cuda"])
        } else if encoder == .videoToolbox && settings.codec != .av1 {
            args.append(contentsOf: ["-hwaccel", "videotoolbox"])
        }

        let runUp = trim == nil ? 0.0 : Seeking.runUp(media: media, seconds: trim!.startSeconds)
        if let trim = trim {
            args.append(contentsOf: ["-ss", TrimRange.seconds(trim.startSeconds - runUp)])
            args.append(contentsOf: ["-t", TrimRange.seconds(runUp + trim.lengthSeconds)])
        }
        args.append(contentsOf: ["-i", input])

        if runUp > 0 {
            args.append(contentsOf: ["-ss", TrimRange.seconds(runUp)])
        }

        let audioTracks = plan.isActive ? Array(media.audio.prefix(1)) : media.audio
        let removeAudio = settings.audioKbps == LevelSettings.audioRemove

        args.append(contentsOf: ["-map", "0:\(video.index)"])
        if !removeAudio {
            for track in audioTracks {
                args.append(contentsOf: ["-map", "0:\(track.index)"])
            }
        }

        let subtitles = trim == nil ? media.textSubtitleIndexes : []
        for index in subtitles {
            args.append(contentsOf: ["-map", "0:\(index)"])
        }
        args.append(contentsOf: ["-map_metadata", "0", "-map_chapters", trim == nil ? "0" : "-1"])

        let maxShortSide = plan.isActive ? plan.maxShortSide : settings.maxShortSide
        let maxFps = plan.isActive ? plan.maxFps : settings.maxFps
        let toneMap = video.isHdr && settings.codec == .h264
        let tenBit = video.isHighBitDepth && settings.codec != .h264 && !toneMap

        let cropFilter = keep.map { "crop=\($0.width):\($0.height):\($0.x):\($0.y)" }
        var filters = buildFilters(
            video: video,
            cropFilter: cropFilter,
            maxShortSide: maxShortSide,
            maxFps: maxFps,
            toneMap: toneMap,
            tenBit: tenBit,
            encoder: encoder
        )
        if let trim = trim {
            filters = "trim=end=\(TrimRange.seconds(runUp + trim.lengthSeconds))," + filters
        }
        args.append(contentsOf: ["-vf", filters])
        addVideoEncoder(&args, settings: settings, encoder: encoder, plan: plan, cpuThreads: cpuThreads, tenBit: tenBit)

        if removeAudio {
            args.append("-an")
        } else {
            addAudio(&args, tracks: audioTracks, stereoKbps: plan.isActive ? plan.audioKbps : settings.audioKbps, mustEncode: trim != nil)
        }

        if !subtitles.isEmpty {
            args.append(contentsOf: ["-c:s", "mov_text"])
        }

        args.append(contentsOf: ["-movflags", "+faststart", "-max_muxing_queue_size", "4096"])
        args.append(contentsOf: ProcessArgs.split(settings.extraArgs))
        args.append(contentsOf: ["-f", "mp4", output])
        return args
    }

    public static func outputSize(width: Int, height: Int, maxShortSide: Int) -> (width: Int, height: Int) {
        let shortSide = min(width, height)
        if maxShortSide > 0 && shortSide > maxShortSide {
            let factor = Double(maxShortSide) / Double(shortSide)
            return (nearestEven(Double(width) * factor), nearestEven(Double(height) * factor))
        }
        return (width & ~1, height & ~1)
    }

    private static func nearestEven(_ value: Double) -> Int {
        Int((value / 2.0).rounded(.toNearestOrEven)) * 2
    }

    private static func buildFilters(
        video: VideoStreamInfo,
        cropFilter: String?,
        maxShortSide: Int,
        maxFps: Int,
        toneMap: Bool,
        tenBit: Bool,
        encoder: EncoderKind
    ) -> String {
        var filters: [String] = []
        if video.isInterlaced { filters.append("bwdif=mode=send_frame:parity=auto:deint=all") }
        if let cropFilter = cropFilter { filters.append(cropFilter) }
        if maxFps > 0 && video.fps > Double(maxFps) + 0.5 { filters.append("fps=\(maxFps)") }
        if toneMap { filters.append(toneMapToSdr) }

        let (width, height) = outputSize(width: video.displayWidth, height: video.displayHeight, maxShortSide: maxShortSide)
        let shrinks = maxShortSide > 0 && min(video.displayWidth, video.displayHeight) > maxShortSide
        let convertRange = video.isFullRange && !toneMap

        if shrinks {
            filters.append("scale=\(width):\(height):flags=lanczos" + (convertRange ? ":out_range=tv" : ""))
        } else {
            if width != video.displayWidth || height != video.displayHeight {
                filters.append("crop=\(width):\(height):0:0")
            }
            if convertRange { filters.append("scale=out_range=tv") }
        }

        let pixFmt: String
        if tenBit {
            pixFmt = (encoder == .nvenc || encoder == .videoToolbox) ? "p010le" : "yuv420p10le"
        } else {
            pixFmt = "yuv420p"
        }
        filters.append("format=\(pixFmt)")
        return filters.joined(separator: ",")
    }

    private static func addVideoEncoder(
        _ args: inout [String],
        settings: LevelSettings,
        encoder: EncoderKind,
        plan: TargetPlan,
        cpuThreads: Int,
        tenBit: Bool
    ) {
        switch encoder {
        case .nvenc:
            addNvenc(&args, settings: settings, plan: plan)
        case .videoToolbox where settings.codec != .av1:
            addVideoToolbox(&args, settings: settings, plan: plan, tenBit: tenBit)
        default:
            addCpuEncoder(&args, settings: settings, plan: plan, threads: cpuThreads)
        }
        if settings.codec == .hevc {
            args.append(contentsOf: ["-tag:v", "hvc1"])
        }
    }

    private static func addVideoToolbox(_ args: inout [String], settings: LevelSettings, plan: TargetPlan, tenBit: Bool) {
        let name = settings.codec == .h264 ? "h264_videotoolbox" : "hevc_videotoolbox"
        args.append(contentsOf: ["-c:v", name])
        if tenBit && settings.codec == .hevc {
            args.append(contentsOf: ["-profile:v", "main10"])
        }
        if plan.isActive {
            addBitrate(&args, videoKbps: plan.videoKbps)
        } else {
            let qv = Presets.videoToolboxQuality(settings.codec, quality: settings.quality)
            args.append(contentsOf: ["-q:v", String(qv)])
        }
    }

    private static func addNvenc(_ args: inout [String], settings: LevelSettings, plan: TargetPlan) {
        let name: String
        switch settings.codec {
        case .h264: name = "h264_nvenc"
        case .hevc: name = "hevc_nvenc"
        case .av1: name = "av1_nvenc"
        }
        args.append(contentsOf: ["-c:v", name, "-preset", "p5", "-tune", "hq", "-rc", "vbr"])

        if plan.isActive {
            addBitrate(&args, videoKbps: plan.videoKbps)
            args.append(contentsOf: ["-multipass", "fullres"])
        } else {
            args.append(contentsOf: ["-cq", String(settings.quality), "-b:v", "0"])
        }

        args.append(contentsOf: ["-rc-lookahead", "32", "-spatial-aq", "1", "-temporal-aq", "1", "-bf", "3", "-b_ref_mode", "middle"])
        if settings.codec != .h264 {
            args.append(contentsOf: ["-split_encode_mode", "2"])
        }
    }

    private static func addCpuEncoder(_ args: inout [String], settings: LevelSettings, plan: TargetPlan, threads: Int) {
        let count = String(threads)
        switch settings.codec {
        case .h264:
            args.append(contentsOf: ["-c:v", "libx264", "-preset", "medium", "-threads", count])
        case .hevc:
            args.append(contentsOf: ["-c:v", "libx265", "-preset", "medium", "-x265-params", "log-level=error:pools=\(count)"])
        case .av1:
            args.append(contentsOf: ["-c:v", "libsvtav1", "-preset", "6", "-svtav1-params", "lp=\(count)"])
        }

        if plan.isActive {
            if settings.codec == .av1 {
                args.append(contentsOf: ["-b:v", kbps(plan.videoKbps)])
            } else {
                addBitrate(&args, videoKbps: plan.videoKbps)
            }
        } else {
            args.append(contentsOf: ["-crf", String(Presets.cpuCrf(settings.codec, quality: settings.quality))])
        }
    }

    private static func addBitrate(_ args: inout [String], videoKbps: Int) {
        args.append(contentsOf: [
            "-b:v", kbps(videoKbps),
            "-maxrate", kbps(videoKbps * 3 / 2),
            "-bufsize", kbps(videoKbps * 2)
        ])
    }

    private static func addAudio(_ args: inout [String], tracks: [AudioStreamInfo], stereoKbps: Int, mustEncode: Bool) {
        for (i, track) in tracks.enumerated() {
            let bitrate = stereoKbps == LevelSettings.audioKeep
                ? keepBitrate(track, mustEncode: mustEncode)
                : cappedBitrate(track, stereoKbps: stereoKbps, mustEncode: mustEncode)
            if let bitrate = bitrate {
                args.append(contentsOf: ["-c:a:\(i)", "aac", "-b:a:\(i)", kbps(bitrate)])
            } else {
                args.append(contentsOf: ["-c:a:\(i)", "copy"])
            }
        }
    }

    private static func keepBitrate(_ track: AudioStreamInfo, mustEncode: Bool) -> Int? {
        let generous = forChannels(keepFallbackKbps, channels: track.channels)
        guard copyWhenKeeping.contains(track.codec ?? "") else { return generous }
        if !mustEncode { return nil }
        return max(generous, Int(track.bitrateBps / 1000))
    }

    private static func cappedBitrate(_ track: AudioStreamInfo, stereoKbps: Int, mustEncode: Bool) -> Int? {
        let cap = forChannels(stereoKbps, channels: track.channels)
        let sourceKbps = Int(track.bitrateBps / 1000)
        let couldCopy = copyWithinCap.contains(track.codec ?? "") && sourceKbps > 0 && Double(sourceKbps) <= Double(cap) * copyTolerance
        if couldCopy { return mustEncode ? cap : nil }
        return sourceKbps > 0 ? min(cap, sourceKbps) : cap
    }

    private static func forChannels(_ stereoKbps: Int, channels: Int) -> Int {
        channels > 2 ? stereoKbps * channels / 2 : stereoKbps
    }

    private static func kbps(_ value: Int) -> String { "\(value)k" }

    private struct TargetPlan {
        static let safetyMargin = 0.95
        static let maxAudioShare = 0.2
        static let minAudioKbps = 32
        static let minVideoKbps = 30
        static let shortSideSteps = [1080, 720, 540, 480, 360, 240]

        var isActive = false
        var videoKbps = 0
        var audioKbps = 0
        var maxShortSide = 0
        var maxFps = 0

        static func compute(media: MediaInfo, settings: LevelSettings, scale: Double, lengthSeconds: Double) throws -> TargetPlan {
            if settings.targetSizeMb <= 0 { return TargetPlan() }

            let video = media.video!
            let seconds = max(lengthSeconds, 1.0)
            let totalKbps = Double(settings.targetSizeMb) * 8000.0 / seconds * safetyMargin * scale

            let hasAudio = !media.audio.isEmpty && settings.audioKbps != LevelSettings.audioRemove
            let wantedAudio = settings.audioKbps == LevelSettings.audioKeep ? 128 : settings.audioKbps
            let audioKbps = hasAudio ? min(wantedAudio, max(minAudioKbps, Int(totalKbps * maxAudioShare))) : 0

            let videoKbps = Int((totalKbps - Double(audioKbps)).rounded(.toNearestOrEven))
            if videoKbps < minVideoKbps {
                throw CompressionError("This video is too long to fit in \(settings.targetSizeMb) MB. Try a larger size.")
            }

            var plan = TargetPlan(
                isActive: true,
                videoKbps: videoKbps,
                audioKbps: settings.audioKbps == LevelSettings.audioRemove ? LevelSettings.audioRemove : audioKbps,
                maxShortSide: settings.maxShortSide,
                maxFps: settings.maxFps
            )
            plan.fitPictureToBitrate(video: video, minBitsPerPixel: minBitsPerPixel(settings.codec))
            return plan
        }

        mutating func fitPictureToBitrate(video: VideoStreamInfo, minBitsPerPixel: Double) {
            var fps = maxFps > 0 ? min(video.fps, Double(maxFps)) : video.fps
            if fps <= 0 { fps = 30 }

            if fps > 30.5 && bitsPerPixel(video: video, maxShortSide: maxShortSide, fps: fps) < minBitsPerPixel {
                fps = 30
                maxFps = 30
            }

            if bitsPerPixel(video: video, maxShortSide: maxShortSide, fps: fps) >= minBitsPerPixel { return }

            let sourceShort = min(video.displayWidth, video.displayHeight)
            let current = maxShortSide > 0 ? min(maxShortSide, sourceShort) : sourceShort
            for step in Self.shortSideSteps where step < current {
                maxShortSide = step
                if bitsPerPixel(video: video, maxShortSide: step, fps: fps) >= minBitsPerPixel { return }
            }
        }

        private func bitsPerPixel(video: VideoStreamInfo, maxShortSide: Int, fps: Double) -> Double {
            let (width, height) = CommandBuilder.outputSize(width: video.displayWidth, height: video.displayHeight, maxShortSide: maxShortSide)
            return Double(videoKbps) * 1000.0 / (Double(width) * Double(height) * fps)
        }

        private static func minBitsPerPixel(_ codec: VideoCodec) -> Double {
            switch codec {
            case .h264: return 0.04
            case .hevc: return 0.025
            case .av1: return 0.02
            }
        }
    }
}
