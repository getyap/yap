use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use tokio::sync::mpsc::{self, error::TryRecvError, UnboundedReceiver, UnboundedSender};
use tokio::task::{AbortHandle, JoinHandle};
use url::Url;

use crate::audio_utils::to_little_endian_bytes;

/// Pure Rust streaming client protocol for Google's WebChannel speech service.
pub struct GoogleSpeechProtocol;

impl GoogleSpeechProtocol {
    pub const ENDPOINT: &'static str =
        "https://speechs3proto2-pa.googleapis.com/s3web/prod/streaming/channel";
    pub const API_KEY: &'static str = "AIzaSyD6n9asBjvx1yBHfhFhfw_kpS9Faq0BZHM";
    pub const ORIGIN: &'static str = "https://gemini.google.com";
    pub const REFERER: &'static str = "https://gemini.google.com/";
    pub const LANGUAGE: &'static [u8] = b"en-US";
    pub const REPLY_FIELD: u64 = 1_253_625;
    pub const END_OF_AUDIO: &'static [u8] = &[0x18, 0x01];
    /// 0.5 seconds of 16 kHz mono s16le PCM — coalesces tiny mic callbacks without delaying release.
    pub const TARGET_UPLOAD_BYTES: usize = 16_000;
    /// 5 seconds of 16 kHz mono s16le PCM.
    pub const MAX_UPLOAD_BYTES: usize = 160_000;

    /// Where sessions connect: [`Self::ENDPOINT`], unless `YAP_SPEECH_ENDPOINT` names a test server
    /// such as `testing/cloud_mock/server.py`.
    pub fn endpoint() -> String {
        Self::endpoint_or_default(std::env::var("YAP_SPEECH_ENDPOINT").ok())
    }

    fn endpoint_or_default(configured: Option<String>) -> String {
        configured
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| Self::ENDPOINT.to_string())
    }

    /// Length-delimited protobuf field.
    pub fn field(number: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(payload.len() + 10);
        Self::put_varint(&mut out, (number << 3) | 2);
        Self::put_varint(&mut out, payload.len() as u64);
        out.extend_from_slice(payload);
        out
    }

    pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
        while value >= 0x80 {
            out.push(((value & 0x7F) | 0x80) as u8);
            value >>= 7;
        }
        out.push(value as u8);
    }

    /// Session configuration protobuf using default `en-US` language.
    pub fn config_message() -> Vec<u8> {
        Self::config_message_with_language(Self::LANGUAGE)
    }

    /// Session configuration protobuf for the specified BCP-47 language tag bytes.
    pub fn config_message_with_language(language: &[u8]) -> Vec<u8> {
        let sample_rate_le = (16_000.0_f32).to_bits().to_le_bytes();
        let mut audio = Vec::with_capacity(9);
        audio.push(0x15);
        audio.extend_from_slice(&sample_rate_le);
        audio.extend_from_slice(&[0x18, 0x00, 0x20, 0x01]);

        let mut f294000 = Vec::new();
        f294000.extend_from_slice(&Self::field(2, b"bard-web-frontend"));
        f294000.extend_from_slice(&Self::field(8, b"Web"));

        let mut f294500 = Vec::new();
        f294500.extend_from_slice(&Self::field(1, &Self::field(10, language)));
        f294500.extend_from_slice(&[0x28, 0x01, 0xc0, 0x02, 0x01, 0xa0, 0x03, 0x01]);

        let mut out = Vec::new();
        out.extend_from_slice(&Self::field(1, b"beyond-a2a-recognizer"));
        out.extend_from_slice(&[0x10, 0x00]);
        out.extend_from_slice(&Self::field(
            293_000,
            &Self::field(2, &Self::field(1, language)),
        ));
        out.extend_from_slice(&Self::field(293_100, &audio));
        out.extend_from_slice(&Self::field(294_000, &f294000));
        out.extend_from_slice(&Self::field(294_500, &f294500));
        out
    }

    pub fn parse_fields(data: &[u8]) -> Vec<(u64, ProtoValue)> {
        let mut idx = 0usize;
        let mut result = Vec::new();

        fn read_varint(bytes: &[u8], idx: &mut usize) -> Option<u64> {
            let mut n: u64 = 0;
            let mut shift: u32 = 0;
            while shift < 64 && *idx < bytes.len() {
                let b = bytes[*idx];
                *idx += 1;
                n |= u64::from(b & 0x7F) << shift;
                if b < 0x80 {
                    return Some(n);
                }
                shift += 7;
            }
            None
        }

        while idx < data.len() {
            let Some(key) = read_varint(data, &mut idx) else {
                break;
            };
            let wire_type = key & 7;
            let number = key >> 3;
            match wire_type {
                0 => {
                    let Some(v) = read_varint(data, &mut idx) else {
                        return result;
                    };
                    result.push((number, ProtoValue::Int(v)));
                }
                1 => {
                    if idx + 8 > data.len() {
                        return result;
                    }
                    idx += 8;
                    result.push((number, ProtoValue::Fixed));
                }
                2 => {
                    let Some(len) = read_varint(data, &mut idx) else {
                        return result;
                    };
                    let Ok(n) = usize::try_from(len) else {
                        return result;
                    };
                    if idx.checked_add(n).map_or(true, |end| end > data.len()) {
                        return result;
                    }
                    result.push((number, ProtoValue::Bytes(data[idx..idx + n].to_vec())));
                    idx += n;
                }
                5 => {
                    if idx + 4 > data.len() {
                        return result;
                    }
                    idx += 4;
                    result.push((number, ProtoValue::Fixed));
                }
                _ => return result,
            }
        }
        result
    }

    fn first_int(msg: &[u8], number: u64) -> Option<u64> {
        for (n, v) in Self::parse_fields(msg) {
            if n == number {
                if let ProtoValue::Int(i) = v {
                    return Some(i);
                }
            }
        }
        None
    }

    fn bytes_fields(msg: &[u8], number: u64) -> Vec<Vec<u8>> {
        Self::parse_fields(msg)
            .into_iter()
            .filter_map(|(n, v)| {
                if n == number {
                    if let ProtoValue::Bytes(b) = v {
                        return Some(b);
                    }
                }
                None
            })
            .collect()
    }

    /// Extracts transcript text from one protobuf reply message. Returns an error on service error.
    pub fn parse_reply(msg: &[u8]) -> Result<Option<String>, SpeechServiceError> {
        if Self::first_int(msg, 1) == Some(2) {
            let code = Self::first_int(msg, 2).unwrap_or(0);
            return Err(SpeechServiceError::ServiceError(code));
        }

        let Some(wrapped) = Self::bytes_fields(msg, Self::REPLY_FIELD).into_iter().next() else {
            return Ok(None);
        };
        let Some(result) = Self::bytes_fields(&wrapped, 1).into_iter().next() else {
            return Ok(None);
        };

        let mut text = String::new();
        for hypothesis in Self::bytes_fields(&result, 3) {
            for token in Self::bytes_fields(&hypothesis, 3) {
                for word_bytes in Self::bytes_fields(&token, 1) {
                    let s = std::str::from_utf8(&word_bytes)
                        .map_err(|_| SpeechServiceError::InvalidUtf8)?;
                    text.push_str(s);
                }
            }
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoValue {
    Int(u64),
    Bytes(Vec<u8>),
    Fixed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpeechServiceError {
    #[error("HTTP {0}: {1}")]
    HttpStatus(u16, String),
    #[error("No session ID in speech service reply")]
    MissingSessionId,
    #[error("Unexpected session reply from speech service")]
    UnexpectedSessionReply,
    #[error("Malformed WebChannel frame: {0}")]
    BadFrame(String),
    #[error("Speech service error {0}")]
    ServiceError(u64),
    #[error("Transcript isn't valid UTF-8")]
    InvalidUtf8,
    #[error("Timed out waiting for transcript")]
    TimedOut,
    #[error("Network error: {0}")]
    Transport(String),
    #[error("Session cancelled")]
    Cancelled,
}

/// Splits a Google WebChannel response stream into `<length>\n<json>` frames.
#[derive(Debug, Default)]
pub struct WebChannelFrames {
    buffer: Vec<u8>,
    /// Start of the first unread frame in `buffer`.
    read_offset: usize,
}

impl WebChannelFrames {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, data: &[u8]) {
        self.buffer.extend_from_slice(data);
    }

    pub fn next(&mut self) -> Result<Option<serde_json::Value>, SpeechServiceError> {
        let unread = &self.buffer[self.read_offset..];
        let Some(nl_idx) = unread.iter().position(|&b| b == b'\n') else {
            return Ok(None);
        };
        let len_str = std::str::from_utf8(&unread[..nl_idx])
            .map_err(|_| SpeechServiceError::BadFrame("invalid length".to_string()))?
            .trim();
        let len: usize = len_str
            .parse()
            .map_err(|_| SpeechServiceError::BadFrame("invalid length".to_string()))?;

        let body_start = nl_idx + 1;
        let body_end = body_start
            .checked_add(len)
            .ok_or_else(|| SpeechServiceError::BadFrame("length overflow".to_string()))?;
        if body_end > unread.len() {
            return Ok(None);
        }

        let json: serde_json::Value = serde_json::from_slice(&unread[body_start..body_end])
            .map_err(|e| SpeechServiceError::BadFrame(e.to_string()))?;
        self.consume(body_end);
        Ok(Some(json))
    }

    /// Advances past `count` read bytes, moving memory only once most of the buffer is stale.
    fn consume(&mut self, count: usize) {
        self.read_offset += count;
        if self.read_offset == self.buffer.len() {
            self.buffer.clear();
            self.read_offset = 0;
        } else if self.read_offset >= 4096 && self.read_offset * 2 >= self.buffer.len() {
            self.buffer.drain(..self.read_offset);
            self.read_offset = 0;
        }
    }
}

fn shared_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .pool_idle_timeout(Duration::from_secs(90))
                .pool_max_idle_per_host(2)
                .tcp_nodelay(true)
                .build()
                .expect("failed to build reqwest HTTP client")
        })
        .clone()
}

struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct ChannelState {
    client: reqwest::Client,
    gsessionid: String,
    sid: String,
    rid: AtomicU64,
    aid: AtomicU64,
}

impl ChannelState {
    fn new(client: reqwest::Client, gsessionid: String, sid: String) -> Self {
        Self {
            client,
            gsessionid,
            sid,
            rid: AtomicU64::new(10_001),
            aid: AtomicU64::new(0),
        }
    }

    fn next_rid(&self) -> u64 {
        self.rid.fetch_add(1, Ordering::Relaxed)
    }

    fn aid(&self) -> u64 {
        self.aid.load(Ordering::Relaxed)
    }

    fn set_aid(&self, value: u64) {
        self.aid.store(value, Ordering::Relaxed);
    }
}

/// Cloneable handle for pushing PCM audio chunks into a running `GoogleSpeechSession`
/// from a separate capture thread. Calling `finish_audio()` on the session immediately
/// closes the underlying channel even if senders are still alive.
#[derive(Clone)]
pub struct AudioSender {
    tx: Arc<Mutex<Option<UnboundedSender<Vec<u8>>>>>,
}

impl AudioSender {
    pub fn send(&self, pcm_chunk: Vec<u8>) {
        if pcm_chunk.is_empty() {
            return;
        }
        if let Ok(guard) = self.tx.lock() {
            if let Some(ref sender) = *guard {
                let _ = sender.send(pcm_chunk);
            }
        }
    }
}

/// Streaming session for Google's WebChannel speech recognizer.
pub struct GoogleSpeechSession {
    tx: Arc<Mutex<Option<UnboundedSender<Vec<u8>>>>>,
    join_handle: Mutex<Option<JoinHandle<Result<String, SpeechServiceError>>>>,
    abort_handle: AbortHandle,
}

impl Default for GoogleSpeechSession {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for GoogleSpeechSession {
    fn drop(&mut self) {
        self.finish_audio();
        self.abort_handle.abort();
    }
}

impl GoogleSpeechSession {
    /// Starts a new streaming speech recognition session on the active Tokio runtime.
    pub fn new() -> Self {
        Self::with_client(shared_http_client())
    }

    pub fn with_client(client: reqwest::Client) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let handle = tokio::spawn(async move { Self::run_stream(client, rx).await });
        let abort_handle = handle.abort_handle();
        Self {
            tx: Arc::new(Mutex::new(Some(tx))),
            join_handle: Mutex::new(Some(handle)),
            abort_handle,
        }
    }

    pub fn audio_sender(&self) -> AudioSender {
        AudioSender {
            tx: Arc::clone(&self.tx),
        }
    }

    pub fn send_audio(&self, pcm_chunk: Vec<u8>) {
        if pcm_chunk.is_empty() {
            return;
        }
        if let Ok(guard) = self.tx.lock() {
            if let Some(ref sender) = *guard {
                let _ = sender.send(pcm_chunk);
            }
        }
    }

    pub fn finish_audio(&self) {
        if let Ok(mut guard) = self.tx.lock() {
            *guard = None;
        }
    }

    pub async fn finish(self) -> Result<String, SpeechServiceError> {
        self.finish_audio();
        let handle = self
            .join_handle
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(handle) = handle else {
            return Err(SpeechServiceError::Cancelled);
        };
        let _guard = AbortOnDrop(handle.abort_handle());
        match handle.await {
            Ok(res) => res,
            Err(_) => Err(SpeechServiceError::Cancelled),
        }
    }

    pub fn cancel(&self) {
        self.finish_audio();
        self.abort_handle.abort();
    }

    /// Replays a finished 16 kHz mono s16le recording (used for Retry).
    pub fn replay(samples: &[i16]) -> Self {
        let session = Self::new();
        let max_samples = GoogleSpeechProtocol::MAX_UPLOAD_BYTES / 2;
        for chunk in samples.chunks(max_samples) {
            session.send_audio(to_little_endian_bytes(chunk));
        }
        session.finish_audio();
        session
    }

    fn make_url(query: &[(&str, &str)]) -> Result<Url, SpeechServiceError> {
        Url::parse_with_params(&GoogleSpeechProtocol::endpoint(), query)
            .map_err(|e| SpeechServiceError::Transport(e.to_string()))
    }

    fn common_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ORIGIN, HeaderValue::from_static(GoogleSpeechProtocol::ORIGIN));
        headers.insert(
            REFERER,
            HeaderValue::from_static(GoogleSpeechProtocol::REFERER),
        );
        headers.insert(USER_AGENT, HeaderValue::from_static("yap/0.4.0"));
        headers
    }

    /// `application/x-www-form-urlencoded` body. Copies runs of safe bytes whole, since the
    /// payload is almost entirely base64 audio.
    fn form_encode(pairs: &[(&str, &str)]) -> String {
        fn append(out: &mut String, text: &str) {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let mut run_start = 0;
            for (i, &byte) in text.as_bytes().iter().enumerate() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') {
                    continue;
                }
                // Runs hold only ASCII, so both ends are char boundaries unless the run is empty.
                if run_start < i {
                    out.push_str(&text[run_start..i]);
                }
                run_start = i + 1;
                if byte == b' ' {
                    out.push('+');
                } else {
                    out.push('%');
                    out.push(char::from(HEX[usize::from(byte >> 4)]));
                    out.push(char::from(HEX[usize::from(byte & 15)]));
                }
            }
            if run_start < text.len() {
                out.push_str(&text[run_start..]);
            }
        }

        // Base64 grows by about 6% on average once `+`, `/` and `=` are escaped.
        let raw: usize = pairs.iter().map(|(k, v)| k.len() + v.len() + 2).sum();
        let mut out = String::with_capacity(raw + raw / 8 + 16);
        for (i, &(key, value)) in pairs.iter().enumerate() {
            if i > 0 {
                out.push('&');
            }
            append(&mut out, key);
            out.push('=');
            append(&mut out, value);
        }
        out
    }

    async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response, SpeechServiceError> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let code = status.as_u16();
        let body = resp.bytes().await.unwrap_or_default();
        let preview_len = body.len().min(200);
        let preview = String::from_utf8_lossy(&body[..preview_len]).into_owned();
        Err(SpeechServiceError::HttpStatus(code, preview))
    }

    async fn run_stream(
        client: reqwest::Client,
        audio_rx: UnboundedReceiver<Vec<u8>>,
    ) -> Result<String, SpeechServiceError> {
        // 1. Open WebChannel session.
        let open_url = Self::make_url(&[
            ("VER", "8"),
            ("RID", "10000"),
            ("CVER", "22"),
            ("X-HTTP-Session-Id", "gsessionid"),
            ("t", "1"),
        ])?;
        let mut open_headers = Self::common_headers();
        open_headers.insert(
            "x-goog-api-key",
            HeaderValue::from_static(GoogleSpeechProtocol::API_KEY),
        );
        open_headers.insert(
            "x-webchannel-content-type",
            HeaderValue::from_static("application/x-protobuf"),
        );
        open_headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/x-www-form-urlencoded"),
        );

        let open_resp = client
            .post(open_url)
            .timeout(Duration::from_secs(20))
            .headers(open_headers)
            .body(Self::form_encode(&[("count", "0")]))
            .send()
            .await
            .map_err(|e| SpeechServiceError::Transport(e.to_string()))?;
        let open_resp = Self::check_status(open_resp).await?;

        let gsessionid = open_resp
            .headers()
            .get("x-http-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or(SpeechServiceError::MissingSessionId)?;

        let open_data = open_resp
            .bytes()
            .await
            .map_err(|e| SpeechServiceError::Transport(e.to_string()))?;

        let mut open_frames = WebChannelFrames::new();
        open_frames.push(&open_data);
        let opened = open_frames
            .next()?
            .ok_or(SpeechServiceError::UnexpectedSessionReply)?;
        let sid = opened
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|first| first.as_array())
            .and_then(|first| first.get(1))
            .and_then(|payload| payload.as_array())
            .and_then(|payload| payload.get(1))
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .ok_or(SpeechServiceError::UnexpectedSessionReply)?;

        let channel = Arc::new(ChannelState::new(client, gsessionid, sid));

        // 2. Run back-channel receiver and audio uploader concurrently.
        let mut recv_task = tokio::spawn(Self::receive_replies(Arc::clone(&channel)));
        let mut send_task = tokio::spawn(Self::upload_audio(Arc::clone(&channel), audio_rx));
        let _recv_guard = AbortOnDrop(recv_task.abort_handle());
        let _send_guard = AbortOnDrop(send_task.abort_handle());

        tokio::select! {
            recv_res = &mut recv_task => {
                // Back-channel finished early (e.g. session closed by server).
                match recv_res {
                    Ok(res) => res,
                    Err(_) => Err(SpeechServiceError::Cancelled),
                }
            }
            send_res = &mut send_task => {
                match send_res {
                    Ok(Ok(())) => {
                        // Upload finished; now wait for receiver with a 30s timeout.
                        match tokio::time::timeout(Duration::from_secs(30), &mut recv_task).await {
                            Ok(Ok(res)) => res,
                            Ok(Err(_)) => Err(SpeechServiceError::Cancelled),
                            Err(_) => Err(SpeechServiceError::TimedOut),
                        }
                    }
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err(SpeechServiceError::Cancelled),
                }
            }
        }
    }

    async fn upload_audio(
        channel: Arc<ChannelState>,
        mut audio_rx: UnboundedReceiver<Vec<u8>>,
    ) -> Result<(), SpeechServiceError> {
        let mut ofs: usize = 0;
        let mut messages: Vec<Vec<u8>> = vec![GoogleSpeechProtocol::config_message()];
        let mut ended = false;

        while !ended {
            let mut pcm = Vec::new();
            if messages.is_empty() {
                while pcm.len() < GoogleSpeechProtocol::TARGET_UPLOAD_BYTES {
                    match audio_rx.recv().await {
                        Some(chunk) => pcm.extend_from_slice(&chunk),
                        None => {
                            ended = true;
                            break;
                        }
                    }
                }
            }
            while pcm.len() < GoogleSpeechProtocol::MAX_UPLOAD_BYTES && !ended {
                match audio_rx.try_recv() {
                    Ok(chunk) => pcm.extend_from_slice(&chunk),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => ended = true,
                }
            }
            if !pcm.is_empty() {
                let audio_msg =
                    GoogleSpeechProtocol::field(293_101, &GoogleSpeechProtocol::field(1, &pcm));
                messages.push(audio_msg);
            }
            if ended {
                messages.push(GoogleSpeechProtocol::END_OF_AUDIO.to_vec());
            }
            Self::post(&channel, ofs, &messages).await?;
            ofs += messages.len();
            messages.clear();
        }
        Ok(())
    }

    async fn post(
        channel: &ChannelState,
        ofs: usize,
        messages: &[Vec<u8>],
    ) -> Result<(), SpeechServiceError> {
        let count_str = messages.len().to_string();
        let ofs_str = ofs.to_string();
        let mut owned_pairs: Vec<(String, String)> = Vec::with_capacity(messages.len() + 2);
        owned_pairs.push(("count".to_string(), count_str));
        owned_pairs.push(("ofs".to_string(), ofs_str));
        for (i, msg) in messages.iter().enumerate() {
            owned_pairs.push((format!("req{i}___data__"), BASE64_STANDARD.encode(msg)));
        }
        let pair_refs: Vec<(&str, &str)> = owned_pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let rid = channel.next_rid().to_string();
        let aid = channel.aid().to_string();
        let url = Self::make_url(&[
            ("VER", "8"),
            ("gsessionid", &channel.gsessionid),
            ("SID", &channel.sid),
            ("RID", &rid),
            ("AID", &aid),
            ("t", "1"),
        ])?;

        let mut headers = Self::common_headers();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/x-www-form-urlencoded"),
        );

        let resp = channel
            .client
            .post(url)
            .timeout(Duration::from_secs(20))
            .headers(headers)
            .body(Self::form_encode(&pair_refs))
            .send()
            .await
            .map_err(|e| SpeechServiceError::Transport(e.to_string()))?;
        let _ = Self::check_status(resp).await?;
        Ok(())
    }

    async fn receive_replies(channel: Arc<ChannelState>) -> Result<String, SpeechServiceError> {
        let mut segments: Vec<String> = Vec::new();
        loop {
            let aid = channel.aid().to_string();
            let url = Self::make_url(&[
                ("gsessionid", &channel.gsessionid),
                ("VER", "8"),
                ("RID", "rpc"),
                ("SID", &channel.sid),
                ("AID", &aid),
                ("CI", "0"),
                ("TYPE", "xmlhttp"),
                ("t", "1"),
            ])?;

            let resp = channel
                .client
                .get(url)
                .timeout(Duration::from_secs(90))
                .headers(Self::common_headers())
                .send()
                .await
                .map_err(|e| SpeechServiceError::Transport(e.to_string()))?;
            let resp = Self::check_status(resp).await?;

            let mut frames = WebChannelFrames::new();
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let bytes = chunk.map_err(|e| SpeechServiceError::Transport(e.to_string()))?;
                frames.push(&bytes);
                while let Some(frame_val) = frames.next()? {
                    let Some(list) = frame_val.as_array() else {
                        continue;
                    };
                    for entry_val in list {
                        let Some(entry) = entry_val.as_array() else {
                            continue;
                        };
                        if entry.len() < 2 {
                            continue;
                        }
                        if let Some(id_num) = entry[0].as_u64() {
                            channel.set_aid(id_num);
                        }
                        let Some(first) = entry[1]
                            .as_array()
                            .and_then(|inner| inner.first())
                            .and_then(|v| v.as_str())
                        else {
                            continue;
                        };
                        if first == "close" {
                            return Ok(segments.join(" "));
                        } else if first == "noop" {
                            continue;
                        } else if let Ok(decoded) = BASE64_STANDARD.decode(first) {
                            if let Some(piece) = GoogleSpeechProtocol::parse_reply(&decoded)? {
                                segments.push(piece);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn endpoint_defaults_to_google_and_can_be_overridden() {
        let endpoint =
            |url: Option<&str>| GoogleSpeechProtocol::endpoint_or_default(url.map(str::to_string));
        assert_eq!(endpoint(None), GoogleSpeechProtocol::ENDPOINT);
        assert_eq!(endpoint(Some("")), GoogleSpeechProtocol::ENDPOINT);
        assert_eq!(
            endpoint(Some("http://127.0.0.1:8080/speech")),
            "http://127.0.0.1:8080/speech"
        );
    }

    /// Streams `$YAP_SPEECH_TEST_WAV` to `$YAP_SPEECH_ENDPOINT` the way a recording does, then again
    /// the way Retry does. `testing/cloud_mock/test_server.py` runs this and reads the output.
    #[tokio::test]
    async fn real_session_against_a_test_server() {
        let Some(wav) = std::env::var_os("YAP_SPEECH_TEST_WAV") else {
            return;
        };
        assert_ne!(
            GoogleSpeechProtocol::endpoint(),
            GoogleSpeechProtocol::ENDPOINT,
            "set YAP_SPEECH_ENDPOINT to a test server"
        );
        let wav = std::fs::read(wav).unwrap();
        let pcm = &wav[44..];

        let session = GoogleSpeechSession::new();
        for chunk in pcm.chunks(3_200) {
            session.send_audio(chunk.to_vec());
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        println!("\nstreamed={:?}", session.finish().await);

        let samples = crate::audio_utils::pcm_le_bytes_to_i16(pcm);
        println!(
            "\nreplayed={:?}",
            GoogleSpeechSession::replay(&samples).finish().await
        );
    }

    #[test]
    fn config_protobuf_matches_browser_bytes_with_pcm_encoding() {
        let browser_b64 = "ChViZXlvbmQtYTJhLXJlY29nbml6ZXIQAMKIjwEJEgcKBWVuLVVT4o6PAQkVAAB6RhgLIAGCx48BGBIRYmFyZC13ZWItZnJvbnRlbmRCA1dlYqLmjwERCgdSBWVuLVVTKAHAAgGgAwE=";
        let mut browser = BASE64_STANDARD.decode(browser_b64).unwrap();
        for i in 0..(browser.len() - 1) {
            if browser[i] == 0x18 && browser[i + 1] == 11 {
                browser[i + 1] = 0;
                break;
            }
        }
        assert_eq!(
            GoogleSpeechProtocol::config_message(),
            browser,
            "config bytes match exactly"
        );
    }

    #[test]
    fn protobuf_reply_parsing() {
        assert_eq!(
            GoogleSpeechProtocol::parse_reply(&hex("2800ca8fe4040e120c080010c0a3860118c0a38601"))
                .unwrap(),
            None,
            "progress ignored"
        );
        assert_eq!(
            GoogleSpeechProtocol::parse_reply(&hex("08012803")).unwrap(),
            None,
            "end ignored"
        );
        assert_eq!(
            GoogleSpeechProtocol::parse_reply(&hex(
                "2801ca8fe404180a1608011a08080010001a020a002a08080010001a020a00"
            ))
            .unwrap(),
            None,
            "silence ignored"
        );

        let err = GoogleSpeechProtocol::parse_reply(&hex("080210022800320708022203525043"))
            .unwrap_err();
        assert_eq!(err, SpeechServiceError::ServiceError(2));

        let mut text_field = vec![0x08, 0x00];
        text_field.extend_from_slice(&GoogleSpeechProtocol::field(
            3,
            &GoogleSpeechProtocol::field(1, b"Hello there."),
        ));
        let mut result = vec![0x08, 0x01];
        result.extend_from_slice(&GoogleSpeechProtocol::field(3, &text_field));
        result.extend_from_slice(&GoogleSpeechProtocol::field(5, b"ignored"));
        let mut msg = vec![0x28, 0x02];
        msg.extend_from_slice(&GoogleSpeechProtocol::field(
            GoogleSpeechProtocol::REPLY_FIELD,
            &GoogleSpeechProtocol::field(1, &result),
        ));

        assert_eq!(
            GoogleSpeechProtocol::parse_reply(&msg).unwrap(),
            Some("Hello there.".to_string()),
            "transcript extracted"
        );
    }

    #[test]
    fn webchannel_frames_split_across_chunks() {
        let mut frames = WebChannelFrames::new();
        frames.push(b"14\n[[1,[\"noop\"]]]15\n[[2,");
        let f1 = frames.next().unwrap().expect("first frame");
        assert_eq!(f1[0][1][0].as_str(), Some("noop"), "first frame noop");
        assert!(frames.next().unwrap().is_none(), "incomplete second frame waits");

        frames.push(b"[\"close\"]]]");
        let f2 = frames.next().unwrap().expect("second frame");
        assert_eq!(f2[0][1][0].as_str(), Some("close"), "second frame close");
        assert!(frames.next().unwrap().is_none(), "buffer drained");
    }

    #[test]
    fn webchannel_frames_rejects_bad_length() {
        let mut frames = WebChannelFrames::new();
        frames.push(b"abc\n[]");
        assert!(matches!(
            frames.next(),
            Err(SpeechServiceError::BadFrame(_))
        ));
    }

    #[test]
    fn webchannel_frames_cursor_survives_compaction() {
        let mut stream = Vec::new();
        for i in 0..2_000 {
            let body = format!("[[{i},[\"noop\"]]]");
            stream.extend_from_slice(format!("{}\n{body}", body.len()).as_bytes());
        }
        for chunk_size in [1, 7, 1_000, 5_000, stream.len()] {
            let mut frames = WebChannelFrames::new();
            let mut next_id = 0;
            for chunk in stream.chunks(chunk_size) {
                frames.push(chunk);
                while let Some(frame) = frames.next().unwrap() {
                    assert_eq!(frame[0][0].as_u64(), Some(next_id));
                    next_id += 1;
                    let stale = frames.read_offset;
                    assert!(stale < 4096 || stale * 2 < frames.buffer.len());
                }
            }
            assert_eq!(next_id, 2_000, "chunk size {chunk_size}");
            assert!(frames.buffer.is_empty());
            assert_eq!(frames.read_offset, 0);
        }
    }

    #[test]
    fn form_encode_matches_url_crate() {
        let every_ascii: String = (0u8..128).map(char::from).collect();
        let audio = BASE64_STANDARD.encode((0..=255u8).cycle().take(5_000).collect::<Vec<_>>());
        let cases: [&[(&str, &str)]; 7] = [
            &[],
            &[("count", "0")],
            &[("", "")],
            &[("a b", "c+d&e=f"), ("", "x"), ("y", "")],
            &[("k\u{e9}y", "h\u{e9}llo \u{1f600} \u{4e16}\u{754c}"), ("\u{1f600}", "a\u{e9}")],
            &[("ascii", &every_ascii)],
            &[("count", "1"), ("ofs", "3"), ("req0___data__", &audio)],
        ];
        for pairs in cases {
            let expected = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs)
                .finish();
            assert_eq!(GoogleSpeechSession::form_encode(pairs), expected);
        }
    }
}
