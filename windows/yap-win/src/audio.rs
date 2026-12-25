use std::fs::File;
use std::io::Read;
use std::path::Path;

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, OnceLock, PoisonError,
};
#[cfg(windows)]
use std::thread::{self, JoinHandle};
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

#[cfg(windows)]
use crate::recordings::{pcm_file_duration, pcm_wav_duration};
#[cfg(windows)]
use crate::test_seams::{self, Fault};
#[cfg(windows)]
use windows::core::{GUID, PCWSTR, PWSTR};
#[cfg(windows)]
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, HANDLE, RPC_E_CHANGED_MODE, WAIT_FAILED,
};
#[cfg(windows)]
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
#[cfg(windows)]
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, ERole, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    PlaySoundW, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE, DEVICE_STATE_ACTIVE, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT, SND_PURGE,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
#[cfg(windows)]
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
#[cfg(windows)]
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
#[cfg(windows)]
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

#[cfg(windows)]
const MIC_ACCESS_DENIED: &str = "Microphone access is denied. Allow access in Windows Settings → Privacy & security → Microphone.";

/// Target sample rate for speech recognition and saved recordings (16 kHz mono 16-bit PCM).
#[cfg(windows)]
const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Flush streaming audio chunks at ~100 ms intervals (1600 samples @ 16 kHz).
#[cfg(windows)]
const CHUNK_SAMPLES: usize = 1_600;

/// 100 ms buffer for the polling fallback, in 100-nanosecond units.
#[cfg(windows)]
const CAPTURE_BUFFER_DURATION_HNS: i64 = 1_000_000;

/// Longest wait for a buffer event. Keeps the stream alive if a driver skips one.
#[cfg(windows)]
const CAPTURE_EVENT_TIMEOUT_MS: u32 = 20;

/// Poll interval for drivers that don't support event-driven capture.
#[cfg(windows)]
const CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Defined locally so we don't require the `Win32_Media_KernelStreaming` feature.
#[cfg(windows)]
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
#[cfg(windows)]
const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

// ---------------------------------------------------------------------------
// Public Types
// ---------------------------------------------------------------------------

/// A Windows WASAPI audio capture endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Enumerates active Windows capture devices and tracks the user's pinned
/// microphone selection (allowing dictation to bind a specific endpoint ID
/// directly without triggering Bluetooth headset HFP profile switches).
pub struct AudioDeviceManager {
    devices: Vec<AudioInputDevice>,
    selected_id: Option<String>,
    last_active_id: Option<String>,
    last_active_name: Option<String>,
}

impl AudioDeviceManager {
    pub fn new(selected_id: Option<String>) -> Self {
        let mut mgr = Self {
            devices: Vec::new(),
            selected_id,
            last_active_id: None,
            last_active_name: None,
        };
        let _ = mgr.refresh();
        mgr
    }

    pub fn devices(&self) -> &[AudioInputDevice] {
        &self.devices
    }

    pub fn active_device(&self) -> Option<AudioInputDevice> {
        select_active_device(&self.devices, self.selected_id.as_deref())
    }

    pub fn set_selected_id(&mut self, id: Option<String>) -> Option<AudioInputDevice> {
        self.selected_id = id;
        self.refresh().1
    }

    /// Re-enumerates capture endpoints and returns `(devices, Some(new_active))`
    /// only when the active microphone actually changed compared to the previous poll.
    pub fn refresh(&mut self) -> (Vec<AudioInputDevice>, Option<AudioInputDevice>) {
        self.devices = enumerate_capture_devices();
        let active = self.active_device();
        let switched = match (&self.last_active_id, &active) {
            (Some(prev_id), Some(cur)) => {
                let name_changed = self.last_active_name.as_deref() != Some(cur.name.as_str());
                if prev_id != &cur.id || name_changed {
                    Some(cur.clone())
                } else {
                    None
                }
            }
            _ => None,
        };
        self.last_active_id = active.as_ref().map(|d| d.id.clone());
        self.last_active_name = active.as_ref().map(|d| d.name.clone());
        (self.devices.clone(), switched)
    }
}

/// Captures 16 kHz mono signed 16-bit PCM from a WASAPI capture endpoint on a
/// dedicated thread, streaming ~100 ms chunks and RMS loudness levels live.
pub struct AudioRecorder {
    #[cfg(windows)]
    stop_flag: Arc<AtomicBool>,
    /// `None` if Windows couldn't create the event, which leaves capture polling.
    #[cfg(windows)]
    wake: Option<Arc<CaptureEvent>>,
    #[cfg(windows)]
    join_handle: Option<JoinHandle<Vec<i16>>>,
}

impl AudioRecorder {
    pub fn start(
        device_id: Option<&str>,
        on_chunk: Box<dyn Fn(&[i16]) + Send + 'static>,
        on_level: Box<dyn Fn(f32) + Send + 'static>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            if test_seams::fault(Fault::PermissionDenied) {
                return Err(MIC_ACCESS_DENIED.into());
            }
            if let Some(samples) = test_seams::injected_audio() {
                return Self::start_injected(samples?, on_chunk, on_level);
            }
            let started = Instant::now();
            let stop_flag = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop_flag);
            let wake = CaptureEvent::new().map(Arc::new);
            let thread_wake = wake.clone();
            let requested_id = device_id.map(|s| s.to_string());
            let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

            let join_handle = thread::Builder::new()
                .name("yap-wasapi-capture".to_string())
                .spawn(move || {
                    capture_thread_main(
                        requested_id,
                        started,
                        thread_stop,
                        thread_wake,
                        init_tx,
                        on_chunk,
                        on_level,
                    )
                })
                .map_err(|e| format!("Failed to spawn audio capture thread: {e}"))?;

            match init_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    stop_flag,
                    wake,
                    join_handle: Some(join_handle),
                }),
                Ok(Err(err)) => {
                    let _ = join_handle.join();
                    Err(err)
                }
                Err(_) => {
                    let _ = join_handle.join();
                    Err("Audio capture thread exited unexpectedly during initialization.".into())
                }
            }
        }

        #[cfg(not(windows))]
        {
            let _ = (device_id, on_chunk, on_level);
            Err("WASAPI audio capture is only available on Windows.".into())
        }
    }

    /// Records a test clip instead of the microphone.
    #[cfg(windows)]
    fn start_injected(
        samples: Vec<i16>,
        on_chunk: Box<dyn Fn(&[i16]) + Send + 'static>,
        on_level: Box<dyn Fn(f32) + Send + 'static>,
    ) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop_flag);
        let wake = CaptureEvent::new().map(Arc::new);
        let thread_wake = wake.clone();
        let join_handle = thread::Builder::new()
            .name("yap-test-capture".to_string())
            .spawn(move || {
                injected_capture_main(samples, thread_stop, thread_wake, on_chunk, on_level)
            })
            .map_err(|e| format!("Failed to spawn audio capture thread: {e}"))?;
        Ok(Self {
            stop_flag,
            wake,
            join_handle: Some(join_handle),
        })
    }

    pub fn stop(self) -> Vec<i16> {
        #[cfg(windows)]
        {
            let mut this = self;
            this.signal_stop();
            this.join_handle
                .take()
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default()
        }

        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    /// Ends capture without waiting for the next audio packet.
    #[cfg(windows)]
    fn signal_stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(wake) = &self.wake {
            wake.signal();
        }
    }
}

#[cfg(windows)]
impl Drop for AudioRecorder {
    fn drop(&mut self) {
        self.signal_stop();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Temporarily mutes the default Windows render endpoint during dictation,
/// leaving it untouched if the user already had system audio muted, and
/// restoring it to unmuted when dictation ends.
pub struct MediaMuter {
    muted_endpoint_id: Option<String>,
}

impl Default for MediaMuter {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaMuter {
    pub fn new() -> Self {
        Self {
            muted_endpoint_id: None,
        }
    }

    /// Mutes system audio output if it is not already muted. Safe to call repeatedly.
    pub fn mute_for_dictation(&mut self) {
        if self.muted_endpoint_id.is_some() {
            return;
        }

        #[cfg(windows)]
        {
            if let Ok(Some(endpoint_id)) = mute_default_render_endpoint() {
                self.muted_endpoint_id = Some(endpoint_id);
            }
        }
    }

    /// Restores system audio output if we muted it.
    pub fn restore(&mut self) {
        let Some(endpoint_id) = self.muted_endpoint_id.take() else {
            return;
        };

        #[cfg(windows)]
        {
            let _ = unmute_render_endpoint(&endpoint_id);
        }
        #[cfg(not(windows))]
        {
            let _ = endpoint_id;
        }
    }
}

impl Drop for MediaMuter {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Plays synthesized start/stop dictation chimes from memory and saved WAV
/// history files asynchronously using WinMM `PlaySoundW`.
#[derive(Default)]
pub struct SoundEffects {
    // Heap-allocated `Box<[u16]>` guarantees a stable, 2-byte aligned address
    // for `PlaySoundW(..., SND_MEMORY | SND_ASYNC)` even if `SoundEffects` moves.
    // The chimes are synthesized on first use.
    #[cfg(windows)]
    start_wav: OnceLock<Box<[u16]>>,
    #[cfg(windows)]
    stop_wav: OnceLock<Box<[u16]>>,
    /// Decoded clip that `PlaySoundW` may still be reading. Purge playback before dropping it.
    #[cfg(windows)]
    playback_wav: Mutex<Option<Box<[u16]>>>,
}

impl SoundEffects {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn play_start(&self) {
        #[cfg(windows)]
        play_wav_memory(
            self.start_wav
                .get_or_init(|| bytes_to_aligned_u16(yap_core::sound_synth::start_chime_wav())),
        );
    }

    pub fn play_stop(&self) {
        #[cfg(windows)]
        play_wav_memory(
            self.stop_wav
                .get_or_init(|| bytes_to_aligned_u16(yap_core::sound_synth::stop_chime_wav())),
        );
    }

    /// Plays a history recording, replacing whatever is playing. Older PCM files stream from
    /// disk; IMA-ADPCM ones are decoded into memory until playback is stopped or replaced.
    /// Returns how long it plays, or `None` if it can't be played.
    pub fn play_history_file(&self, path: &Path) -> Option<Duration> {
        #[cfg(windows)]
        {
            self.stop_playback();
            if let Some(wav) = decode_compressed_wav(path) {
                let mut slot = self
                    .playback_wav
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let duration = pcm_wav_duration(&wav, wav.len() as u64)?;
                return play_wav_memory(slot.insert(bytes_to_aligned_u16(wav)))
                    .then_some(duration);
            }
            let duration = pcm_file_duration(path)?;
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let started = unsafe {
                PlaySoundW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                )
            };
            started.as_bool().then_some(duration)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            None
        }
    }

    pub fn stop_playback(&self) {
        #[cfg(windows)]
        {
            let mut slot = self
                .playback_wav
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
            }
            *slot = None;
        }
    }
}

impl Drop for SoundEffects {
    fn drop(&mut self) {
        // Ensure no asynchronous SND_MEMORY playback still reads our buffers.
        self.stop_playback();
    }
}

// ---------------------------------------------------------------------------
// Cross-platform helpers (PCM decoding, resampling, sorting, alignment)
// ---------------------------------------------------------------------------

fn select_active_device(
    devices: &[AudioInputDevice],
    selected_id: Option<&str>,
) -> Option<AudioInputDevice> {
    if let Some(id) = selected_id {
        if let Some(pinned) = devices.iter().find(|d| d.id == id) {
            return Some(pinned.clone());
        }
    }
    devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first())
        .cloned()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn sort_devices(devices: &mut [AudioInputDevice]) {
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Bytes of a RIFF header up to and including the format tag.
#[cfg_attr(not(windows), allow(dead_code))]
const WAV_TAG_HEADER_LEN: usize = 22;

/// `true` for the IMA-ADPCM files `HistoryStore` writes, `false` for older PCM recordings.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_ima_adpcm_header(header: &[u8; WAV_TAG_HEADER_LEN]) -> bool {
    const WAVE_FORMAT_IMA_ADPCM: u16 = 0x0011;
    header[..4] == *b"RIFF"
        && header[8..16] == *b"WAVEfmt "
        && u16::from_le_bytes([header[20], header[21]]) == WAVE_FORMAT_IMA_ADPCM
}

/// Decodes an IMA-ADPCM recording to a PCM WAV. `None` for any other file, after reading only
/// its header.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_compressed_wav(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; WAV_TAG_HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    if !is_ima_adpcm_header(&header) {
        return None;
    }
    let mut bytes = header.to_vec();
    file.read_to_end(&mut bytes).ok()?;
    yap_core::audio_utils::decode_wav_to_pcm_wav(&bytes)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn bytes_to_aligned_u16(bytes: Vec<u8>) -> Box<[u16]> {
    if bytes.is_empty() {
        return Vec::new().into_boxed_slice();
    }
    let words = bytes.len().div_ceil(2);
    let mut out = vec![0u16; words].into_boxed_slice();
    // SAFETY: `out` is a valid mutable slice of `words` u16 values (`words * 2` bytes).
    let dst = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, words * 2) };
    dst[..bytes.len()].copy_from_slice(&bytes);
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleFormat {
    F32,
    I16,
    I24,
    I32,
    U8,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
struct CaptureFormat {
    sample_rate: u32,
    channels: usize,
    block_align: usize,
    sample_format: SampleFormat,
}

/// Decodes interleaved multi-channel PCM/float frames into mono `f32` samples in `[-1.0, 1.0]`.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_to_mono_f32(
    bytes: &[u8],
    num_frames: usize,
    fmt: CaptureFormat,
    out: &mut Vec<f32>,
) {
    out.clear();
    out.reserve(num_frames);

    let channels = fmt.channels.max(1);
    let inv_channels = 1.0 / (channels as f32);
    let bytes_per_sample = match fmt.sample_format {
        SampleFormat::F32 | SampleFormat::I32 => 4,
        SampleFormat::I24 => 3,
        SampleFormat::I16 => 2,
        SampleFormat::U8 => 1,
    };

    for frame_idx in 0..num_frames {
        let frame_start = frame_idx * fmt.block_align;
        if frame_start + channels * bytes_per_sample > bytes.len() {
            break;
        }
        let mut sum = 0.0f32;
        for ch in 0..channels {
            let off = frame_start + ch * bytes_per_sample;
            let sample = match fmt.sample_format {
                SampleFormat::F32 => {
                    let v = f32::from_le_bytes([
                        bytes[off],
                        bytes[off + 1],
                        bytes[off + 2],
                        bytes[off + 3],
                    ]);
                    if v.is_finite() {
                        v
                    } else {
                        0.0
                    }
                }
                SampleFormat::I16 => {
                    let v = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
                    v as f32 / 32_768.0
                }
                SampleFormat::I24 => {
                    let raw = ((bytes[off] as i32) << 8)
                        | ((bytes[off + 1] as i32) << 16)
                        | ((bytes[off + 2] as i32) << 24);
                    (raw >> 8) as f32 / 8_388_608.0
                }
                SampleFormat::I32 => {
                    let v = i32::from_le_bytes([
                        bytes[off],
                        bytes[off + 1],
                        bytes[off + 2],
                        bytes[off + 3],
                    ]);
                    v as f32 / 2_147_483_648.0
                }
                SampleFormat::U8 => (bytes[off] as f32 - 128.0) / 128.0,
            };
            sum += sample;
        }
        out.push((sum * inv_channels).clamp(-1.0, 1.0));
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[inline]
fn f32_to_i16(sample: f32) -> i16 {
    let clamped = if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (clamped * 32_767.0).round() as i16
}

/// Stateful linear resampler that converts arbitrary-rate mono `f32` packets
/// seamlessly into 16 kHz mono `i16` samples across packet boundaries.
#[cfg_attr(not(windows), allow(dead_code))]
struct LinearResampler {
    in_rate: u32,
    out_rate: u32,
    step: f64,
    pos: f64,
    prev_sample: Option<f32>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl LinearResampler {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        let safe_in = in_rate.max(1);
        let safe_out = out_rate.max(1);
        Self {
            in_rate: safe_in,
            out_rate: safe_out,
            step: safe_in as f64 / safe_out as f64,
            pos: 0.0,
            prev_sample: None,
        }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<i16>) {
        if input.is_empty() {
            return;
        }

        if self.in_rate == self.out_rate {
            out.reserve(input.len());
            for &s in input {
                out.push(f32_to_i16(s));
            }
            return;
        }

        let has_prev = self.prev_sample.is_some();
        let total_len = input.len() + usize::from(has_prev);
        let sample_at = |idx: usize| -> f32 {
            if has_prev {
                if idx == 0 {
                    self.prev_sample.unwrap_or(0.0)
                } else {
                    input[idx - 1]
                }
            } else {
                input[idx]
            }
        };

        let last_idx = (total_len - 1) as f64;
        while self.pos < last_idx {
            let idx = self.pos.floor() as usize;
            let frac = (self.pos - idx as f64) as f32;
            let s0 = sample_at(idx);
            let s1 = sample_at(idx + 1);
            let interp = s0 + (s1 - s0) * frac;
            out.push(f32_to_i16(interp));
            self.pos += self.step;
        }

        self.prev_sample = input.last().copied();
        self.pos -= last_idx;
    }
}

// ---------------------------------------------------------------------------
// Windows COM / WASAPI implementation
// ---------------------------------------------------------------------------

#[cfg(windows)]
struct ComGuard {
    should_uninit: bool,
}

#[cfg(windows)]
impl ComGuard {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // Thread already initialized COM in STA; COM is active and must not be uninitialized by us.
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(format!("COM initialization failed ({hr:?})"))
        }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
struct CoTaskMemGuard<T>(*mut T);

#[cfg(windows)]
impl<T> Drop for CoTaskMemGuard<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0 as *const c_void)) };
        }
    }
}

#[cfg(windows)]
unsafe fn pwstr_to_string_and_free(pwstr: PWSTR) -> String {
    let _guard = CoTaskMemGuard(pwstr.0);
    if pwstr.is_null() {
        return String::new();
    }
    pwstr.to_string().unwrap_or_default()
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Plays a complete WAV image. The caller keeps `wav` alive until playback is purged or replaced.
/// Returns whether playback started.
#[cfg(windows)]
fn play_wav_memory(wav: &[u16]) -> bool {
    !wav.is_empty()
        && unsafe {
            PlaySoundW(
                PCWSTR(wav.as_ptr()),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        }
        .as_bool()
}

/// Auto-reset event that wakes the capture thread: WASAPI signals it when a buffer is ready, and
/// `AudioRecorder::stop` signals it to end the wait. Both sides share it through an `Arc`, so the
/// handle can't close while either may still use it.
#[cfg(windows)]
struct CaptureEvent(HANDLE);

// SAFETY: event handles are process-wide and may be used from any thread.
#[cfg(windows)]
unsafe impl Send for CaptureEvent {}
#[cfg(windows)]
unsafe impl Sync for CaptureEvent {}

#[cfg(windows)]
impl CaptureEvent {
    fn new() -> Option<Self> {
        unsafe { CreateEventW(None, false, false, None) }
            .map(Self)
            .map_err(|e| crate::yap_log!("audio: couldn't create capture event: {e}"))
            .ok()
    }

    fn signal(&self) {
        let _ = unsafe { SetEvent(self.0) };
    }

    fn wait(&self) {
        if unsafe { WaitForSingleObject(self.0, CAPTURE_EVENT_TIMEOUT_MS) } == WAIT_FAILED {
            // Returns at once, so sleep instead of spinning.
            thread::sleep(CAPTURE_POLL_INTERVAL);
        }
    }
}

#[cfg(windows)]
impl Drop for CaptureEvent {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Reports microphones being plugged in, unplugged or made default, without polling.
#[cfg(windows)]
pub struct DeviceWatcher {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    pending: Arc<AtomicBool>,
}

#[cfg(windows)]
impl DeviceWatcher {
    /// Calls `on_change` from a system thread on the first change, then stays quiet until
    /// [`rearm`](Self::rearm). `on_change` must not block.
    pub fn start(on_change: Box<dyn Fn() + Send + Sync + 'static>) -> Result<Self, String> {
        let pending = Arc::new(AtomicBool::new(false));
        let enumerator = create_device_enumerator()?;
        let client: IMMNotificationClient = DeviceNotifications {
            pending: Arc::clone(&pending),
            on_change,
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
            .map_err(|e| format!("Failed to register for device notifications: {e}"))?;
        Ok(Self {
            enumerator,
            client,
            pending,
        })
    }

    /// Call when handling a change, before enumerating devices.
    pub fn rearm(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

#[cfg(windows)]
impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

#[cfg(windows)]
#[windows::core::implement(IMMNotificationClient)]
struct DeviceNotifications {
    pending: Arc<AtomicBool>,
    on_change: Box<dyn Fn() + Send + Sync + 'static>,
}

#[cfg(windows)]
impl DeviceNotifications {
    fn changed(&self) -> windows::core::Result<()> {
        if !self.pending.swap(true, Ordering::AcqRel) {
            (self.on_change)();
        }
        Ok(())
    }
}

#[cfg(windows)]
impl IMMNotificationClient_Impl for DeviceNotifications_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        self.changed()
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        self.changed()
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        self.changed()
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        _role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eCapture {
            self.changed()
        } else {
            Ok(())
        }
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        // Fires for volume and format changes too, which don't affect the device list.
        Ok(())
    }
}

#[cfg(windows)]
fn create_device_enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| format!("Failed to create MMDeviceEnumerator: {e}"))
}

#[cfg(windows)]
fn enumerate_capture_devices() -> Vec<AudioInputDevice> {
    let Ok(_com) = ComGuard::new() else {
        return Vec::new();
    };
    let Ok(enumerator) = create_device_enumerator() else {
        return Vec::new();
    };

    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }
        .ok()
        .and_then(|dev| unsafe { dev.GetId().ok() })
        .map(|pwstr| unsafe { pwstr_to_string_and_free(pwstr) });

    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    let Ok(count) = (unsafe { collection.GetCount() }) else {
        return Vec::new();
    };

    let mut devices = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let Ok(device) = (unsafe { collection.Item(idx) }) else {
            continue;
        };
        let Ok(raw_id) = (unsafe { device.GetId() }) else {
            continue;
        };
        let id = unsafe { pwstr_to_string_and_free(raw_id) };
        if id.is_empty() {
            continue;
        }

        let name = read_device_friendly_name(&device).unwrap_or_default();
        let name = name.trim().to_string();
        if name.is_empty() {
            continue;
        }

        let is_default = default_id.as_deref() == Some(id.as_str());
        devices.push(AudioInputDevice {
            id,
            name,
            is_default,
        });
    }

    sort_devices(&mut devices);
    devices
}

#[cfg(not(windows))]
fn enumerate_capture_devices() -> Vec<AudioInputDevice> {
    Vec::new()
}

#[cfg(windows)]
fn read_device_friendly_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let prop = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let name = prop.to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

#[cfg(windows)]
fn open_capture_device(
    enumerator: &IMMDeviceEnumerator,
    requested_id: Option<&str>,
) -> Result<IMMDevice, String> {
    if let Some(id) = requested_id.filter(|s| !s.is_empty()) {
        let wide = to_wide_null(id);
        match unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) } {
            Ok(device) => return Ok(device),
            Err(err) => {
                crate::yap_log!(
                    "audio: couldn't open capture device '{id}' ({err}), falling back to default"
                );
            }
        }
    }

    unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }
        .map_err(|e| format!("No active microphone found: {e}"))
}

#[cfg(windows)]
unsafe fn parse_capture_format(mix_ptr: *const WAVEFORMATEX) -> Result<CaptureFormat, String> {
    if mix_ptr.is_null() {
        return Err("WASAPI returned a null mix format.".into());
    }

    let wfx = std::ptr::read_unaligned(mix_ptr);
    let sample_rate = wfx.nSamplesPerSec;
    let channels = wfx.nChannels as usize;
    let bits_per_sample = wfx.wBitsPerSample;
    let block_align = wfx.nBlockAlign as usize;
    let format_tag = wfx.wFormatTag;

    if sample_rate == 0 || channels == 0 || block_align == 0 {
        return Err(format!(
            "Invalid WASAPI mix format (rate={sample_rate}, ch={channels}, align={block_align})"
        ));
    }

    let sample_format = if format_tag == WAVE_FORMAT_IEEE_FLOAT as u16 && bits_per_sample == 32 {
        SampleFormat::F32
    } else if format_tag == WAVE_FORMAT_PCM as u16 {
        match bits_per_sample {
            16 => SampleFormat::I16,
            24 => SampleFormat::I24,
            32 => SampleFormat::I32,
            8 => SampleFormat::U8,
            _ => {
                return Err(format!(
                    "Unsupported WASAPI PCM bit depth: {bits_per_sample}"
                ))
            }
        }
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE && wfx.cbSize >= 22 {
        let wfxe = std::ptr::read_unaligned(mix_ptr as *const WAVEFORMATEXTENSIBLE);
        let subformat = wfxe.SubFormat;
        if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits_per_sample == 32 {
            SampleFormat::F32
        } else if subformat == KSDATAFORMAT_SUBTYPE_PCM {
            match bits_per_sample {
                16 => SampleFormat::I16,
                24 => SampleFormat::I24,
                32 => SampleFormat::I32,
                8 => SampleFormat::U8,
                _ => {
                    return Err(format!(
                        "Unsupported WASAPI extensible PCM bit depth: {bits_per_sample}"
                    ))
                }
            }
        } else {
            return Err(format!(
                "Unsupported WASAPI extensible subformat: {subformat:?} ({bits_per_sample}-bit)"
            ));
        }
    } else {
        return Err(format!(
            "Unsupported WASAPI mix format (tag={format_tag:#x}, bits={bits_per_sample})"
        ));
    };

    Ok(CaptureFormat {
        sample_rate,
        channels,
        block_align,
        sample_format,
    })
}

/// Activates and initializes a capture client, signalling `event` per buffer if given.
#[cfg(windows)]
fn open_audio_client(
    device: &IMMDevice,
    event: Option<&CaptureEvent>,
) -> Result<(IAudioClient, CaptureFormat), String> {
    let audio_client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Failed to activate IAudioClient: {e}"))?;

    let mix_ptr = unsafe { audio_client.GetMixFormat() }
        .map_err(|e| format!("Failed to query WASAPI mix format: {e}"))?;
    let _mix_guard = CoTaskMemGuard(mix_ptr);
    let fmt = unsafe { parse_capture_format(mix_ptr) }?;

    let (flags, buffer_duration) = if event.is_some() {
        // Let the shared engine use its own buffer size when it signals each period.
        (AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0)
    } else {
        (0, CAPTURE_BUFFER_DURATION_HNS)
    };
    unsafe {
        audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_duration,
            0,
            mix_ptr,
            None,
        )
    }
    .map_err(|e| {
        if e.code() == E_ACCESSDENIED {
            MIC_ACCESS_DENIED.to_string()
        } else {
            format!("Failed to initialize WASAPI capture client: {e}")
        }
    })?;
    if let Some(event) = event {
        unsafe { audio_client.SetEventHandle(event.0) }
            .map_err(|e| format!("Failed to set WASAPI capture event: {e}"))?;
    }
    Ok((audio_client, fmt))
}

#[cfg(windows)]
fn capture_thread_main(
    requested_id: Option<String>,
    started: Instant,
    stop_flag: Arc<AtomicBool>,
    wake: Option<Arc<CaptureEvent>>,
    init_tx: mpsc::SyncSender<Result<(), String>>,
    on_chunk: Box<dyn Fn(&[i16]) + Send + 'static>,
    on_level: Box<dyn Fn(f32) + Send + 'static>,
) -> Vec<i16> {
    let _com = match ComGuard::new() {
        Ok(guard) => guard,
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return Vec::new();
        }
    };

    let mut event = wake.as_deref();
    let setup = (|| -> Result<(IAudioClient, IAudioCaptureClient, CaptureFormat), String> {
        let enumerator = create_device_enumerator()?;
        let device = open_capture_device(&enumerator, requested_id.as_deref())?;
        let opened = match open_audio_client(&device, event) {
            Err(err) if event.is_some() => {
                // Needs a new client: a failed `Initialize` can leave the old one unusable.
                crate::yap_log!("audio: event-driven capture unavailable, polling: {err}");
                event = None;
                open_audio_client(&device, None)
            }
            opened => opened,
        };
        let (audio_client, fmt) = opened?;

        let capture_client: IAudioCaptureClient = unsafe { audio_client.GetService() }
            .map_err(|e| format!("Failed to get IAudioCaptureClient: {e}"))?;

        unsafe { audio_client.Start() }
            .map_err(|e| format!("Failed to start WASAPI capture stream: {e}"))?;

        Ok((audio_client, capture_client, fmt))
    })();

    let (audio_client, capture_client, fmt) = match setup {
        Ok(s) => {
            let _ = init_tx.send(Ok(()));
            s
        }
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return Vec::new();
        }
    };

    let mut resampler = LinearResampler::new(fmt.sample_rate, TARGET_SAMPLE_RATE);
    let buffer_frames = unsafe { audio_client.GetBufferSize() }.unwrap_or(2048) as usize;
    let output_frames =
        (buffer_frames * TARGET_SAMPLE_RATE as usize).div_ceil(fmt.sample_rate as usize) + 1;
    let mut mono_buf: Vec<f32> = Vec::with_capacity(buffer_frames);
    let mut resampled_buf: Vec<i16> = Vec::with_capacity(output_frames);
    let mut pending_chunk: Vec<i16> = Vec::with_capacity(CHUNK_SAMPLES + output_frames);
    let mut recorded: Vec<i16> = Vec::with_capacity(TARGET_SAMPLE_RATE as usize * 5);

    let mut first_packet = true;

    // Reads every waiting packet. Returns `false` once the stream is dead.
    let mut drain_packets = |stop_early: bool| -> bool {
        loop {
            match unsafe { capture_client.GetNextPacketSize() } {
                Ok(0) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }

            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames: u32 = 0;
            let mut flags: u32 = 0;
            if unsafe {
                capture_client.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
            }
            .is_err()
            {
                // Can be momentary. If the device is gone, `GetNextPacketSize` says so next time.
                return true;
            }

            let frames = num_frames as usize;
            if frames > 0 {
                let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0
                    || data_ptr.is_null();
                if is_silent {
                    mono_buf.clear();
                    mono_buf.resize(frames, 0.0);
                } else {
                    let byte_len = frames * fmt.block_align;
                    // SAFETY: WASAPI guarantees `data_ptr` is valid for `frames * block_align`
                    // bytes until `ReleaseBuffer` is called below.
                    let raw_bytes = unsafe { std::slice::from_raw_parts(data_ptr, byte_len) };
                    decode_to_mono_f32(raw_bytes, frames, fmt, &mut mono_buf);
                }
            }
            let _ = unsafe { capture_client.ReleaseBuffer(num_frames) };

            if frames > 0 {
                if first_packet {
                    first_packet = false;
                    test_seams::emit("audio_first_packet", || {
                        serde_json::json!({
                            "ms_from_capture_start": test_seams::millis(started.elapsed()),
                            "event_driven": event.is_some(),
                            "frames": frames,
                        })
                    });
                }
                resampled_buf.clear();
                resampler.push(&mono_buf, &mut resampled_buf);
                if !resampled_buf.is_empty() {
                    recorded.extend_from_slice(&resampled_buf);
                    pending_chunk.extend_from_slice(&resampled_buf);

                    let mut sent = 0;
                    for chunk in pending_chunk.chunks_exact(CHUNK_SAMPLES) {
                        on_level(yap_core::audio_utils::level(chunk));
                        on_chunk(chunk);
                        sent += CHUNK_SAMPLES;
                    }
                    pending_chunk.drain(..sent);
                }
            }

            if stop_early && stop_flag.load(Ordering::Acquire) {
                return true;
            }
        }
    };

    let mic_fault = test_seams::mic_fault().map(|fault| (fault, Instant::now()));
    while !stop_flag.load(Ordering::Acquire) {
        match mic_fault {
            Some((fault, since)) if since.elapsed() >= test_seams::MIC_FAULT_AFTER => {
                if fault == Fault::MicDisconnect {
                    break;
                }
            }
            _ if !drain_packets(true) => break,
            _ => {}
        }
        match event {
            Some(event) => event.wait(),
            None => thread::sleep(CAPTURE_POLL_INTERVAL),
        }
    }

    let _ = unsafe { audio_client.Stop() };
    // Drain any final packets captured right before Stop().
    let _ = drain_packets(false);

    if !pending_chunk.is_empty() {
        on_level(yap_core::audio_utils::level(&pending_chunk));
        on_chunk(&pending_chunk);
        pending_chunk.clear();
    }

    recorded
}

/// Stands in for [`capture_thread_main`] with a test clip.
#[cfg(windows)]
fn injected_capture_main(
    mut samples: Vec<i16>,
    stop_flag: Arc<AtomicBool>,
    wake: Option<Arc<CaptureEvent>>,
    on_chunk: Box<dyn Fn(&[i16]) + Send + 'static>,
    on_level: Box<dyn Fn(f32) + Send + 'static>,
) -> Vec<i16> {
    let mic_fault = test_seams::mic_fault();
    let started = Instant::now();
    let mut sent = 0;
    loop {
        let stopping = stop_flag.load(Ordering::Acquire);
        let elapsed = started.elapsed();
        let due = test_seams::injected_samples_due(elapsed, stopping, samples.len(), mic_fault);
        while due - sent >= CHUNK_SAMPLES || (stopping && due > sent) {
            let chunk = &samples[sent..due.min(sent + CHUNK_SAMPLES)];
            on_level(yap_core::audio_utils::level(chunk));
            on_chunk(chunk);
            sent += chunk.len();
        }
        let disconnected =
            mic_fault == Some(Fault::MicDisconnect) && elapsed >= test_seams::MIC_FAULT_AFTER;
        if stopping || disconnected {
            break;
        }
        match &wake {
            Some(event) => event.wait(),
            None => thread::sleep(CAPTURE_POLL_INTERVAL),
        }
    }
    samples.truncate(sent);
    samples
}

#[cfg(windows)]
fn mute_default_render_endpoint() -> Result<Option<String>, String> {
    let _com = ComGuard::new()?;
    let enumerator = create_device_enumerator()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| format!("Failed to get default render endpoint: {e}"))?;
    let endpoint_id = unsafe {
        let pwstr = device
            .GetId()
            .map_err(|e| format!("Failed to get render endpoint ID: {e}"))?;
        pwstr_to_string_and_free(pwstr)
    };

    let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Failed to activate IAudioEndpointVolume: {e}"))?;

    let already_muted = unsafe { volume.GetMute() }
        .map_err(|e| format!("Failed to query mute state: {e}"))?
        .as_bool();
    if already_muted {
        return Ok(None);
    }

    unsafe { volume.SetMute(true, std::ptr::null()) }
        .map_err(|e| format!("Failed to mute render endpoint: {e}"))?;

    Ok(Some(endpoint_id))
}

#[cfg(windows)]
fn unmute_render_endpoint(endpoint_id: &str) -> Result<(), String> {
    let _com = ComGuard::new()?;
    let enumerator = create_device_enumerator()?;

    let device = if !endpoint_id.is_empty() {
        let wide = to_wide_null(endpoint_id);
        unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }
            .or_else(|_| unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) })
    } else {
        unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
    }
    .map_err(|e| format!("Failed to open render endpoint for restore: {e}"))?;

    let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Failed to activate IAudioEndpointVolume on restore: {e}"))?;

    unsafe { volume.SetMute(false, std::ptr::null()) }
        .map_err(|e| format!("Failed to unmute render endpoint: {e}"))
}

// ---------------------------------------------------------------------------
// Unit tests (cross-platform DSP & device selection logic)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_downsamples_48k_to_16k_across_packets() {
        let mut resampler = LinearResampler::new(48_000, 16_000);
        // 480 samples at 48 kHz = 10 ms => ~160 samples at 16 kHz.
        let mut out = Vec::new();
        for chunk_idx in 0..10 {
            let packet: Vec<f32> = (0..480)
                .map(|i| {
                    let t = (chunk_idx * 480 + i) as f32 / 48_000.0;
                    (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5
                })
                .collect();
            resampler.push(&packet, &mut out);
        }
        // 4800 input samples / 3 = 1600 output samples (within 1 sample due to boundary lookahead).
        assert!((out.len() as isize - 1600).abs() <= 1, "got {} samples", out.len());
        let peak = out.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 15_000 && peak < 17_500, "unexpected peak {peak}");
    }

    #[test]
    fn resampler_44100_to_16000_length_is_accurate() {
        let mut resampler = LinearResampler::new(44_100, 16_000);
        let input = vec![0.25f32; 44_100]; // 1.0 second
        let mut out = Vec::new();
        for chunk in input.chunks(441) {
            resampler.push(chunk, &mut out);
        }
        assert!((out.len() as isize - 16_000).abs() <= 2, "got {} samples", out.len());
        assert!(out.iter().all(|&s| (s - 8192).abs() <= 2));
    }

    #[test]
    fn decode_stereo_f32_and_i16_downmixes_to_mono() {
        // 2 stereo frames of f32: (0.5, -0.5) -> 0.0, (0.8, 0.2) -> 0.5
        let mut bytes = Vec::new();
        for v in [0.5f32, -0.5, 0.8, 0.2] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let fmt = CaptureFormat {
            sample_rate: 48_000,
            channels: 2,
            block_align: 8,
            sample_format: SampleFormat::F32,
        };
        let mut mono = Vec::new();
        decode_to_mono_f32(&bytes, 2, fmt, &mut mono);
        assert_eq!(mono.len(), 2);
        assert!(mono[0].abs() < 1e-6);
        assert!((mono[1] - 0.5).abs() < 1e-6);

        // 1 stereo frame of i16: (16384, 16384) -> 0.5
        let mut i16_bytes = Vec::new();
        i16_bytes.extend_from_slice(&16_384i16.to_le_bytes());
        i16_bytes.extend_from_slice(&16_384i16.to_le_bytes());
        let fmt16 = CaptureFormat {
            sample_rate: 16_000,
            channels: 2,
            block_align: 4,
            sample_format: SampleFormat::I16,
        };
        decode_to_mono_f32(&i16_bytes, 1, fmt16, &mut mono);
        assert_eq!(mono.len(), 1);
        assert!((mono[0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn device_sorting_and_pinning_prefers_default_then_alpha() {
        let mut list = vec![
            AudioInputDevice {
                id: "z".into(),
                name: "USB Yeti".into(),
                is_default: false,
            },
            AudioInputDevice {
                id: "a".into(),
                name: "Array Mic".into(),
                is_default: false,
            },
            AudioInputDevice {
                id: "d".into(),
                name: "Realtek Mic".into(),
                is_default: true,
            },
        ];
        sort_devices(&mut list);
        assert_eq!(list[0].id, "d");
        assert_eq!(list[1].id, "a");
        assert_eq!(list[2].id, "z");

        assert_eq!(select_active_device(&list, None).unwrap().id, "d");
        assert_eq!(select_active_device(&list, Some("z")).unwrap().id, "z");
        assert_eq!(select_active_device(&list, Some("missing")).unwrap().id, "d");
    }

    #[test]
    fn resampler_16k_passthrough_and_96k_downsampling() {
        let mut passthrough = LinearResampler::new(16_000, 16_000);
        let mut out = Vec::new();
        passthrough.push(&[0.0, 0.5, -0.5, 1.0, -1.0], &mut out);
        assert_eq!(out, vec![0, 16_384, -16_384, 32_767, -32_767]);

        let mut ds = LinearResampler::new(96_000, 16_000);
        let mut out96 = Vec::new();
        let input = vec![-0.5f32; 9_600]; // 100 ms @ 96 kHz => 1600 @ 16 kHz
        for chunk in input.chunks(960) {
            ds.push(chunk, &mut out96);
        }
        assert!((out96.len() as isize - 1_600).abs() <= 1);
        assert!(out96.iter().all(|&s| (s + 16_384).abs() <= 2));
    }

    #[test]
    fn only_compressed_recordings_are_decoded_for_playback() {
        let samples: Vec<i16> = (0..3_200).map(|i| ((i % 100) * 80) as i16).collect();
        let path = std::env::temp_dir().join(format!("yap-win-test-{}.wav", std::process::id()));

        std::fs::write(&path, yap_core::audio_utils::encode_wav(&samples, 16_000)).unwrap();
        assert!(decode_compressed_wav(&path).is_none(), "PCM plays from disk");

        std::fs::write(
            &path,
            yap_core::audio_utils::encode_ima_adpcm_wav(&samples, 16_000),
        )
        .unwrap();
        let pcm = decode_compressed_wav(&path).unwrap();
        assert_eq!(pcm.len(), 44 + samples.len() * 2);
        assert_eq!(pcm[20..22], [0x01, 0x00], "decoded to PCM");

        std::fs::write(&path, b"RIFF").unwrap();
        assert!(decode_compressed_wav(&path).is_none(), "truncated file");
        std::fs::remove_file(&path).unwrap();
        assert!(decode_compressed_wav(&path).is_none(), "missing file");
    }

    #[test]
    fn bytes_to_aligned_u16_preserves_wav_bytes() {
        let wav = b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec();
        let aligned = bytes_to_aligned_u16(wav.clone());
        let raw = unsafe {
            std::slice::from_raw_parts(aligned.as_ptr() as *const u8, wav.len())
        };
        assert_eq!(raw, wav.as_slice());
    }
}
