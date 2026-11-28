import Foundation

public final class AppSettings: Codable {
    public static let fileName = "settings.json"

    public static var defaultPath: String {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        return appSupport.appendingPathComponent("Flyweight", isDirectory: true).appendingPathComponent(fileName).path
    }

    public var selectedLevel: LevelId = .balanced
    public var outputFolder: String?
    private var light: LevelSettings?
    private var balanced: LevelSettings?
    private var maximum: LevelSettings?
    public var selectedCustomId: String?
    public var customPresets: [CustomPreset] = []
    public var windowWidth: Double = 0

    enum CodingKeys: String, CodingKey {
        case selectedLevel = "SelectedLevel"
        case outputFolder = "OutputFolder"
        case light = "Light"
        case balanced = "Balanced"
        case maximum = "Maximum"
        case selectedCustomId = "SelectedCustomId"
        case customPresets = "CustomPresets"
        case windowWidth = "WindowWidth"
    }

    public init() {
        fillMissing()
    }

    public required init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        selectedLevel = try c.decodeIfPresent(LevelId.self, forKey: .selectedLevel) ?? .balanced
        outputFolder = try c.decodeIfPresent(String.self, forKey: .outputFolder)
        light = try c.decodeIfPresent(LevelSettings.self, forKey: .light)
        balanced = try c.decodeIfPresent(LevelSettings.self, forKey: .balanced)
        maximum = try c.decodeIfPresent(LevelSettings.self, forKey: .maximum)
        selectedCustomId = try c.decodeIfPresent(String.self, forKey: .selectedCustomId)
        customPresets = try c.decodeIfPresent([CustomPreset].self, forKey: .customPresets) ?? []
        windowWidth = try c.decodeIfPresent(Double.self, forKey: .windowWidth) ?? 0
        tidyAfterLoading()
    }

    public var selected: LevelSettings {
        if let custom = findCustom(selectedCustomId) { return custom.settings }
        return get(selectedLevel)
    }

    public func updateSelected(_ mutate: (inout LevelSettings) -> Void) {
        if let id = selectedCustomId, let idx = customPresets.firstIndex(where: { $0.id == id }) {
            mutate(&customPresets[idx].settings)
        } else {
            fillMissing()
            switch selectedLevel {
            case .light: mutate(&light!)
            case .balanced: mutate(&balanced!)
            case .maximum: mutate(&maximum!)
            }
        }
    }

    public func selectLevel(_ level: LevelId) {
        selectedLevel = level
        selectedCustomId = nil
    }

    public func selectCustom(_ id: String) {
        selectedCustomId = id
    }

    public func findCustom(_ id: String?) -> CustomPreset? {
        guard let id = id else { return nil }
        return customPresets.first { $0.id == id }
    }

    @discardableResult
    public func addCustom(name: String, copyFrom: LevelSettings) -> CustomPreset {
        let rawId = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        let id = String(rawId.prefix(8))
        let preset = CustomPreset(id: id, name: name, settings: copyFrom)
        customPresets.append(preset)
        return preset
    }

    public func renameCustom(_ id: String, to name: String) {
        if let idx = customPresets.firstIndex(where: { $0.id == id }) {
            customPresets[idx].name = name
        }
    }

    public func removeCustom(_ id: String?) {
        guard let id = id else { return }
        customPresets.removeAll { $0.id == id }
        if selectedCustomId == id { selectedCustomId = nil }
    }

    public func suggestPresetName() -> String {
        let stem = "My preset"
        var candidate = stem
        var n = 2
        while customPresets.contains(where: { $0.name.caseInsensitiveCompare(candidate) == .orderedSame }) {
            candidate = "\(stem) \(n)"
            n += 1
        }
        return candidate
    }

    public func get(_ level: LevelId) -> LevelSettings {
        fillMissing()
        switch level {
        case .light: return light!
        case .balanced: return balanced!
        case .maximum: return maximum!
        }
    }

    public func set(_ level: LevelId, _ settings: LevelSettings) {
        switch level {
        case .light: light = settings
        case .balanced: balanced = settings
        case .maximum: maximum = settings
        }
    }

    public func reset(_ level: LevelId) {
        set(level, Presets.default(level))
    }

    public func isDefault(_ level: LevelId) -> Bool {
        get(level).sameAs(Presets.default(level))
    }

    public static func load(from path: String = defaultPath) -> AppSettings {
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let loaded = try? JSONDecoder().decode(AppSettings.self, from: data) else {
            return AppSettings()
        }
        return loaded
    }

    public func save(to path: String = defaultPath) throws {
        fillMissing()
        let changesOnly = AppSettings()
        changesOnly.selectedLevel = selectedLevel
        changesOnly.selectedCustomId = selectedCustomId
        changesOnly.customPresets = customPresets
        changesOnly.outputFolder = outputFolder
        changesOnly.windowWidth = windowWidth
        changesOnly.light = isDefault(.light) ? nil : light
        changesOnly.balanced = isDefault(.balanced) ? nil : balanced
        changesOnly.maximum = isDefault(.maximum) ? nil : maximum

        let url = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(changesOnly)
        let tempURL = URL(fileURLWithPath: path + ".tmp")
        try data.write(to: tempURL, options: .atomic)
        _ = try? FileManager.default.removeItem(at: url)
        try FileManager.default.moveItem(at: tempURL, to: url)
    }

    private func tidyAfterLoading() {
        if let l = light, Presets.isRetiredDefault(.light, l) { light = nil }
        if let b = balanced, Presets.isRetiredDefault(.balanced, b) { balanced = nil }
        if let m = maximum, Presets.isRetiredDefault(.maximum, m) { maximum = nil }
        fillMissing()
        if findCustom(selectedCustomId) == nil { selectedCustomId = nil }
    }

    private func fillMissing() {
        if light == nil { light = Presets.default(.light) }
        if balanced == nil { balanced = Presets.default(.balanced) }
        if maximum == nil { maximum = Presets.default(.maximum) }
    }
}
