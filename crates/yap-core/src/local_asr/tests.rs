use super::*;
use std::{io::Read, net::TcpListener, time::Duration};
use TranscriptionModelId::{Cloud, CohereTranscribe2Nano, ParakeetUltra, ParakeetV2, ParakeetV3};

#[test]
fn model_ids_match_the_macos_app_and_round_trip() {
    for id in TranscriptionModelId::ALL {
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{}\"", id.as_str()));
        assert_eq!(
            serde_json::from_str::<TranscriptionModelId>(&json).unwrap(),
            id
        );
        assert_eq!(TranscriptionModelId::from_id(id.as_str()), Some(id));
    }
    assert_eq!(
        serde_json::from_str::<TranscriptionModelId>("\"apple-speech\"").unwrap(),
        Cloud
    );
    assert_eq!(TranscriptionModelId::from_id("cohere-transcribe-2"), None);
}

#[test]
fn catalog_is_consistent() {
    assert!(descriptor(Cloud).is_none());
    assert_eq!(MODELS.iter().filter(|model| model.recommended).count(), 1);
    assert_eq!(MODELS[0].id, ParakeetUltra);
    assert!(MODELS[0].recommended);
    for id in TranscriptionModelId::ALL.into_iter().skip(1) {
        let model = descriptor(id).unwrap();
        let bytes: u64 = model.files.iter().map(|file| file.expected_bytes).sum();
        assert_eq!(model.approx_bytes, bytes, "{id}");
        assert_eq!(
            model.size_label,
            format!("{} MB", (bytes as f64 / 1e6).round()),
            "{id}"
        );
        for file in model.files {
            assert!(file.url.starts_with("https://huggingface.co/"));
            assert!(file.url.ends_with(&format!("/{}", file.filename)));
        }
    }
    assert_eq!(Cloud.cleanup_asr(), Asr::Qwen3);
    assert_eq!(CohereTranscribe2Nano.cleanup_asr(), Asr::Qwen3);
    assert_eq!(ParakeetV2.cleanup_asr(), Asr::Parakeet);
}

#[test]
fn on_device_choices_never_reach_the_cloud() {
    for primary in TranscriptionModelId::ALL.into_iter().skip(1) {
        for fallback in [None, Some(Cloud), Some(ParakeetV3)] {
            for enabled in [true, false] {
                for ready in [true, false] {
                    let plan = TranscriptionPlan::resolve(primary, enabled, fallback, |_| ready);
                    assert_eq!(plan.primary, primary);
                    assert_eq!(plan.fallback, None);
                    assert_eq!(plan.missing_primary, (!ready).then_some(primary));
                    assert!(!plan.uses_cloud());
                }
            }
        }
    }
}

#[test]
fn cloud_falls_back_only_to_a_ready_on_device_model() {
    let fallback = |enabled, model, ready: &[TranscriptionModelId]| {
        let plan = TranscriptionPlan::resolve(Cloud, enabled, model, |id| ready.contains(&id));
        assert!(plan.uses_cloud() && plan.missing_primary.is_none());
        plan.fallback
    };
    assert_eq!(
        fallback(true, Some(ParakeetV3), &[ParakeetV3]),
        Some(ParakeetV3)
    );
    assert_eq!(fallback(true, Some(ParakeetV3), &[ParakeetV2]), None);
    assert_eq!(fallback(false, Some(ParakeetV3), &[ParakeetV3]), None);
    assert_eq!(fallback(true, Some(Cloud), &[Cloud]), None);
    assert_eq!(fallback(true, None, &[ParakeetV3]), None);
}

#[test]
fn a_model_counts_as_downloaded_once_every_file_is_there() {
    let data = tempfile::tempdir().unwrap();
    let dir = model_dir(data.path(), ParakeetV3);
    assert_eq!(dir, data.path().join("models/parakeet-v3"));
    assert!(!is_downloaded(data.path(), ParakeetV3));
    assert_eq!(installed_bytes(data.path(), ParakeetV3), 0);

    fs::create_dir_all(&dir).unwrap();
    for file in descriptor(ParakeetV3).unwrap().files {
        assert!(!is_downloaded(data.path(), ParakeetV3));
        fs::write(dir.join(file.filename), "").unwrap();
        assert!(!is_downloaded(data.path(), ParakeetV3), "empty file");
        fs::write(dir.join(file.filename), "abc").unwrap();
    }
    assert!(is_downloaded(data.path(), ParakeetV3));
    assert_eq!(installed_bytes(data.path(), ParakeetV3), 15);
    assert!(!is_downloaded(data.path(), ParakeetV2));

    delete_model(data.path(), ParakeetV3).unwrap();
    assert!(!dir.exists());
    delete_model(data.path(), ParakeetV3).unwrap();
    delete_model(data.path(), Cloud).unwrap();
}

#[test]
fn transcribing_without_the_model_is_a_clear_error() {
    let data = tempfile::tempdir().unwrap();
    let error = transcribe_samples(data.path(), ParakeetUltra, &[0; 100]).unwrap_err();
    assert!(matches!(error, AsrError::NotDownloaded(ParakeetUltra)));
    assert_eq!(error.to_string(), "Parakeet Ultra isn't downloaded");
    assert!(matches!(
        transcribe_samples(data.path(), Cloud, &[0; 100]),
        Err(AsrError::NotOnDevice)
    ));
}

/// Serves `/ok` (3000 bytes), `/stall` (part of a body, then nothing) and 404 for anything else.
fn server() -> &'static str {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                let mut request = [0; 2048];
                let length = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..length]).into_owned();
                let head = |status: &str| {
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Length: 3000\r\nConnection: close\r\n\r\n"
                    )
                };
                if request.starts_with("GET /ok") {
                    stream.write_all(head("200 OK").as_bytes()).unwrap();
                    stream.write_all(&[7; 3000]).unwrap();
                } else if request.starts_with("GET /stall") {
                    stream.write_all(head("200 OK").as_bytes()).unwrap();
                    stream.write_all(&[7; 1000]).unwrap();
                    std::thread::sleep(Duration::from_secs(20));
                } else {
                    let missing =
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(missing.as_bytes()).unwrap();
                }
            });
        }
    });
    base.leak()
}

fn file(base: &str, filename: &'static str, path: &str) -> ModelFile {
    ModelFile {
        filename,
        url: format!("{base}/{path}").leak(),
        expected_bytes: 3000,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn downloads_stream_to_disk_with_progress() {
    let base = server();
    let dir = tempfile::tempdir().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let files = [file(base, "a", "ok"), file(base, "b", "ok")];
    fetch_files(&files, dir.path(), &AtomicBool::new(false), &move |done| {
        log.lock().unwrap().push(done);
    })
    .unwrap();
    assert_eq!(names(dir.path()), ["a", "b"]);
    assert_eq!(fs::read(dir.path().join("b")).unwrap(), [7; 3000]);
    let seen = seen.lock().unwrap();
    assert_eq!((seen[0], *seen.last().unwrap()), (0.0, 1.0));
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
}

#[test]
fn a_failed_download_keeps_finished_files_for_the_next_try() {
    let base = server();
    let dir = tempfile::tempdir().unwrap();
    let idle = AtomicBool::new(false);
    let broken = [file(base, "a", "ok"), file(base, "b", "gone")];
    let error = fetch_files(&broken, dir.path(), &idle, &|_| {}).unwrap_err();
    assert!(matches!(error, AsrError::Network(_)), "{error}");
    assert_eq!(names(dir.path()), ["a"]);
    // "a" is complete, so its now broken address isn't used.
    let retry = [file(base, "a", "gone"), file(base, "b", "ok")];
    fetch_files(&retry, dir.path(), &idle, &|_| {}).unwrap();
    assert_eq!(names(dir.path()), ["a", "b"]);
}

#[test]
fn cancelling_a_stalled_download_is_prompt_and_removes_the_part_file() {
    let base = server();
    let dir = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let part = dir.path().join("a.part");
    std::thread::spawn({
        let (cancel, part) = (Arc::clone(&cancel), part.clone());
        move || {
            while !part.exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Relaxed);
        }
    });
    let start = Instant::now();
    let result = fetch_files(&[file(base, "a", "stall")], dir.path(), &cancel, &|_| {});
    assert!(matches!(result, Err(AsrError::Cancelled)));
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(names(dir.path()).is_empty());
}

#[test]
fn a_cancelled_model_download_leaves_no_folder() {
    let data = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(true));
    let result = download_model(data.path(), ParakeetV3, cancel, |_, _| {});
    assert!(matches!(result, Err(AsrError::Cancelled)));
    assert!(!model_dir(data.path(), ParakeetV3).exists());
}

#[test]
fn a_model_downloads_once_at_a_time() {
    let data = tempfile::tempdir().unwrap();
    let dir = model_dir(data.path(), ParakeetV3);
    let active = ActiveDownload::start(&dir).unwrap();
    let again = download_model(data.path(), ParakeetV3, Arc::default(), |_, _| {});
    assert!(matches!(
        again,
        Err(AsrError::AlreadyDownloading(ParakeetV3))
    ));
    assert_eq!(
        delete_model(data.path(), ParakeetV3).unwrap_err().kind(),
        io::ErrorKind::ResourceBusy
    );
    drop(active);
    assert!(ActiveDownload::start(&dir).is_some());
}

/// Runs whichever real models are in `$YAP_ASR_TEST_DIR/models/<id>/` on
/// `$YAP_ASR_TEST_DIR/audio/jfk.wav`, the 16 kHz sample from whisper.cpp.
#[test]
fn real_models() {
    let Some(data) = std::env::var_os("YAP_ASR_TEST_DIR").map(PathBuf::from) else {
        return;
    };
    let wav = fs::read(data.join("audio/jfk.wav")).unwrap();
    let start = wav.windows(4).position(|tag| tag == b"data").unwrap() + 8;
    let speech = crate::audio_utils::pcm_le_bytes_to_i16(&wav[start..]);
    let expected = "And so, my fellow Americans, ask not what your country can do for you, ask what you can do for your country.";
    let mut tested = 0;
    for model in MODELS.iter().filter(|model| is_downloaded(&data, model.id)) {
        let id = model.id;
        assert_eq!(
            transcribe_samples(&data, id, &speech).unwrap(),
            expected,
            "{id}"
        );
        // 44 s goes through in pieces.
        let long = transcribe_samples(&data, id, &speech.repeat(4)).unwrap();
        assert_eq!(long.matches("fellow Americans").count(), 4, "{id}: {long}");
        // Shorter than one frame.
        transcribe_samples(&data, id, &speech[..50]).unwrap();
        assert_eq!(transcribe_samples(&data, id, &[]).unwrap(), "");
        tested += 1;
    }
    assert!(tested > 0, "no models in {}", data.display());
    unload();
}
