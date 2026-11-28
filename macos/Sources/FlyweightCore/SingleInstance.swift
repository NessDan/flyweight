import Foundation
import Darwin

@_silgen_name("flock")
private func posixFlock(_ fd: Int32, _ operation: Int32) -> Int32

/// Keeps one window running via a per-user lock file + Unix domain socket.
public final class SingleInstance {
    private let id: String
    private var lockFd: Int32 = -1
    private var serverFd: Int32 = -1
    private var stopped = false
    private let lock = NSLock()

    public init(id: String = "flyweight") {
        self.id = id
    }

    deinit {
        close()
    }

    private static func baseDir() -> String {
        let dir = NSTemporaryDirectory()
        return dir.hasSuffix("/") ? String(dir.dropLast()) : dir
    }

    private static func lockPath(id: String) -> String {
        "\(baseDir())/\(id)-\(NSUserName()).lock"
    }

    private static func socketPath(id: String) -> String {
        "\(baseDir())/\(id)-\(NSUserName()).sock"
    }

    public func tryBecomePrimary() -> Bool {
        let path = Self.lockPath(id: id)
        let fd = Darwin.open(path, O_CREAT | O_RDWR, 0o600)
        guard fd >= 0 else { return false }
        if posixFlock(fd, LOCK_EX | LOCK_NB) == 0 {
            lockFd = fd
            return true
        }
        Darwin.close(fd)
        return false
    }

    public func startListening(onMessage: @escaping (String) -> Void) {
        let sockPath = Self.socketPath(id: id)
        Darwin.unlink(sockPath)

        let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return }

        var addr = sockaddr_un()
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(sockPath.utf8)
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path) - 1
        guard bytes.count <= maxLen else {
            Darwin.close(fd)
            return
        }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            raw.initializeMemory(as: UInt8.self, repeating: 0)
            bytes.withUnsafeBytes { src in
                if let dstBase = raw.baseAddress, let srcBase = src.baseAddress {
                    memcpy(dstBase, srcBase, bytes.count)
                }
            }
        }

        let bindResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.bind(fd, sa, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bindResult == 0, Darwin.listen(fd, 16) == 0 else {
            Darwin.close(fd)
            return
        }

        lock.lock()
        serverFd = fd
        lock.unlock()

        DispatchQueue.global(qos: .utility).async { [weak self] in
            while let self = self {
                self.lock.lock()
                let isStopped = self.stopped
                let sfd = self.serverFd
                self.lock.unlock()
                if isStopped || sfd < 0 { break }

                let client = Darwin.accept(sfd, nil, nil)
                if client < 0 {
                    if errno == EINTR { continue }
                    break
                }

                var data = Data()
                var buf = [UInt8](repeating: 0, count: 4096)
                while true {
                    let n = Darwin.read(client, &buf, buf.count)
                    if n <= 0 { break }
                    data.append(contentsOf: buf[0..<n])
                }
                Darwin.close(client)
                if let msg = String(data: data, encoding: .utf8), !msg.isEmpty {
                    onMessage(msg)
                }
            }
        }
    }

    public static func send(id: String = "flyweight", message: String, timeoutMs: Int = 5000) -> Bool {
        let deadline = Date().addingTimeInterval(Double(timeoutMs) / 1000.0)
        let sockPath = socketPath(id: id)

        while Date() < deadline {
            let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
            if fd >= 0 {
                var addr = sockaddr_un()
                addr.sun_family = sa_family_t(AF_UNIX)
                let bytes = Array(sockPath.utf8)
                let maxLen = MemoryLayout.size(ofValue: addr.sun_path) - 1
                if bytes.count <= maxLen {
                    withUnsafeMutableBytes(of: &addr.sun_path) { raw in
                        raw.initializeMemory(as: UInt8.self, repeating: 0)
                        bytes.withUnsafeBytes { src in
                            if let d = raw.baseAddress, let s = src.baseAddress {
                                memcpy(d, s, bytes.count)
                            }
                        }
                    }
                    let connected = withUnsafePointer(to: &addr) { ptr in
                        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                            Darwin.connect(fd, sa, socklen_t(MemoryLayout<sockaddr_un>.size))
                        }
                    }
                    if connected == 0 {
                        let payload = Array(message.utf8)
                        payload.withUnsafeBytes { raw in
                            if let base = raw.baseAddress {
                                _ = Darwin.write(fd, base, payload.count)
                            }
                        }
                        Darwin.close(fd)
                        return true
                    }
                }
                Darwin.close(fd)
            }
            Thread.sleep(forTimeInterval: 0.02)
        }
        return false
    }

    public func close() {
        lock.lock()
        stopped = true
        let sfd = serverFd
        serverFd = -1
        let lfd = lockFd
        lockFd = -1
        lock.unlock()

        if sfd >= 0 {
            Darwin.shutdown(sfd, SHUT_RDWR)
            Darwin.close(sfd)
            Darwin.unlink(Self.socketPath(id: id))
        }
        if lfd >= 0 {
            _ = posixFlock(lfd, LOCK_UN)
            Darwin.close(lfd)
        }
    }
}
