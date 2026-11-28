import AppKit
import FlyweightCore

/// 12-cell thumbnail strip with start/end handles and live playhead.
/// Uses top-left (flipped) coordinates matching Windows TrimStrip.cs.
final class TrimStripView: NSView {
    static let cells = 12
    static let inset: CGFloat = 8
    private static let pictureMargin: CGFloat = 5
    private static let handleWidth: CGFloat = 8
    private static let cellGap: CGFloat = 2
    private static let grab: CGFloat = 12

    override var isFlipped: Bool { true }

    var onMoved: ((TrimHandle, Bool) -> Void)?
    var onPicked: ((Double) -> Void)?

    private var pictures: [NSImage?] = Array(repeating: nil, count: cells)
    private var selection: TrimSelection?
    private var dragging = false
    private var pressedAt: CGFloat?
    private var active: TrimHandle = .start
    private var trackingArea: NSTrackingArea?

    var position: Double? {
        didSet {
            if oldValue != position { needsDisplay = true }
        }
    }

    private var trackWidth: CGFloat { max(1, bounds.width - 2 * Self.inset) }

    func attach(_ selection: TrimSelection) {
        self.selection = selection
        needsDisplay = true
    }

    func setPicture(cell: Int, image: NSImage) {
        guard cell >= 0, cell < Self.cells else { return }
        pictures[cell] = image
        needsDisplay = true
    }

    func refresh() {
        needsDisplay = true
    }

    private func xOf(_ seconds: Double) -> CGFloat {
        guard let sel = selection, sel.duration > 0 else { return Self.inset }
        return Self.inset + CGFloat(seconds / sel.duration) * trackWidth
    }

    private func secondsAt(_ x: CGFloat) -> Double {
        guard let sel = selection else { return 0 }
        return Double((x - Self.inset) / trackWidth) * sel.duration
    }

    private func handleNear(_ x: CGFloat) -> TrimHandle {
        guard let sel = selection else { return .start }
        return abs(x - xOf(sel.start)) <= abs(x - xOf(sel.end)) ? .start : .end
    }

    private func isBetweenHandles(_ x: CGFloat) -> Bool {
        guard let sel = selection else { return false }
        return x > xOf(sel.start) + Self.grab && x < xOf(sel.end) - Self.grab
    }

    private func dragTo(handle: TrimHandle, x: CGFloat, settled: Bool) {
        guard let sel = selection else { return }
        active = handle
        sel.move(handle, to: secondsAt(x))
        needsDisplay = true
        onMoved?(handle, settled)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = trackingArea { removeTrackingArea(t) }
        trackingArea = NSTrackingArea(rect: bounds, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(trackingArea!)
    }

    override func mouseMoved(with event: NSEvent) {
        let x = convert(event.locationInWindow, from: nil).x
        if isBetweenHandles(x) {
            NSCursor.pointingHand.set()
        } else {
            NSCursor.resizeLeftRight.set()
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard selection != nil else { return }
        let x = convert(event.locationInWindow, from: nil).x
        if isBetweenHandles(x) {
            pressedAt = x
        } else {
            dragging = true
            dragTo(handle: handleNear(x), x: x, settled: false)
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard pressedAt == nil, dragging else { return }
        let x = convert(event.locationInWindow, from: nil).x
        dragTo(handle: active, x: x, settled: false)
    }

    override func mouseUp(with event: NSEvent) {
        let x = convert(event.locationInWindow, from: nil).x
        if let at = pressedAt {
            pressedAt = nil
            onPicked?(secondsAt(at))
        } else if dragging {
            dragging = false
            dragTo(handle: active, x: x, settled: true)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let sel = selection,
              bounds.width > 2 * Self.inset,
              bounds.height > 2 * Self.pictureMargin else { return }

        let track = NSRect(x: Self.inset, y: Self.pictureMargin, width: trackWidth, height: bounds.height - 2 * Self.pictureMargin)
        let cellWidth = (track.width - Self.cellGap * CGFloat(Self.cells - 1)) / CGFloat(Self.cells)

        for i in 0..<Self.cells {
            let cell = NSRect(x: track.minX + CGFloat(i) * (cellWidth + Self.cellGap), y: track.minY, width: cellWidth, height: track.height)
            Theme.track.setFill()
            cell.fill()
            if let img = pictures[i] {
                drawFilling(img, in: cell)
            }
        }

        let startX = xOf(sel.start)
        let endX = xOf(sel.end)
        let veil = Theme.bg.withAlphaComponent(200.0 / 255.0)
        veil.setFill()
        if startX > track.minX {
            NSRect(x: track.minX, y: track.minY, width: startX - track.minX, height: track.height).fill()
        }
        if endX < track.maxX {
            NSRect(x: endX, y: track.minY, width: track.maxX - endX, height: track.height).fill()
        }

        Theme.accent.setStroke()
        let topLine = NSBezierPath()
        topLine.lineWidth = 2
        topLine.move(to: NSPoint(x: startX, y: track.minY - 1))
        topLine.line(to: NSPoint(x: endX, y: track.minY - 1))
        topLine.stroke()

        let bottomLine = NSBezierPath()
        bottomLine.lineWidth = 2
        bottomLine.move(to: NSPoint(x: startX, y: track.maxY + 1))
        bottomLine.line(to: NSPoint(x: endX, y: track.maxY + 1))
        bottomLine.stroke()

        if let pos = position {
            let at = xOf(pos)
            NSColor.black.setFill()
            NSRect(x: at - 2, y: track.minY, width: 4, height: track.height).fill()
            NSColor.white.setFill()
            NSRect(x: at - 1, y: track.minY, width: 2, height: track.height).fill()
        }

        for hx in [startX, endX] {
            let handleRect = NSRect(x: hx - Self.handleWidth / 2, y: 0, width: Self.handleWidth, height: bounds.height)
            let path = NSBezierPath(roundedRect: handleRect, xRadius: 3, yRadius: 3)
            Theme.accent.setFill()
            path.fill()

            Theme.onAccent.setFill()
            NSRect(x: hx - 1, y: bounds.height / 2 - 7, width: 2, height: 14).fill()
        }
    }

    private func drawFilling(_ image: NSImage, in cell: NSRect) {
        let size = image.size
        guard size.width > 0, size.height > 0 else { return }
        let scale = max(cell.width / size.width, cell.height / size.height)
        let w = size.width * scale
        let h = size.height * scale
        let target = NSRect(x: cell.minX + (cell.width - w) / 2, y: cell.minY + (cell.height - h) / 2, width: w, height: h)

        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(rect: cell).addClip()
        image.draw(in: target, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: nil)
        NSGraphicsContext.restoreGraphicsState()
    }
}
