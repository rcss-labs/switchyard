import Foundation

/// A connected stream socket that delivers newline-delimited frames. One reader thread per
/// connection; writes are serialised. Used by the client and by the fake Core server.
public final class SocketConnection: @unchecked Sendable {
    private let fd: Int32
    private let writeLock = NSLock()
    private let stateLock = NSLock()
    private var closed = false
    /// Complete lines (without the trailing LF). Finishes at end of stream.
    public let lines: AsyncStream<Data>
    private let continuation: AsyncStream<Data>.Continuation

    public init(fd: Int32) {
        self.fd = fd
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        (lines, continuation) = AsyncStream<Data>.makeStream(bufferingPolicy: .unbounded)
        let fd = fd
        let continuation = continuation
        let thread = Thread {
            var buffer = Data()
            var chunk = [UInt8](repeating: 0, count: 64 * 1024)
            while true {
                let n = read(fd, &chunk, chunk.count)
                if n <= 0 { break }
                // Only the new bytes can hold a newline: scanning the whole buffer again for every chunk
                // made a multi-megabyte answer (machine.status with many sessions) take seconds to arrive.
                let scanFrom = buffer.count
                buffer.append(chunk, count: n)
                var lineStart = 0
                for offset in scanFrom..<buffer.count where buffer[buffer.startIndex + offset] == 0x0A {
                    if offset > lineStart { continuation.yield(buffer.subdata(in: (buffer.startIndex + lineStart)..<(buffer.startIndex + offset))) }
                    lineStart = offset + 1
                }
                if lineStart > 0 { buffer.removeSubrange(buffer.startIndex..<(buffer.startIndex + lineStart)) }
            }
            continuation.finish()
        }
        thread.name = "switchyard.socket.reader"
        thread.start()
    }

    public static func connect(path: String) throws -> SocketConnection {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw CoreError.connectFailed(String(cString: strerror(errno))) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let capacity = MemoryLayout.size(ofValue: addr.sun_path)
        guard path.utf8.count < capacity else {
            Foundation.close(fd)
            throw CoreError.connectFailed("socket path too long")
        }
        withUnsafeMutablePointer(to: &addr.sun_path) { p in
            p.withMemoryRebound(to: CChar.self, capacity: capacity) { _ = strlcpy($0, path, capacity) }
        }
        let rc = withUnsafePointer(to: &addr) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Foundation.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard rc == 0 else {
            let message = String(cString: strerror(errno))
            Foundation.close(fd)
            throw CoreError.connectFailed(message)
        }
        return SocketConnection(fd: fd)
    }

    /// Writes one frame followed by LF.
    public func send(_ data: Data) throws {
        var framed = data
        framed.append(0x0A)
        writeLock.lock(); defer { writeLock.unlock() }
        try framed.withUnsafeBytes { raw in
            var offset = 0
            while offset < raw.count {
                let n = write(fd, raw.baseAddress! + offset, raw.count - offset)
                if n <= 0 { throw CoreError.connectFailed("write failed: \(String(cString: strerror(errno)))") }
                offset += n
            }
        }
    }

    /// Unblocks the reader and releases the descriptor. Safe to call more than once.
    public func close() {
        stateLock.lock()
        if closed { stateLock.unlock(); return }
        closed = true
        stateLock.unlock()
        shutdown(fd, SHUT_RDWR)
        // The reader thread sees EOF and finishes the stream; closing the fd here is safe
        // because no other thread uses it after shutdown.
        Foundation.close(fd)
    }
}
