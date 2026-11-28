import AppKit
import FlyweightCore

/// Interactive four-corner crop overlay with 0.5s hold-still 4x loupe zoom.
/// Uses top-left (flipped) coordinates matching Windows CropBox.cs.
final class CropBoxView: NSView {
    static let leastSide: CGFloat = 32
    private static let leastPixelsAcross = 160
    private static let leastPixelsDown = 80
    private static let cornerReach: CGFloat = 14
    private static let snapReach: CGFloat = 6
    private static let arm: CGFloat = 16
    private static let thickness: CGFloat = 3
    private static let nearer: CGFloat = 4
    private static let stillFor: TimeInterval = 0.5
    private static let drift: CGFloat = 3

    override var isFlipped: Bool { true }

    var onChanged: ((Bool) -> Void)?
    var onZoomChanged: (() -> Void)?

    private(set) var area: CropArea = .whole
    private(set) var zoom: CGFloat = 1
    private(set) var zoomedAt: NSPoint = .zero

    var aspect: CGFloat = 16.0 / 9.0 {
        didSet {
            if aspect <= 0 { aspect = 16.0 / 9.0 }
            needsDisplay = true
        }
    }
    var videoWidth: Int = 0
    var videoHeight: Int = 0

    private var holdsLeft = false
    private var holdsTop = false
    private var holdsRight = false
    private var holdsBottom = false
    private var holdsBox = false
    private var grip: NSPoint = .zero
    private var stillTimer: Timer?
    private var stillAt: NSPoint = .zero
    private var trackingArea: NSTrackingArea?

    private var isHolding: Bool { holdsLeft || holdsTop || holdsRight || holdsBottom || holdsBox }
    private var holdsCorner: Bool { holdsLeft || holdsRight }

    var pictureRect: NSRect {
        let w = bounds.width
        let h = bounds.height
        guard w > 0, h > 0 else { return .zero }
        if w / h > aspect {
            let across = h * aspect
            return NSRect(x: (w - across) / 2, y: 0, width: across, height: h)
        }
        let down = w / aspect
        return NSRect(x: 0, y: (h - down) / 2, width: w, height: down)
    }

    var boxRect: NSRect {
        let pic = pictureRect
        guard !pic.isEmpty else { return .zero }
        return NSRect(
            x: pic.minX + CGFloat(area.left) * pic.width,
            y: pic.minY + CGFloat(area.top) * pic.height,
            width: CGFloat(area.right - area.left) * pic.width,
            height: CGFloat(area.bottom - area.top) * pic.height
        )
    }

    func reset() {
        letGo()
        area = .whole
        needsDisplay = true
        onChanged?(true)
    }

    func takeHold(at point: NSPoint) -> Bool {
        let box = boxRect
        guard !box.isEmpty, cornerNear(box: box, point: point) >= 0 else { return false }
        press(at: point)
        return true
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = trackingArea { removeTrackingArea(t) }
        trackingArea = NSTrackingArea(rect: bounds, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(trackingArea!)
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        press(at: pt)
    }

    override func mouseDragged(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        moveTo(pt)
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        updateCursor(for: pt)
    }

    override func mouseUp(with event: NSEvent) {
        guard isHolding else { return }
        letGo()
        onChanged?(true)
    }

    private func press(at point: NSPoint) {
        let box = boxRect
        guard !box.isEmpty else { return }

        let corner = cornerNear(box: box, point: point)
        if corner >= 0 {
            holdsLeft = (corner == 0 || corner == 2)
            holdsRight = !holdsLeft
            holdsTop = corner < 2
            holdsBottom = !holdsTop
            stillFrom(point)
        } else if !area.isWhole && box.contains(point) {
            holdsBox = true
            grip = NSPoint(x: point.x - box.minX, y: point.y - box.minY)
        }
    }

    private func moveTo(_ point: NSPoint) {
        guard isHolding else {
            updateCursor(for: point)
            return
        }

        if holdsCorner && zoom == 1 && hypot(point.x - stillAt.x, point.y - stillAt.y) > Self.drift {
            stillFrom(point)
        }

        let pic = pictureRect
        guard pic.width > 0, pic.height > 0 else { return }
        let x = Double((point.x - pic.minX) / pic.width)
        let y = Double((point.y - pic.minY) / pic.height)
        let snapAcross = Double(Self.snapReach / zoom / pic.width)
        let snapDown = Double(Self.snapReach / zoom / pic.height)
        var left = area.left, top = area.top, right = area.right, bottom = area.bottom

        if holdsBox {
            (left, right) = place(start: x - Double(grip.x / pic.width), length: right - left, reach: snapAcross)
            (top, bottom) = place(start: y - Double(grip.y / pic.height), length: bottom - top, reach: snapDown)
        } else {
            let across = Double(least(shown: pic.width, pixels: videoWidth, leastPixels: Self.leastPixelsAcross) / pic.width)
            let down = Double(least(shown: pic.height, pixels: videoHeight, leastPixels: Self.leastPixelsDown) / pic.height)
            if holdsLeft { left = onEdge(max(0, min(x, right - across)), edge: 0, reach: snapAcross) }
            if holdsRight { right = onEdge(min(1, max(x, left + across)), edge: 1, reach: snapAcross) }
            if holdsTop { top = onEdge(max(0, min(y, bottom - down)), edge: 0, reach: snapDown) }
            if holdsBottom { bottom = onEdge(min(1, max(y, top + down)), edge: 1, reach: snapDown) }
        }

        if let next = try? CropArea(left: left, top: top, right: right, bottom: bottom) {
            area = next
            needsDisplay = true
            onChanged?(false)
        }
    }

    private func rest() {
        stillTimer?.invalidate()
        stillTimer = nil
        guard holdsCorner, zoom <= 1 else { return }
        let box = boxRect
        zoomedAt = NSPoint(x: holdsLeft ? box.minX : box.maxX, y: holdsTop ? box.minY : box.maxY)
        zoom = Self.nearer
        needsDisplay = true
        onZoomChanged?()
    }

    private func stillFrom(_ point: NSPoint) {
        stillAt = point
        stillTimer?.invalidate()
        stillTimer = Timer.scheduledTimer(withTimeInterval: Self.stillFor, repeats: false) { [weak self] _ in
            self?.rest()
        }
    }

    private func letGo() {
        stillTimer?.invalidate()
        stillTimer = nil
        holdsLeft = false; holdsTop = false; holdsRight = false; holdsBottom = false; holdsBox = false
        if zoom == 1 { return }
        zoom = 1
        needsDisplay = true
        onZoomChanged?()
    }

    override func draw(_ dirtyRect: NSRect) {
        let pic = pictureRect
        guard !pic.isEmpty else { return }
        let box = boxRect
        let scale = 1.0 / zoom

        if !area.isWhole {
            let mask = NSBezierPath(rect: pic)
            mask.appendRect(box)
            mask.windingRule = .evenOdd
            NSColor(white: 0, alpha: 150.0 / 255.0).setFill()
            mask.fill()

            let frame = NSBezierPath(rect: box)
            frame.lineWidth = scale
            NSColor(white: 1, alpha: 220.0 / 255.0).setStroke()
            frame.stroke()
        }

        let armLen = Self.arm * scale
        let thick = Self.thickness * scale
        let arms: [NSRect] = [
            NSRect(x: box.minX, y: box.minY, width: armLen, height: thick),
            NSRect(x: box.minX, y: box.minY, width: thick, height: armLen),
            NSRect(x: box.maxX - armLen, y: box.minY, width: armLen, height: thick),
            NSRect(x: box.maxX - thick, y: box.minY, width: thick, height: armLen),
            NSRect(x: box.minX, y: box.maxY - thick, width: armLen, height: thick),
            NSRect(x: box.minX, y: box.maxY - armLen, width: thick, height: armLen),
            NSRect(x: box.maxX - armLen, y: box.maxY - thick, width: armLen, height: thick),
            NSRect(x: box.maxX - thick, y: box.maxY - armLen, width: thick, height: armLen)
        ]

        NSColor(white: 0, alpha: 160.0 / 255.0).setFill()
        for rect in arms {
            rect.insetBy(dx: -scale, dy: -scale).fill()
        }
        NSColor.white.setFill()
        for rect in arms {
            rect.fill()
        }
    }

    private func cornerNear(box: NSRect, point: NSPoint) -> Int {
        let corners = [
            NSPoint(x: box.minX, y: box.minY),
            NSPoint(x: box.maxX, y: box.minY),
            NSPoint(x: box.minX, y: box.maxY),
            NSPoint(x: box.maxX, y: box.maxY)
        ]
        var nearest = -1
        var dist = Self.cornerReach
        for (i, c) in corners.enumerated() {
            let d = hypot(c.x - point.x, c.y - point.y)
            if d <= dist {
                nearest = i
                dist = d
            }
        }
        return nearest
    }

    private func updateCursor(for point: NSPoint) {
        let box = boxRect
        guard !box.isEmpty else { NSCursor.arrow.set(); return }
        if cornerNear(box: box, point: point) >= 0 {
            NSCursor.crosshair.set()
        } else if !area.isWhole && box.contains(point) {
            NSCursor.openHand.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    private func least(shown: CGFloat, pixels: Int, leastPixels: Int) -> CGFloat {
        let l = pixels > 0 ? max(Self.leastSide, CGFloat(leastPixels) * shown / CGFloat(pixels)) : Self.leastSide
        return min(l, shown)
    }

    private func place(start rawStart: Double, length: Double, reach: Double) -> (Double, Double) {
        let start = max(0, min(rawStart, 1 - length))
        if start <= reach { return (0, length) }
        if 1 - length - start <= reach { return (1 - length, 1) }
        return (start, start + length)
    }

    private func onEdge(_ side: Double, edge: Double, reach: Double) -> Double {
        abs(side - edge) <= reach ? edge : side
    }
}
