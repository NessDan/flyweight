import Foundation
import Darwin

/// Tracks active child ffmpeg/ffprobe processes so none can outlive Flyweight on cancel or quit.
public final class ChildProcessGuard {
    private static let lock = NSLock()
    private static var trackedPids: Set<Int32> = []
    private static var installedExitHook = false

    public static func attach(_ process: Process) {
        let pid = process.processIdentifier
        guard pid > 0 else { return }
        lock.lock()
        if !installedExitHook {
            installedExitHook = true
            atexit {
                ChildProcessGuard.killAll()
            }
        }
        trackedPids.insert(pid)
        lock.unlock()
    }

    public static func detach(_ process: Process) {
        let pid = process.processIdentifier
        guard pid > 0 else { return }
        lock.lock()
        trackedPids.remove(pid)
        lock.unlock()
    }

    public static func kill(_ process: Process) {
        let pid = process.processIdentifier
        if process.isRunning {
            process.terminate()
            if pid > 0 {
                Darwin.kill(pid, SIGKILL)
            }
        }
        detach(process)
    }

    public static func killAll() {
        lock.lock()
        let pids = trackedPids
        trackedPids.removeAll()
        lock.unlock()
        for pid in pids {
            Darwin.kill(pid, SIGKILL)
        }
    }

    public static func lowerPriority(_ process: Process) {
        let pid = process.processIdentifier
        if pid > 0 {
            _ = setpriority(PRIO_PROCESS, id_t(pid), 10)
        }
    }
}

/// Thread-safe cooperative cancellation token mirroring CancellationToken.
public final class CancelToken {
    private let lock = NSLock()
    private var cancelled = false
    private var handlers: [() -> Void] = []

    public init() {}

    public var isCancelled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelled
    }

    public func cancel() {
        lock.lock()
        if cancelled {
            lock.unlock()
            return
        }
        cancelled = true
        let list = handlers
        handlers.removeAll()
        lock.unlock()
        for fn in list { fn() }
    }

    public func onCancel(_ handler: @escaping () -> Void) {
        lock.lock()
        if cancelled {
            lock.unlock()
            handler()
            return
        }
        handlers.append(handler)
        lock.unlock()
    }
}
