//! Pins what `yap.exe` and `YapUI.exe` must agree on to the files in `windows/yap-ui/tests/golden`.
//! The `yap-ui` tests check the companion against the same files, so neither side can drift alone.
//!
//! After an intended change, rewrite them with
//! `YAP_UPDATE_GOLDEN=1 cargo test --manifest-path windows/Cargo.toml companion_contract`.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use yap_core::config::AppConfig;
use yap_core::fuzzy_search::fuzzy_match;
use yap_core::local_asr::TranscriptionModelId;

use crate::downloads::ModelDownloads;
use crate::ui_proto::{
    map_models, ClientMsg, IpcDevice, IpcHistoryEntry, IpcUpdateState, ServerMsg, StateSnapshot,
};

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../yap-ui/tests/golden").join(name)
}

/// Compares as JSON, so line endings and formatting don't matter.
fn check(name: &str, actual: &Value) {
    let path = golden(name);
    if std::env::var_os("YAP_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, format!("{actual:#}\n")).unwrap();
    }
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(
        *actual == expected,
        "{name} no longer matches; see the top of companion_contract.rs"
    );
}

#[test]
fn state_snapshot() {
    let config = AppConfig {
        has_completed_onboarding: true,
        transcription_model: TranscriptionModelId::ParakeetV3,
        fallback_model: Some(TranscriptionModelId::ParakeetV2),
        ..AppConfig::default()
    };
    let mut downloads = ModelDownloads::default();
    let v3 = downloads.entry(TranscriptionModelId::ParakeetV3);
    v3.start(true);
    v3.set_progress(0.5, false);
    // Folders depend on the platform's path separator.
    let mut models = serde_json::to_value(map_models(Path::new("data"), &downloads)).unwrap();
    for model in models.as_array_mut().unwrap() {
        model["folder_path"] = json!("folder");
    }

    let message = ServerMsg::State(StateSnapshot {
        config: &config,
        cleanup_status: "downloading",
        cleanup_state: "downloading",
        cleanup_progress: 0.25,
        cleanup_error: None,
        cleanup_folder_path: "folder".into(),
        models: Vec::new(),
        launch_at_login: true,
        version: "1.2.3",
        devices: vec![IpcDevice {
            id: "mic-1",
            name: "Desk mic",
            is_default: true,
        }],
        history: Some(vec![IpcHistoryEntry {
            id: "2026-10-06_14-03-22",
            text: "naïve 日本語 😀",
            audio_path: "clip.wav".into(),
            has_audio: true,
            date_key: "2026-10-06",
            time_string: "14:03".into(),
            day_name: "Today".into(),
        }]),
        playing_id: Some("2026-10-06_14-03-22"),
        update_state: IpcUpdateState::Available {
            version: "9.9.9",
            html_url: "https://example.com",
            notes: "notes",
        },
    });
    let mut message: Value = serde_json::from_str(&message.to_line().unwrap()).unwrap();
    message["models"] = models;
    check("state.json", &message);
}

/// The C# tests check that the companion sends exactly these lines.
#[test]
fn every_message_from_the_companion_parses() {
    let text = std::fs::read_to_string(golden("client_messages.json")).unwrap();
    let messages: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(messages.len() >= 18, "{}", messages.len());
    for message in messages {
        let parsed = serde_json::from_value::<ClientMsg>(message.clone());
        assert!(parsed.is_ok(), "{message}: {parsed:?}");
    }
}

/// Small deterministic generator, so the cases stay the same.
fn random(seed: &mut u64, below: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % below as u64) as usize
}

#[test]
fn fuzzy_search() {
    let mut cases: Vec<(String, String)> = [
        ("prox", "The proxy selects this account"),
        ("gh pr", "Open the GitHub PR now"),
        ("xyz", "proxy"),
        ("", "anything"),
        ("run", "a brunch and run"),
        ("shorcut", "set the shortcut for it"),
        ("caf", "👍 Café"),
        ("é", "cafe"),
        ("istanbul", "Trip to İstanbul"),
        ("会議は", "明日の会議は何時"),
        ("👍", "ok 👍 done"),
        ("नमस्ते", "अरे नमस्ते दोस्त"),
        ("b", "a\r\nb"),
        ("dply", "And then deploy it."),
        ("wensday", "Let's meet on Wednesday."),
    ]
    .map(|(query, text)| (query.to_string(), text.to_string()))
    .to_vec();
    let alphabet: Vec<char> = "aabcdeAB  .-/x1é".chars().collect();
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    let mut matched = 0;
    while matched < 400 {
        let mut string = |max: usize| -> String {
            let length = 1 + random(&mut seed, max);
            (0..length)
                .map(|_| alphabet[random(&mut seed, alphabet.len())])
                .collect()
        };
        let case = (string(6), string(40));
        // Mostly matches, since two implementations can agree on "no match" by accident.
        let hit = fuzzy_match(&case.0, &case.1).is_some();
        matched += usize::from(hit);
        if hit || cases.len() % 5 == 0 {
            cases.push(case);
        }
    }
    let cases: Vec<Value> = cases
        .iter()
        .map(|(query, text)| {
            let found = fuzzy_match(query, text);
            json!({
                "query": query,
                "text": text,
                "score": found.as_ref().map(|m| m.score),
                "ranges": found.map(|m| {
                    m.utf16_ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()
                }),
            })
        })
        .collect();
    check("fuzzy_search.json", &Value::Array(cases));
}
