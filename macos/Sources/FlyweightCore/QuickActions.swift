import Foundation

/// Installs and updates zero-daemon Finder Quick Actions in ~/Library/Services.
/// Each Quick Action is a standard macOS Automator .workflow bundle that launches Flyweight
/// with the selected files — nothing runs in the background when idle.
public enum QuickActions {
    private static let markerFile = ".flyweight-managed"

    public static var servicesFolder: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library", isDirectory: true)
            .appendingPathComponent("Services", isDirectory: true)
    }

    public static func install(appExecutablePath: String, customPresets: [CustomPreset], settings: AppSettings? = nil, servicesDir: URL = servicesFolder) throws {
        try uninstall(servicesDir: servicesDir)
        try FileManager.default.createDirectory(at: servicesDir, withIntermediateDirectories: true)

        for level in LevelId.allCases {
            let workflowName: String
            if let s = settings, !s.isDefault(level) {
                let cap = LevelText.cardCaption(level, s.get(level))
                let detail = sanitizeFilename("\(cap.prefix(1).lowercased())\(cap.dropFirst())")
                workflowName = "Compress video (\(level.displayName) - custom, \(detail))"
            } else {
                workflowName = "Compress video (\(level.displayName))"
            }
            try writeWorkflow(
                in: servicesDir,
                name: workflowName,
                command: buildShellCommand(exe: appExecutablePath, flags: ["--level", level.cliName])
            )
        }
        for preset in customPresets {
            let safeName = sanitizeFilename(preset.name)
            try writeWorkflow(
                in: servicesDir,
                name: "Compress video (\(safeName))",
                command: buildShellCommand(exe: appExecutablePath, flags: ["--preset", preset.id])
            )
        }
        try writeWorkflow(
            in: servicesDir,
            name: "Trim or crop video with Flyweight",
            command: buildShellCommand(exe: appExecutablePath, flags: ["--trim"])
        )
    }

    public static func uninstall(servicesDir: URL = servicesFolder) throws {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(at: servicesDir, includingPropertiesForKeys: nil) else { return }
        for item in entries where item.pathExtension == "workflow" {
            let marker = item.appendingPathComponent(markerFile)
            if fm.fileExists(atPath: marker.path) {
                try? fm.removeItem(at: item)
            }
        }
    }

    public static func isInstalled(servicesDir: URL = servicesFolder) -> Bool {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(at: servicesDir, includingPropertiesForKeys: nil) else { return false }
        return entries.contains { fm.fileExists(atPath: $0.appendingPathComponent(markerFile).path) }
    }

    private static func sanitizeFilename(_ name: String) -> String {
        let invalid = CharacterSet(charactersIn: "/:\\")
        let cleaned = name.components(separatedBy: invalid).joined(separator: "-").trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned.isEmpty ? "Untitled" : cleaned
    }

    private static func shellQuote(_ value: String) -> String {
        "'" + value.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    private static func buildShellCommand(exe: String, flags: [String]) -> String {
        let flagList = flags.map(shellQuote).joined(separator: " ")
        return "\(shellQuote(exe)) \(flagList) \"$@\" >/dev/null 2>&1 &"
    }

    private static func writeWorkflow(in servicesDir: URL, name: String, command: String) throws {
        let fm = FileManager.default
        let bundle = servicesDir.appendingPathComponent("\(name).workflow", isDirectory: true)
        let contents = bundle.appendingPathComponent("Contents", isDirectory: true)
        try fm.createDirectory(at: contents, withIntermediateDirectories: true)

        try "flyweight\n".write(to: bundle.appendingPathComponent(markerFile), atomically: true, encoding: .utf8)

        let infoPlist: [String: Any] = [
            "NSServices": [[
                "NSMenuItem": ["default": name],
                "NSMessage": "runWorkflowAsService",
                "NSSendFileTypes": ["public.movie"]
            ]]
        ]
        let infoData = try PropertyListSerialization.data(fromPropertyList: infoPlist, format: .xml, options: 0)
        try infoData.write(to: contents.appendingPathComponent("Info.plist"))

        let actionUuid = UUID().uuidString
        let wflow: [String: Any] = [
            "AMApplicationBuild": "523",
            "AMApplicationVersion": "2.10",
            "AMDocumentVersion": "2",
            "actions": [[
                "action": [
                    "AMAccepts": ["Container": "List", "Optional": true, "Types": ["com.apple.cocoa.string"]],
                    "AMActionVersion": "2.0.3",
                    "AMApplication": ["Automator"],
                    "AMParameterProperties": [
                        "COMMAND_STRING": [:],
                        "CheckedForUserDefaultShell": [:],
                        "inputMethod": [:],
                        "shell": [:],
                        "source": [:]
                    ],
                    "AMProvides": ["Container": "List", "Types": ["com.apple.cocoa.string"]],
                    "ActionBundlePath": "/System/Library/Automator/Run Shell Script.action",
                    "ActionName": "Run Shell Script",
                    "ActionParameters": [
                        "COMMAND_STRING": command,
                        "CheckedForUserDefaultShell": true,
                        "inputMethod": 1,
                        "shell": "/bin/zsh",
                        "source": ""
                    ],
                    "BundleIdentifier": "com.apple.RunShellScript",
                    "CFBundleVersion": "2.0.3",
                    "CanShowSelectedItemsWhenRun": false,
                    "CanShowWhenRun": true,
                    "Category": ["AMCategoryUtilities"],
                    "Class Name": "RunShellScriptAction",
                    "InputUUID": UUID().uuidString,
                    "Keywords": ["Shell", "Script", "Command", "Run", "Unix"],
                    "OutputUUID": UUID().uuidString,
                    "UUID": actionUuid,
                    "UnlocalizedApplications": ["Automator"],
                    "arguments": [:]
                ],
                "isViewVisible": 1
            ]],
            "connectors": [:],
            "workflowMetaData": [
                "applicationBundleID": "com.apple.finder",
                "applicationBundleIDsByPath": ["/System/Library/CoreServices/Finder.app": "com.apple.finder"],
                "applicationPath": "/System/Library/CoreServices/Finder.app",
                "applicationPaths": ["/System/Library/CoreServices/Finder.app"],
                "inputTypeIdentifier": "com.apple.Automator.fileSystemObject.movie",
                "outputTypeIdentifier": "com.apple.Automator.nothing",
                "presentationMode": 15,
                "processesInput": 0,
                "serviceApplicationBundleID": "com.apple.finder",
                "serviceApplicationPath": "/System/Library/CoreServices/Finder.app",
                "serviceInputTypeIdentifier": "com.apple.Automator.fileSystemObject.movie",
                "serviceOutputTypeIdentifier": "com.apple.Automator.nothing",
                "serviceProcessesInput": 0,
                "systemImageName": "NSActionTemplate",
                "useAutomaticInputType": 0,
                "workflowTypeIdentifier": "com.apple.Automator.servicesMenu"
            ]
        ]
        let wflowData = try PropertyListSerialization.data(fromPropertyList: wflow, format: .xml, options: 0)
        try wflowData.write(to: contents.appendingPathComponent("document.wflow"))
    }
}
