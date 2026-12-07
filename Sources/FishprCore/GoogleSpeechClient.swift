import Foundation

/// Pure Swift streaming client for Google's WebChannel speech service — the exact same backend
/// used by srafis/fishpr (`src/transcribe.rs`). Audio streams up while you speak so the transcript
/// arrives ~0.5–1.0s after release regardless of clip length.
public enum GoogleSpeechProtocol {
    public static let endpoint = URL(string: "https://speechs3proto2-pa.googleapis.com/s3web/prod/streaming/channel")!
    public static let apiKey = "AIzaSyD6n9asBjvx1yBHfhFhfw_kpS9Faq0BZHM"
    public static let origin = "https://gemini.google.com"
    public static let referer = "https://gemini.google.com/"
    public static let language = Data("en-US".utf8)
    public static let replyField: UInt64 = 1_253_625
    public static let endOfAudio = Data([0x18, 0x01])
    public static let maxUploadBytes = 160_000 // 5s of 16kHz s16le

    /// Length-delimited protobuf field.
    public static func field(_ number: UInt64, _ payload: Data) -> Data {
        var out = Data()
        out.reserveCapacity(payload.count + 8)
        putVarint(&out, (number << 3) | 2)
        putVarint(&out, UInt64(payload.count))
        out.append(payload)
        return out
    }

    public static func putVarint(_ out: inout Data, _ value: UInt64) {
        var n = value
        while n >= 0x80 {
            out.append(UInt8((n & 0x7F) | 0x80))
            n >>= 7
        }
        out.append(UInt8(n))
    }

    /// Session configuration protobuf (identical to fishpr's `config()`).
    public static func configMessage(language: Data = GoogleSpeechProtocol.language) -> Data {
        var sampleRateLE = Float32(16_000.0).bitPattern.littleEndian
        var audio = Data([0x15])
        withUnsafeBytes(of: &sampleRateLE) { audio.append(contentsOf: $0) }
        audio.append(contentsOf: [0x18, 0x00, 0x20, 0x01])

        var f294000 = Data()
        f294000.append(field(2, Data("bard-web-frontend".utf8)))
        f294000.append(field(8, Data("Web".utf8)))

        var f294500 = Data()
        f294500.append(field(1, field(10, language)))
        f294500.append(contentsOf: [0x28, 0x01, 0xc0, 0x02, 0x01, 0xa0, 0x03, 0x01])

        var out = Data()
        out.append(field(1, Data("beyond-a2a-recognizer".utf8)))
        out.append(contentsOf: [0x10, 0x00])
        out.append(field(293_000, field(2, field(1, language))))
        out.append(field(293_100, audio))
        out.append(field(294_000, f294000))
        out.append(field(294_500, f294500))
        return out
    }

    public enum ProtoValue {
        case int(UInt64)
        case bytes(Data)
        case fixed
    }

    public static func parseFields(_ data: Data) -> [(UInt64, ProtoValue)] {
        let bytes = Array(data)
        var idx = 0
        var result: [(UInt64, ProtoValue)] = []

        func readVarint() -> UInt64? {
            var n: UInt64 = 0
            var shift: UInt64 = 0
            while shift < 64 && idx < bytes.count {
                let b = bytes[idx]
                idx += 1
                n |= UInt64(b & 0x7F) << shift
                if b < 0x80 { return n }
                shift += 7
            }
            return nil
        }

        while idx < bytes.count {
            guard let key = readVarint() else { break }
            let wireType = key & 7
            let number = key >> 3
            switch wireType {
            case 0:
                guard let v = readVarint() else { return result }
                result.append((number, .int(v)))
            case 1:
                guard idx + 8 <= bytes.count else { return result }
                idx += 8
                result.append((number, .fixed))
            case 2:
                guard let len = readVarint(), let n = Int(exactly: len), idx + n <= bytes.count else {
                    return result
                }
                let slice = Data(bytes[idx..<(idx + n)])
                idx += n
                result.append((number, .bytes(slice)))
            case 5:
                guard idx + 4 <= bytes.count else { return result }
                idx += 4
                result.append((number, .fixed))
            default:
                return result
            }
        }
        return result
    }

    private static func firstInt(_ msg: Data, field number: UInt64) -> UInt64? {
        for (n, v) in parseFields(msg) {
            if n == number, case let .int(i) = v { return i }
        }
        return nil
    }

    private static func bytesFields(_ msg: Data, field number: UInt64) -> [Data] {
        parseFields(msg).compactMap { n, v in
            if n == number, case let .bytes(b) = v { return b }
            return nil
        }
    }

    /// Extracts transcript text from one protobuf reply message. Throws on service error.
    public static func parseReply(_ msg: Data) throws -> String? {
        if firstInt(msg, field: 1) == 2 {
            let code = firstInt(msg, field: 2) ?? 0
            throw SpeechServiceError.serviceError(code)
        }
        guard let wrapped = bytesFields(msg, field: replyField).first,
              let result = bytesFields(wrapped, field: 1).first
        else {
            return nil
        }
        var text = ""
        for hypothesis in bytesFields(result, field: 3) {
            for token in bytesFields(hypothesis, field: 3) {
                for wordBytes in bytesFields(token, field: 1) {
                    guard let s = String(data: wordBytes, encoding: .utf8) else {
                        throw SpeechServiceError.invalidUTF8
                    }
                    text.append(s)
                }
            }
        }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}

public enum SpeechServiceError: LocalizedError, Equatable, Sendable {
    case httpStatus(Int, String)
    case missingSessionID
    case unexpectedSessionReply
    case badFrame(String)
    case serviceError(UInt64)
    case invalidUTF8
    case timedOut

    public var errorDescription: String? {
        switch self {
        case .httpStatus(let code, let body): return "HTTP \(code): \(body)"
        case .missingSessionID: return "No session ID in speech service reply"
        case .unexpectedSessionReply: return "Unexpected session reply from speech service"
        case .badFrame(let detail): return "Malformed WebChannel frame: \(detail)"
        case .serviceError(let code): return "Speech service error \(code)"
        case .invalidUTF8: return "Transcript isn't valid UTF-8"
        case .timedOut: return "Timed out waiting for transcript"
        }
    }
}

/// Splits a Google WebChannel response stream into `<length>\n<json>` frames.
public struct WebChannelFrames: Sendable {
    private var buffer = Data()

    public init() {}

    public mutating func push(_ data: Data) {
        buffer.append(data)
    }

    public mutating func next() throws -> Any? {
        guard let nlIdx = buffer.firstIndex(of: UInt8(ascii: "\n")) else { return nil }
        let lenData = buffer[buffer.startIndex..<nlIdx]
        guard let lenStr = String(data: lenData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              let len = Int(lenStr), len >= 0
        else {
            throw SpeechServiceError.badFrame("invalid length")
        }
        let bodyStart = buffer.index(after: nlIdx)
        let bodyEnd = buffer.index(bodyStart, offsetBy: len, limitedBy: buffer.endIndex)
        guard let bodyEnd else { return nil }
        let slice = Data(buffer[bodyStart..<bodyEnd])
        let json = try JSONSerialization.jsonObject(with: slice)
        buffer.removeSubrange(buffer.startIndex..<bodyEnd)
        return json
    }
}

/// Streaming session for Google's WebChannel speech recognizer.
public final class GoogleSpeechSession: @unchecked Sendable {
    private let continuation: AsyncStream<Data>.Continuation
    private let task: Task<String, Error>

    public init(session: URLSession = .shared) {
        var cont: AsyncStream<Data>.Continuation!
        let audioStream = AsyncStream<Data> { c in
            cont = c
        }
        self.continuation = cont
        self.task = Task {
            try await Self.runStream(session: session, audio: audioStream)
        }
    }

    public func sendAudio(_ pcmChunk: Data) {
        guard !pcmChunk.isEmpty else { return }
        continuation.yield(pcmChunk)
    }

    public func finishAudio() {
        continuation.finish()
    }

    public func finish() async throws -> String {
        continuation.finish()
        return try await task.value
    }

    public func cancel() {
        continuation.finish()
        task.cancel()
    }

    /// Replays a finished 16 kHz mono s16le recording (used for Retry).
    public static func replay(samples: [Int16], session: URLSession = .shared) -> GoogleSpeechSession {
        let s = GoogleSpeechSession(session: session)
        let maxSamples = GoogleSpeechProtocol.maxUploadBytes / 2
        var offset = 0
        while offset < samples.count {
            let end = min(offset + maxSamples, samples.count)
            s.sendAudio(AudioUtils.toLittleEndianBytes(Array(samples[offset..<end])))
            offset = end
        }
        s.finishAudio()
        return s
    }

    // MARK: - WebChannel Implementation

    private final class ChannelState: @unchecked Sendable {
        let session: URLSession
        let gsessionid: String
        let sid: String
        private let lock = NSLock()
        private var _rid: UInt64 = 10_001
        private var _aid: UInt64 = 0

        init(session: URLSession, gsessionid: String, sid: String) {
            self.session = session
            self.gsessionid = gsessionid
            self.sid = sid
        }

        func nextRID() -> UInt64 {
            lock.lock(); defer { lock.unlock() }
            let current = _rid
            _rid += 1
            return current
        }

        var aid: UInt64 {
            get { lock.lock(); defer { lock.unlock() }; return _aid }
            set { lock.lock(); defer { lock.unlock() }; _aid = newValue }
        }
    }

    private static func makeURL(query: [(String, String)]) -> URL {
        var comps = URLComponents(url: GoogleSpeechProtocol.endpoint, resolvingAgainstBaseURL: false)!
        comps.queryItems = query.map { URLQueryItem(name: $0.0, value: $0.1) }
        return comps.url!
    }

    private static func formEncode(_ pairs: [(String, String)]) -> Data {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._*")
        let encoded = pairs.map { k, v in
            let ek = k.addingPercentEncoding(withAllowedCharacters: allowed) ?? k
            let ev = v.addingPercentEncoding(withAllowedCharacters: allowed) ?? v
            return "\(ek)=\(ev)"
        }.joined(separator: "&")
        return Data(encoded.utf8)
    }

    private static func applyCommonHeaders(_ req: inout URLRequest) {
        req.setValue(GoogleSpeechProtocol.origin, forHTTPHeaderField: "Origin")
        req.setValue(GoogleSpeechProtocol.referer, forHTTPHeaderField: "Referer")
        req.setValue("fishpr-mac/0.1.0", forHTTPHeaderField: "User-Agent")
    }

    private static func checkHTTP(_ response: URLResponse, data: Data = Data()) throws -> HTTPURLResponse {
        guard let http = response as? HTTPURLResponse else {
            throw SpeechServiceError.httpStatus(0, "Invalid response")
        }
        guard (200..<300).contains(http.statusCode) else {
            let preview = String(data: data.prefix(200), encoding: .utf8) ?? ""
            throw SpeechServiceError.httpStatus(http.statusCode, preview)
        }
        return http
    }

    private static func runStream(session: URLSession, audio: AsyncStream<Data>) async throws -> String {
        // 1. Open WebChannel session
        var openReq = URLRequest(url: makeURL(query: [
            ("VER", "8"), ("RID", "10000"), ("CVER", "22"),
            ("X-HTTP-Session-Id", "gsessionid"), ("t", "1")
        ]))
        openReq.httpMethod = "POST"
        openReq.timeoutInterval = 20
        applyCommonHeaders(&openReq)
        openReq.setValue(GoogleSpeechProtocol.apiKey, forHTTPHeaderField: "x-goog-api-key")
        openReq.setValue("application/x-protobuf", forHTTPHeaderField: "x-webchannel-content-type")
        openReq.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        openReq.httpBody = formEncode([("count", "0")])

        let (openData, openResp) = try await session.data(for: openReq)
        let http = try checkHTTP(openResp, data: openData)
        guard let gsessionid = http.value(forHTTPHeaderField: "x-http-session-id") else {
            throw SpeechServiceError.missingSessionID
        }
        var openFrames = WebChannelFrames()
        openFrames.push(openData)
        guard let opened = try openFrames.next() as? [Any],
              let first = opened.first as? [Any],
              first.count >= 2,
              let payload = first[1] as? [Any],
              payload.count >= 2,
              let sid = payload[1] as? String
        else {
            throw SpeechServiceError.unexpectedSessionReply
        }

        let channel = ChannelState(session: session, gsessionid: gsessionid, sid: sid)

        // 2. Run back-channel receiver and audio uploader concurrently.
        return try await withThrowingTaskGroup(of: String?.self) { group in
            let recvTask = Task<String, Error> {
                try await receiveReplies(channel: channel)
            }
            let sendTask = Task<Void, Error> {
                try await uploadAudio(channel: channel, audio: audio)
            }

            defer {
                recvTask.cancel()
                sendTask.cancel()
            }

            group.addTask {
                try await sendTask.value
                return nil
            }
            group.addTask {
                try await recvTask.value
            }

            while let result = try await group.next() {
                if let transcript = result {
                    // Back-channel finished early (e.g. session closed by server)
                    group.cancelAll()
                    return transcript
                } else {
                    // Upload finished; now wait for receiver with a 30s timeout.
                    let transcript = try await withTimeout(seconds: 30) {
                        try await recvTask.value
                    }
                    group.cancelAll()
                    return transcript
                }
            }
            return ""
        }
    }

    private static func uploadAudio(channel: ChannelState, audio: AsyncStream<Data>) async throws {
        var ofs = 0
        var messages: [Data] = [GoogleSpeechProtocol.configMessage()]

        // Buffer incoming chunks on a dedicated collector so we batch whatever arrived during the last POST.
        let buffer = AudioChunkQueue()
        let feeder = Task {
            for await chunk in audio {
                buffer.push(chunk)
            }
            buffer.finish()
        }
        defer { feeder.cancel() }

        var ended = false
        while !ended {
            try Task.checkCancellation()
            var pcm = Data()
            if messages.isEmpty {
                if let first = await buffer.popWaiting() {
                    pcm.append(first)
                } else {
                    ended = true
                }
            }
            while pcm.count < GoogleSpeechProtocol.maxUploadBytes {
                switch buffer.tryPop() {
                case .chunk(let c): pcm.append(c)
                case .empty: break
                case .finished:
                    ended = true
                }
                if ended || buffer.isEmpty { break }
            }
            if !pcm.isEmpty {
                messages.append(GoogleSpeechProtocol.field(293_101, GoogleSpeechProtocol.field(1, pcm)))
            }
            if ended {
                messages.append(GoogleSpeechProtocol.endOfAudio)
            }
            try await post(channel: channel, ofs: ofs, messages: messages)
            ofs += messages.count
            messages.removeAll(keepingCapacity: true)
        }
    }

    private static func post(channel: ChannelState, ofs: Int, messages: [Data]) async throws {
        var form: [(String, String)] = [
            ("count", String(messages.count)),
            ("ofs", String(ofs))
        ]
        for (i, msg) in messages.enumerated() {
            form.append(("req\(i)___data__", msg.base64EncodedString()))
        }
        let rid = String(channel.nextRID())
        let aid = String(channel.aid)
        var req = URLRequest(url: makeURL(query: [
            ("VER", "8"), ("gsessionid", channel.gsessionid), ("SID", channel.sid),
            ("RID", rid), ("AID", aid), ("t", "1")
        ]))
        req.httpMethod = "POST"
        req.timeoutInterval = 20
        applyCommonHeaders(&req)
        req.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        req.httpBody = formEncode(form)

        let (data, resp) = try await channel.session.data(for: req)
        _ = try checkHTTP(resp, data: data)
    }

    private static func receiveReplies(channel: ChannelState) async throws -> String {
        var segments: [String] = []
        while true {
            try Task.checkCancellation()
            let aid = String(channel.aid)
            var req = URLRequest(url: makeURL(query: [
                ("gsessionid", channel.gsessionid), ("VER", "8"), ("RID", "rpc"),
                ("SID", channel.sid), ("AID", aid), ("CI", "0"), ("TYPE", "xmlhttp"), ("t", "1")
            ]))
            req.httpMethod = "GET"
            req.timeoutInterval = 90
            applyCommonHeaders(&req)

            let (bytes, resp) = try await channel.session.bytes(for: req)
            _ = try checkHTTP(resp)

            var frames = WebChannelFrames()
            var chunk = Data()
            chunk.reserveCapacity(4096)

            for try await byte in bytes {
                chunk.append(byte)
                if byte == UInt8(ascii: "\n") || byte == UInt8(ascii: "]") || chunk.count >= 1024 {
                    frames.push(chunk)
                    chunk.removeAll(keepingCapacity: true)
                    while let frameObj = try frames.next() {
                        if let list = frameObj as? [Any] {
                            for entryObj in list {
                                guard let entry = entryObj as? [Any], entry.count >= 2 else { continue }
                                if let idNum = entry[0] as? UInt64 {
                                    channel.aid = idNum
                                } else if let idInt = entry[0] as? Int, idInt >= 0 {
                                    channel.aid = UInt64(idInt)
                                }
                                guard let inner = entry[1] as? [Any], let first = inner.first as? String else { continue }
                                if first == "close" {
                                    return segments.joined(separator: " ")
                                } else if first == "noop" {
                                    continue
                                } else if let decoded = Data(base64Encoded: first),
                                          let piece = try GoogleSpeechProtocol.parseReply(decoded) {
                                    segments.append(piece)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

private enum PopResult {
    case chunk(Data)
    case empty
    case finished
}

private final class AudioChunkQueue: @unchecked Sendable {
    private let lock = NSLock()
    private var chunks: [Data] = []
    private var isFinished = false
    private var waiter: CheckedContinuation<Data?, Never>?

    var isEmpty: Bool {
        lock.lock(); defer { lock.unlock() }
        return chunks.isEmpty
    }

    func push(_ data: Data) {
        lock.lock()
        if let w = waiter {
            waiter = nil
            lock.unlock()
            w.resume(returning: data)
            return
        }
        chunks.append(data)
        lock.unlock()
    }

    func finish() {
        lock.lock()
        isFinished = true
        if let w = waiter {
            waiter = nil
            lock.unlock()
            w.resume(returning: nil)
            return
        }
        lock.unlock()
    }

    func tryPop() -> PopResult {
        lock.lock(); defer { lock.unlock() }
        if !chunks.isEmpty {
            return .chunk(chunks.removeFirst())
        }
        return isFinished ? .finished : .empty
    }

    func popWaiting() async -> Data? {
        await withCheckedContinuation { cont in
            lock.lock()
            if !chunks.isEmpty {
                let first = chunks.removeFirst()
                lock.unlock()
                cont.resume(returning: first)
            } else if isFinished {
                lock.unlock()
                cont.resume(returning: nil)
            } else {
                waiter = cont
                lock.unlock()
            }
        }
    }
}

private func withTimeout<T: Sendable>(seconds: Double, operation: @escaping @Sendable () async throws -> T) async throws -> T {
    try await withThrowingTaskGroup(of: T.self) { group in
        group.addTask { try await operation() }
        group.addTask {
            try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            throw SpeechServiceError.timedOut
        }
        guard let result = try await group.next() else {
            throw SpeechServiceError.timedOut
        }
        group.cancelAll()
        return result
    }
}
