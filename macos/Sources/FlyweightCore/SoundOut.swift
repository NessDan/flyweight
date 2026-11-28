import Foundation
import AudioToolbox
import Darwin

private func flyweightAudioQueueCallback(
    userData: UnsafeMutableRawPointer?,
    queue: AudioQueueRef,
    buffer: AudioQueueBufferRef
) {
    guard let userData = userData else { return }
    let sound = Unmanaged<SoundOut>.fromOpaque(userData).takeUnretainedValue()
    sound.handleBufferCompleted(buffer)
}

/// Plays 48 kHz 16-bit stereo PCM through macOS CoreAudio (AudioQueue) and reports
/// how much audio has been heard so PartPlayer stays in exact lip-sync.
public class SoundOut {
    public static let rate = 48_000
    public static let bytesPerSecond = rate * 2 * 2
    /// A tenth of a second per audio block.
    public static let blockBytes = bytesPerSecond / 10
    private static let blockCount = 4

    private let lock = NSLock()
    private var queue: AudioQueueRef?
    private var freeBuffers: [AudioQueueBufferRef] = []
    private let freeSignal = DispatchSemaphore(value: 0)
    private var isOpen = false

    public init() {}

    deinit {
        close()
    }

    public func open() -> Bool {
        var format = AudioStreamBasicDescription(
            mSampleRate: Double(Self.rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 16,
            mReserved: 0
        )

        var newQueue: AudioQueueRef?
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        let status = AudioQueueNewOutput(
            &format,
            flyweightAudioQueueCallback,
            selfPtr,
            nil,
            nil,
            0,
            &newQueue
        )
        guard status == noErr, let q = newQueue else {
            return false
        }

        var allocated: [AudioQueueBufferRef] = []
        for _ in 0..<Self.blockCount {
            var buf: AudioQueueBufferRef?
            let allocStatus = AudioQueueAllocateBuffer(q, UInt32(Self.blockBytes), &buf)
            guard allocStatus == noErr, let b = buf else {
                AudioQueueDispose(q, true)
                return false
            }
            allocated.append(b)
        }

        lock.lock()
        queue = q
        freeBuffers = allocated
        isOpen = true
        lock.unlock()

        for _ in 0..<Self.blockCount {
            freeSignal.signal()
        }
        return true
    }

    fileprivate func handleBufferCompleted(_ buffer: AudioQueueBufferRef) {
        lock.lock()
        let active = isOpen
        if active {
            freeBuffers.append(buffer)
        }
        lock.unlock()
        if active {
            freeSignal.signal()
        }
    }

    public func write(_ sound: [UInt8], count rawCount: Int, cancel: CancelToken) -> Bool {
        let count = min(rawCount, min(sound.count, Self.blockBytes))
        guard count > 0 else { return true }

        while true {
            if cancel.isCancelled { return false }
            let waited = freeSignal.wait(timeout: .now() + .milliseconds(5))
            if waited == .timedOut {
                lock.lock()
                let openNow = isOpen
                lock.unlock()
                if !openNow { return false }
                continue
            }

            lock.lock()
            guard isOpen, let q = queue, !freeBuffers.isEmpty else {
                lock.unlock()
                return false
            }
            let buf = freeBuffers.removeLast()
            sound.withUnsafeBytes { raw in
                if let base = raw.baseAddress {
                    memcpy(buf.pointee.mAudioData, base, count)
                }
            }
            buf.pointee.mAudioDataByteSize = UInt32(count)
            let err = AudioQueueEnqueueBuffer(q, buf, 0, nil)
            lock.unlock()
            return err == noErr
        }
    }

    public var seconds: Double {
        lock.lock()
        guard isOpen, let q = queue else {
            lock.unlock()
            return 0
        }
        var ts = AudioTimeStamp()
        let status = AudioQueueGetCurrentTime(q, nil, &ts, nil)
        lock.unlock()
        guard status == noErr,
              (ts.mFlags.rawValue & AudioTimeStampFlags.sampleTimeValid.rawValue) != 0 else {
            return 0
        }
        return max(0, ts.mSampleTime / Double(Self.rate))
    }

    public func pause() {
        lock.lock()
        let q = isOpen ? queue : nil
        lock.unlock()
        if let q = q {
            AudioQueuePause(q)
        }
    }

    public func resume() {
        lock.lock()
        let q = isOpen ? queue : nil
        lock.unlock()
        if let q = q {
            AudioQueueStart(q, nil)
        }
    }

    public func close() {
        lock.lock()
        let q = queue
        queue = nil
        isOpen = false
        freeBuffers.removeAll()
        lock.unlock()

        if let q = q {
            AudioQueueStop(q, true)
            AudioQueueDispose(q, true)
        }
        for _ in 0..<Self.blockCount {
            freeSignal.signal()
        }
    }
}
