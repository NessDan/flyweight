import AppKit

/// Exact Flyweight Light and Dark palettes (matches spec/UI.md and Themes/Light|Dark.xaml).
enum Theme {
    private static func dynamic(light: UInt32, dark: UInt32) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return hex(isDark ? dark : light)
        }
    }

    static func hex(_ rgb: UInt32, alpha: CGFloat = 1.0) -> NSColor {
        NSColor(
            srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255.0,
            green: CGFloat((rgb >> 8) & 0xFF) / 255.0,
            blue: CGFloat(rgb & 0xFF) / 255.0,
            alpha: alpha
        )
    }

    static let bg = dynamic(light: 0xF6F6F3, dark: 0x1A1B1D)
    static let surface = dynamic(light: 0xFFFFFF, dark: 0x242529)
    static let surfaceHover = dynamic(light: 0xEFEEEA, dark: 0x2E2F34)
    static let line = dynamic(light: 0xE1E0DA, dark: 0x38393E)
    static let lineStrong = dynamic(light: 0xB3B1A8, dark: 0x66676D)
    static let ink = dynamic(light: 0x1D1D1B, dark: 0xEDEDEA)
    static let inkMuted = dynamic(light: 0x64635C, dark: 0xA6A69F)
    static let accent = dynamic(light: 0x0E6E67, dark: 0x38CDBB)
    static let accentHover = dynamic(light: 0x0A5751, dark: 0x66DFD0)
    static let accentSoft = dynamic(light: 0xE1F1EE, dark: 0x123B37)
    static let onAccent = dynamic(light: 0xFFFFFF, dark: 0x06231F)
    static let danger = dynamic(light: 0xB42318, dark: 0xFF8A7A)
    static let dangerSoft = dynamic(light: 0xFCEBE8, dark: 0x3A1F1C)
    static let track = dynamic(light: 0xE4E3DD, dark: 0x3A3B40)
    static let previewBg = hex(0x101010)
}

/// Top-left origin container view so coordinates match Windows and Linux cleanly.
class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

/// Rounded bordered surface box that re-resolves dynamic colors on Light/Dark switches.
class SurfaceBox: NSView {
    var fillColor: NSColor = Theme.surface { didSet { needsDisplay = true } }
    var borderColor: NSColor = Theme.line { didSet { needsDisplay = true } }
    var borderWidth: CGFloat = 1 { didSet { needsDisplay = true } }
    var cornerRadius: CGFloat = 8 { didSet { needsDisplay = true } }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateLayer() {
        layer?.backgroundColor = fillColor.cgColor
        layer?.borderColor = borderColor.cgColor
        layer?.borderWidth = borderWidth
        layer?.cornerRadius = cornerRadius
    }

    override var wantsUpdateLayer: Bool { true }
}

/// Clickable styled pill/rounded button with hover feedback.
final class StyledButton: NSControl {
    enum Style {
        case primary
        case secondary
        case link
        case onPicture
        case iconClose
    }

    private let style: Style
    private let label = NSTextField(labelWithString: "")
    private var hovered = false
    private var tracking: NSTrackingArea?
    var onClick: (() -> Void)?

    var title: String {
        get { label.stringValue }
        set {
            label.stringValue = newValue
            invalidateIntrinsicContentSize()
            needsDisplay = true
        }
    }

    override var isEnabled: Bool {
        didSet {
            alphaValue = isEnabled ? 1.0 : 0.45
            needsDisplay = true
        }
    }

    init(title: String, style: Style) {
        self.style = style
        super.init(frame: .zero)
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false

        label.stringValue = title
        label.alignment = .center
        label.lineBreakMode = .byTruncatingTail
        label.translatesAutoresizingMaskIntoConstraints = false

        switch style {
        case .primary:
            label.font = .systemFont(ofSize: 13, weight: .semibold)
            label.textColor = Theme.onAccent
        case .secondary:
            label.font = .systemFont(ofSize: 13, weight: .regular)
            label.textColor = Theme.ink
        case .link:
            label.font = .systemFont(ofSize: 12, weight: .medium)
            label.textColor = Theme.accent
        case .onPicture:
            label.font = .systemFont(ofSize: 12, weight: .semibold)
            label.textColor = .white
        case .iconClose:
            label.font = .systemFont(ofSize: 14, weight: .medium)
            label.textColor = Theme.inkMuted
        }

        addSubview(label)
        let padH: CGFloat
        let padV: CGFloat
        switch style {
        case .primary, .secondary:
            padH = 14; padV = 6
        case .link:
            padH = 2; padV = 2
        case .onPicture:
            padH = 9; padV = 4
        case .iconClose:
            padH = 6; padV = 2
        }
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: leadingAnchor, constant: padH),
            label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -padH),
            label.topAnchor.constraint(equalTo: topAnchor, constant: padV),
            label.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -padV)
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        switch style {
        case .primary:
            layer?.cornerRadius = 6
            layer?.backgroundColor = (hovered ? Theme.accentHover : Theme.accent).cgColor
            layer?.borderWidth = 0
            label.textColor = Theme.onAccent
        case .secondary:
            layer?.cornerRadius = 6
            layer?.backgroundColor = (hovered ? Theme.surfaceHover : Theme.surface).cgColor
            layer?.borderColor = Theme.lineStrong.cgColor
            layer?.borderWidth = 1
            label.textColor = Theme.ink
        case .link:
            layer?.cornerRadius = 4
            layer?.backgroundColor = NSColor.clear.cgColor
            layer?.borderWidth = 0
            label.textColor = hovered ? Theme.accentHover : Theme.accent
        case .onPicture:
            layer?.cornerRadius = 6
            layer?.backgroundColor = NSColor(white: 0, alpha: hovered ? 1.0 : 0.7).cgColor
            layer?.borderWidth = 0
            label.textColor = .white
        case .iconClose:
            layer?.cornerRadius = 4
            layer?.backgroundColor = (hovered ? Theme.surfaceHover : NSColor.clear).cgColor
            layer?.borderWidth = 0
            label.textColor = hovered ? Theme.ink : Theme.inkMuted
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        tracking = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self)
        addTrackingArea(tracking!)
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = true
        needsDisplay = true
        NSCursor.pointingHand.set()
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        needsDisplay = true
        NSCursor.arrow.set()
    }

    override func mouseUp(with event: NSEvent) {
        guard isEnabled else { return }
        let pt = convert(event.locationInWindow, from: nil)
        if bounds.contains(pt) {
            onClick?()
        }
    }
}

/// Selectable level / custom preset card.
final class LevelCardView: NSView {
    let titleLabel = NSTextField(labelWithString: "")
    let captionLabel = NSTextField(labelWithString: "")
    private var hovered = false
    private var tracking: NSTrackingArea?

    var isSelected: Bool = false { didSet { needsDisplay = true } }
    var onSelect: (() -> Void)?

    init(title: String, caption: String) {
        super.init(frame: .zero)
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false

        titleLabel.stringValue = title
        titleLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        titleLabel.textColor = Theme.ink
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.translatesAutoresizingMaskIntoConstraints = false

        captionLabel.stringValue = caption
        captionLabel.font = .systemFont(ofSize: 12)
        captionLabel.textColor = Theme.inkMuted
        captionLabel.lineBreakMode = .byTruncatingTail
        captionLabel.translatesAutoresizingMaskIntoConstraints = false

        let stack = NSStackView(views: [titleLabel, captionLabel])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 2
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)

        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 9),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -9)
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        layer?.cornerRadius = 8
        if isSelected {
            layer?.backgroundColor = Theme.accentSoft.cgColor
            layer?.borderColor = Theme.accent.cgColor
            layer?.borderWidth = 1.5
        } else {
            layer?.backgroundColor = (hovered ? Theme.surfaceHover : Theme.surface).cgColor
            layer?.borderColor = Theme.line.cgColor
            layer?.borderWidth = 1
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        tracking = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self)
        addTrackingArea(tracking!)
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = true
        needsDisplay = true
        NSCursor.pointingHand.set()
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        needsDisplay = true
        NSCursor.arrow.set()
    }

    override func mouseUp(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if bounds.contains(pt) { onSelect?() }
    }
}

/// Dashed drop target button for main compress zone and Trim/crop first zone.
final class DropZoneView: NSView {
    private let titleLabel = NSTextField(labelWithString: "")
    private let subtitleLabel = NSTextField(labelWithString: "")
    private let symbolLabel = NSTextField(labelWithString: "")
    private var hovered = false
    private var tracking: NSTrackingArea?

    var isDropHighlighted = false { didSet { needsDisplay = true } }
    var onClick: (() -> Void)?

    init(symbol: String, title: String, subtitle: String, titleSize: CGFloat) {
        super.init(frame: .zero)
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false

        symbolLabel.stringValue = symbol
        symbolLabel.font = .systemFont(ofSize: 22, weight: .medium)
        symbolLabel.textColor = Theme.accent
        symbolLabel.alignment = .center

        titleLabel.stringValue = title
        titleLabel.font = .systemFont(ofSize: titleSize, weight: .semibold)
        titleLabel.textColor = Theme.ink
        titleLabel.alignment = .center

        subtitleLabel.stringValue = subtitle
        subtitleLabel.font = .systemFont(ofSize: 12)
        subtitleLabel.textColor = Theme.inkMuted
        subtitleLabel.alignment = .center

        let stack = NSStackView(views: [symbolLabel, titleLabel, subtitleLabel])
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 3
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 132),
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor, constant: 8),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -8)
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ dirtyRect: NSRect) {
        let rect = bounds.insetBy(dx: 1, dy: 1)
        let path = NSBezierPath(roundedRect: rect, xRadius: 10, yRadius: 10)
        let fill: NSColor = isDropHighlighted ? Theme.accentSoft : (hovered ? Theme.surfaceHover : Theme.surface)
        fill.setFill()
        path.fill()

        let stroke: NSColor = isDropHighlighted ? Theme.accent : (hovered ? Theme.accent : Theme.lineStrong)
        stroke.setStroke()
        path.lineWidth = isDropHighlighted ? 2.0 : 1.5
        let dashes: [CGFloat] = [5, 4]
        path.setLineDash(dashes, count: dashes.count, phase: 0)
        path.stroke()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        tracking = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self)
        addTrackingArea(tracking!)
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = true
        needsDisplay = true
        NSCursor.pointingHand.set()
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        needsDisplay = true
        NSCursor.arrow.set()
    }

    override func mouseUp(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if bounds.contains(pt) { onClick?() }
    }
}
