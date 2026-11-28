import Foundation

public struct FFmpegTools: Equatable {
    public let ffmpeg: String
    public let ffprobe: String

    public init(ffmpeg: String, ffprobe: String) {
        self.ffmpeg = ffmpeg
        self.ffprobe = ffprobe
    }
}

/// Finds an existing ffmpeg install on macOS (Homebrew, MacPorts, PATH, or next to the app).
public enum FFmpegLocator {
    public static func find() -> FFmpegTools? {
        findIn(searchFolders())
    }

    public static func findIn(_ folders: [String]) -> FFmpegTools? {
        let fm = FileManager.default
        for folder in folders where !folder.trimmingCharacters(in: .whitespaces).isEmpty {
            let ffmpeg = URL(fileURLWithPath: folder).appendingPathComponent("ffmpeg").path
            let ffprobe = URL(fileURLWithPath: folder).appendingPathComponent("ffprobe").path
            if fm.isExecutableFile(atPath: ffmpeg) && fm.isExecutableFile(atPath: ffprobe) {
                return FFmpegTools(ffmpeg: ffmpeg, ffprobe: ffprobe)
            }
        }
        return nil
    }

    public static func searchFolders() -> [String] {
        var folders: [String] = []
        if let execDir = Bundle.main.executableURL?.deletingLastPathComponent().path {
            folders.append(execDir)
        }
        if let resDir = Bundle.main.resourceURL?.path {
            folders.append(resDir)
        }
        if let pathEnv = ProcessInfo.processInfo.environment["PATH"] {
            folders.append(contentsOf: pathEnv.split(separator: ":").map(String.init))
        }
        // GUI apps launched from Finder have a minimal PATH that omits Homebrew.
        folders.append(contentsOf: [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            "/usr/bin"
        ])
        return folders
    }
}
