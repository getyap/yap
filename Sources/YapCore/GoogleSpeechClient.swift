import Foundation

/// Pure Swift streaming client for Google's WebChannel speech service — the exact same backend
/// Streams 16 kHz mono PCM up while you speak so the transcript
/// arrives ~0.5–1.0s after release regardless of clip length.
public enum GoogleSpeechProtocol {
    public static let endpoint = URL(string: "https://speechs3proto2-pa.googleapis.com/s3web/prod/streaming/channel")!
    public static let apiKey = "AIzaSyD6n9asBjvx1yBHfhFhfw_kpS9Faq0BZHM"
    public static let origin = "https://gemini.google.com"
    public static let referer = "https://gemini.google.com/"
    public static let language = Data("en-US".utf8)
    public static let replyField: UInt64 = 1_253_625
    public static let endOfAudio = Data([0x18, 0x01])
    public static let targetUploadBytes = 16_000 // 0.5s of 16kHz s16le (coalesces mic callbacks without delaying release)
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

    /// Session configuration protobuf.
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

    /// `application/x-www-form-urlencoded` body. Audio uploads are ~21 KB of base64 per half second,
    /// so this writes into one preallocated buffer instead of appending to `Data` byte by byte.
    public static func formEncode(_ pairs: [(String, Data)]) -> Data {
        let hexDigits: StaticString = "0123456789ABCDEF"
        let capacity = pairs.reduce(0) { $0 + ($1.0.utf8.count + $1.1.count) * 3 + 2 }
        let body = [UInt8](unsafeUninitializedCapacity: capacity) { out, count in
            func append(_ b: UInt8) {
                out[count] = b
                count += 1
            }
            func appendEncoded(_ b: UInt8) {
                switch b {
                case 0x30...0x39, 0x41...0x5A, 0x61...0x7A, 0x2D, 0x2E, 0x5F, 0x2A: // 0-9 A-Z a-z - . _ *
                    append(b)
                default:
                    append(0x25) // %
                    append(hexDigits.utf8Start[Int(b >> 4)])
                    append(hexDigits.utf8Start[Int(b & 0x0F)])
                }
            }
            for (index, (key, value)) in pairs.enumerated() {
                if index > 0 { append(0x26) } // &
                for b in key.utf8 { appendEncoded(b) }
                append(0x3D) // =
                value.withUnsafeBytes { for b in $0 { appendEncoded(b) } }
            }
        }
        return Data(body)
    }

    public enum ProtoValue {
        case int(UInt64)
        case bytes(Data)
        case fixed
    }

    public static func parseFields(_ data: Data) -> [(UInt64, ProtoValue)] {
        var result: [(UInt64, ProtoValue)] = []
        data.withUnsafeBytes { raw in
            let count = raw.count
            var idx = 0

            @inline(__always)
            func readVarint() -> UInt64? {
                var n: UInt64 = 0
                var shift: UInt64 = 0
                while shift < 64 && idx < count {
                    let b = raw[idx]
                    idx += 1
                    n |= UInt64(b & 0x7F) << shift
                    if b < 0x80 { return n }
                    shift += 7
                }
                return nil
            }

            while idx < count {
                guard let key = readVarint() else { break }
                let wireType = key & 7
                let number = key >> 3
                switch wireType {
                case 0:
                    guard let v = readVarint() else { return }
                    result.append((number, .int(v)))
                case 1:
                    guard idx + 8 <= count else { return }
                    idx += 8
                    result.append((number, .fixed))
                case 2:
                    guard let len = readVarint(), let n = Int(exactly: len), idx + n <= count else {
                        return
                    }
                    let slice = Data(bytes: raw.baseAddress!.advanced(by: idx), count: n)
                    idx += n
                    result.append((number, .bytes(slice)))
                case 5:
                    guard idx + 4 <= count else { return }
                    idx += 4
                    result.append((number, .fixed))
                default:
                    return
                }
            }
        }
        return result
    }

    /// Extracts transcript text from one protobuf reply message in a single parse pass.
    /// Throws on service error.
    public static func parseReply(_ msg: Data) throws -> String? {
        var status: UInt64?
        var errorCode: UInt64 = 0
        var wrapped: Data?

        for (n, v) in parseFields(msg) {
            if n == 1, case let .int(i) = v, status == nil {
                status = i
            } else if n == 2, case let .int(i) = v {
                errorCode = i
            } else if n == replyField, case let .bytes(b) = v, wrapped == nil {
                wrapped = b
            }
        }
        if status == 2 {
            throw SpeechServiceError.serviceError(errorCode)
        }
        guard let wrapped else { return nil }

        var result: Data?
        for (n, v) in parseFields(wrapped) where n == 1 {
            if case let .bytes(b) = v {
                result = b
                break
            }
        }
        guard let result else { return nil }

        var text = ""
        for (n, v) in parseFields(result) where n == 3 {
            guard case let .bytes(hypothesis) = v else { continue }
            for (hn, hv) in parseFields(hypothesis) where hn == 3 {
                guard case let .bytes(token) = hv else { continue }
                for (tn, tv) in parseFields(token) where tn == 1 {
                    guard case let .bytes(wordBytes) = tv else { continue }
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
    private var readOffset = 0

    public init() {}

    public mutating func push(_ data: Data) {
        guard !data.isEmpty else { return }
        if readOffset > 0 && readOffset == buffer.count {
            buffer.removeAll(keepingCapacity: true)
            readOffset = 0
        }
        buffer.append(data)
    }

    public mutating func next() throws -> Any? {
        let start = buffer.startIndex + readOffset
        guard start < buffer.endIndex,
              let nlIdx = buffer[start..<buffer.endIndex].firstIndex(of: UInt8(ascii: "\n"))
        else { return nil }

        let lenData = buffer[start..<nlIdx]
        guard let lenStr = String(data: lenData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              let len = Int(lenStr), len >= 0
        else {
            throw SpeechServiceError.badFrame("invalid length")
        }
        let bodyStart = buffer.index(after: nlIdx)
        guard let bodyEnd = buffer.index(bodyStart, offsetBy: len, limitedBy: buffer.endIndex) else {
            return nil
        }
        let slice = buffer.subdata(in: bodyStart..<bodyEnd)
        let json = try JSONSerialization.jsonObject(with: slice)
        readOffset = bodyEnd - buffer.startIndex
        if readOffset == buffer.count {
            buffer.removeAll(keepingCapacity: true)
            readOffset = 0
        } else if readOffset >= 4096 && readOffset * 2 >= buffer.count {
            buffer.removeFirst(readOffset)
            readOffset = 0
        }
        return json
    }
}

/// Streaming session for Google's WebChannel speech recognizer.
public final class GoogleSpeechSession: @unchecked Sendable {
    /// Dedicated ephemeral `URLSession` shared across dictations:
    /// - `urlCache = nil` prevents CFNetwork from retaining thousands of streaming POST responses in RAM.
    /// - `httpCookieStorage = nil` / `urlCredentialStorage = nil` avoids disk writes to `HTTPStorages`.
    /// - Reusing one session preserves HTTP/2 and HTTP/3 (QUIC) connection pooling between dictations.
    public static let defaultSession: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.waitsForConnectivity = false
        return URLSession(configuration: config)
    }()

    private let continuation: AsyncStream<Data>.Continuation
    private let task: Task<String, Error>

    public init(session: URLSession = GoogleSpeechSession.defaultSession) {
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
    public static func replay(samples: [Int16], session: URLSession = GoogleSpeechSession.defaultSession) -> GoogleSpeechSession {
        let s = GoogleSpeechSession(session: session)
        let maxSamples = GoogleSpeechProtocol.maxUploadBytes / 2
        samples.withUnsafeBufferPointer { all in
            for offset in stride(from: 0, to: all.count, by: maxSamples) {
                let end = min(offset + maxSamples, all.count)
                s.sendAudio(AudioUtils.toLittleEndianBytes(UnsafeBufferPointer(rebasing: all[offset..<end])))
            }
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

    /// `YAP_SPEECH_ENDPOINT` when set (the test suites' mock server), else Google's service.
    private static let endpoint = TestSeams.resolveURL(
        TestSeams.value("YAP_SPEECH_ENDPOINT"),
        default: GoogleSpeechProtocol.endpoint
    )

    private static func makeURL(query: [(String, String)]) -> URL {
        var comps = URLComponents(url: endpoint, resolvingAgainstBaseURL: false)!
        comps.queryItems = query.map { URLQueryItem(name: $0.0, value: $0.1) }
        return comps.url!
    }

    private static func applyCommonHeaders(_ req: inout URLRequest) {
        req.cachePolicy = .reloadIgnoringLocalCacheData
        req.setValue(GoogleSpeechProtocol.origin, forHTTPHeaderField: "Origin")
        req.setValue(GoogleSpeechProtocol.referer, forHTTPHeaderField: "Referer")
        req.setValue("yap/0.8.0", forHTTPHeaderField: "User-Agent")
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
        openReq.httpBody = GoogleSpeechProtocol.formEncode([("count", Data("0".utf8))])

        let (openData, openResp) = try await session.data(for: openReq, delegate: NoCacheTaskDelegate.shared)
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

        // Buffer incoming chunks on a dedicated collector so we coalesce small mic callbacks
        // into ~0.5s uploads while still flushing immediately when recording stops.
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
            let pcm: Data
            if messages.isEmpty {
                let batch = try await buffer.popBatch(
                    targetBytes: GoogleSpeechProtocol.targetUploadBytes,
                    maxBytes: GoogleSpeechProtocol.maxUploadBytes
                )
                pcm = batch.data
                ended = batch.finished
            } else {
                let batch = buffer.drainImmediate(maxBytes: GoogleSpeechProtocol.maxUploadBytes)
                pcm = batch.data
                ended = batch.finished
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
        var form: [(String, Data)] = [
            ("count", Data(String(messages.count).utf8)),
            ("ofs", Data(String(ofs).utf8))
        ]
        form.reserveCapacity(messages.count + 2)
        for (i, msg) in messages.enumerated() {
            form.append(("req\(i)___data__", msg.base64EncodedData()))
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
        req.httpBody = GoogleSpeechProtocol.formEncode(form)

        let (data, resp) = try await channel.session.data(for: req, delegate: NoCacheTaskDelegate.shared)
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

            let (resp, chunks, task) = try await openChunkStream(session: channel.session, request: req)
            defer { task.cancel() }
            _ = try checkHTTP(resp)

            var frames = WebChannelFrames()
            for try await chunk in chunks {
                frames.push(chunk)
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

    private static func openChunkStream(
        session: URLSession,
        request: URLRequest
    ) async throws -> (URLResponse, AsyncThrowingStream<Data, Error>, URLSessionDataTask) {
        let delegate = ChunkStreamDelegate()
        let task = session.dataTask(with: request)
        task.delegate = delegate

        let stream = AsyncThrowingStream<Data, Error> { continuation in
            delegate.setStreamContinuation(continuation)
            continuation.onTermination = { @Sendable [weak task] _ in
                task?.cancel()
            }
        }

        let response = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<URLResponse, Error>) in
                delegate.setResponseContinuation(cont)
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
        return (response, stream, task)
    }
}

/// Belt-and-suspenders delegate ensuring streaming requests are never stored in any `URLCache`,
/// even if a caller passes a custom `URLSession` with caching enabled.
private final class NoCacheTaskDelegate: NSObject, URLSessionDataDelegate, Sendable {
    static let shared = NoCacheTaskDelegate()

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        willCacheResponse proposedResponse: CachedURLResponse,
        completionHandler: @escaping (CachedURLResponse?) -> Void
    ) {
        completionHandler(nil)
    }
}

/// Streams raw network `Data` chunks from a `URLSessionDataTask` without per-byte `AsyncBytes` overhead
/// and suppresses response caching.
private final class ChunkStreamDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var responseCont: CheckedContinuation<URLResponse, Error>?
    private var streamCont: AsyncThrowingStream<Data, Error>.Continuation?
    private var pendingChunks: [Data] = []
    private var completionError: Error?
    private var isCompleted = false

    func setResponseContinuation(_ cont: CheckedContinuation<URLResponse, Error>) {
        lock.lock()
        if isCompleted {
            let err = completionError ?? URLError(.cancelled)
            lock.unlock()
            cont.resume(throwing: err)
            return
        }
        responseCont = cont
        lock.unlock()
    }

    func setStreamContinuation(_ cont: AsyncThrowingStream<Data, Error>.Continuation) {
        lock.lock()
        streamCont = cont
        let buffered = pendingChunks
        pendingChunks.removeAll(keepingCapacity: false)
        let done = isCompleted
        let err = completionError
        lock.unlock()

        for chunk in buffered {
            cont.yield(chunk)
        }
        if done {
            cont.finish(throwing: err)
        }
    }

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        lock.lock()
        let cont = responseCont
        responseCont = nil
        lock.unlock()
        cont?.resume(returning: response)
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        lock.lock()
        if let cont = streamCont {
            lock.unlock()
            cont.yield(data)
        } else {
            pendingChunks.append(data)
            lock.unlock()
        }
    }

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        willCacheResponse proposedResponse: CachedURLResponse,
        completionHandler: @escaping (CachedURLResponse?) -> Void
    ) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        lock.lock()
        isCompleted = true
        completionError = error
        let rCont = responseCont
        responseCont = nil
        let sCont = streamCont
        streamCont = nil
        lock.unlock()

        rCont?.resume(throwing: error ?? URLError(.cancelled))
        sCont?.finish(throwing: error)
    }
}

private final class AudioChunkQueue: @unchecked Sendable {
    private let lock = NSLock()
    private var chunks: [Data] = []
    private var head = 0
    private var bufferedBytes = 0
    private var isFinished = false
    private var isCancelled = false
    private var waiter: (minBytes: Int, maxBytes: Int, cont: CheckedContinuation<(data: Data, finished: Bool), Error>)?

    func push(_ data: Data) {
        guard !data.isEmpty else { return }
        lock.lock()
        chunks.append(data)
        bufferedBytes += data.count
        if let w = waiter, bufferedBytes >= w.minBytes {
            waiter = nil
            let batch = drainLocked(maxBytes: w.maxBytes)
            lock.unlock()
            w.cont.resume(returning: batch)
            return
        }
        lock.unlock()
    }

    func finish() {
        lock.lock()
        isFinished = true
        if let w = waiter {
            waiter = nil
            let batch = drainLocked(maxBytes: w.maxBytes)
            lock.unlock()
            w.cont.resume(returning: batch)
            return
        }
        lock.unlock()
    }

    func cancelWaiter() {
        lock.lock()
        isCancelled = true
        let w = waiter
        waiter = nil
        lock.unlock()
        w?.cont.resume(throwing: CancellationError())
    }

    func drainImmediate(maxBytes: Int) -> (data: Data, finished: Bool) {
        lock.lock()
        defer { lock.unlock() }
        return drainLocked(maxBytes: maxBytes)
    }

    func popBatch(targetBytes: Int, maxBytes: Int) async throws -> (data: Data, finished: Bool) {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                lock.lock()
                if isCancelled || Task.isCancelled {
                    lock.unlock()
                    cont.resume(throwing: CancellationError())
                } else if bufferedBytes >= targetBytes || isFinished {
                    let batch = drainLocked(maxBytes: maxBytes)
                    lock.unlock()
                    cont.resume(returning: batch)
                } else {
                    waiter = (targetBytes, maxBytes, cont)
                    lock.unlock()
                }
            }
        } onCancel: {
            cancelWaiter()
        }
    }

    private func drainLocked(maxBytes: Int) -> (data: Data, finished: Bool) {
        guard head < chunks.count else {
            return (Data(), isFinished)
        }
        let targetCap = min(bufferedBytes, maxBytes)
        var out = Data(capacity: targetCap)
        while head < chunks.count {
            let chunk = chunks[head]
            if !out.isEmpty && out.count + chunk.count > maxBytes {
                break
            }
            out.append(chunk)
            bufferedBytes -= chunk.count
            head += 1
        }
        if head == chunks.count {
            chunks.removeAll(keepingCapacity: true)
            head = 0
        } else if head >= 64 {
            chunks.removeFirst(head)
            head = 0
        }
        let done = isFinished && head == chunks.count
        return (out, done)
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
