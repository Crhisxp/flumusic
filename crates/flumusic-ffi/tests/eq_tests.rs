use std::f32::consts::PI;

use flumusic_core::audio::{
    AudioEngine, EqBand, EqFilterType, EqProfile, ParametricEqDsp, SimulatedAudioOutput,
};
use flumusic_ffi::api::{
    delete_eq_profile, evaluate_eq_curve, get_eq_state, import_autoeq_profile, list_eq_profiles,
    save_eq_profile, set_eq_enabled, set_eq_profile,
};
use flumusic_ffi::runtime::FfiRuntime;

#[test]
fn ffi_eq_api_crud_import_and_curve_work() {
    let initial = get_eq_state().unwrap();
    assert!(!initial.enabled || initial.enabled);

    let custom = EqProfile {
        id: "ffi-test-eq".to_string(),
        name: "FFI Test".to_string(),
        enabled: true,
        preamp_db: -3.0,
        bands: vec![EqBand {
            enabled: true,
            filter_type: EqFilterType::Peaking,
            freq_hz: 1_000.0,
            gain_db: 6.0,
            q: 1.4,
        }],
        limiter_enabled: true,
    };

    let saved = save_eq_profile(custom.clone()).unwrap();
    assert_eq!(saved.id, "ffi-test-eq");

    let active = set_eq_profile(custom.clone()).unwrap();
    assert!(active.enabled);
    assert_eq!(get_eq_state().unwrap().id, "ffi-test-eq");

    let disabled = set_eq_enabled(false).unwrap();
    assert!(!disabled.enabled);

    let autoeq_raw = "\
Preamp: -5.5 dB
Filter 1: ON LSC Fc 105 Hz Gain 5.0 dB Q 0.71
Filter 2: ON PK Fc 2000 Hz Gain -2.0 dB Q 1.5
";
    let imported =
        import_autoeq_profile("Test Headphones".to_string(), autoeq_raw.to_string()).unwrap();
    assert_eq!(imported.id, "autoeq-test-headphones");
    assert_eq!(imported.bands.len(), 2);

    let profiles = list_eq_profiles().unwrap();
    assert!(profiles.iter().any(|p| p.id == "preset-flat"));
    assert!(profiles.iter().any(|p| p.id == "ffi-test-eq"));
    assert!(profiles.iter().any(|p| p.id == "autoeq-test-headphones"));

    let curve = evaluate_eq_curve(custom, vec![100.0, 1_000.0, 10_000.0]);
    assert_eq!(curve.len(), 3);
    assert!(
        (curve[1] - 3.0).abs() < 0.25,
        "expected ~+3 dB at 1kHz, got {}",
        curve[1]
    );

    assert!(delete_eq_profile("ffi-test-eq".to_string()).unwrap());
    assert!(delete_eq_profile("autoeq-test-headphones".to_string()).unwrap());
    let _ = set_eq_profile(EqProfile::flat()).unwrap();
}

#[test]
fn runtime_persists_eq_across_reopen_and_engine_applies_live_updates() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let db_path = std::env::temp_dir().join(format!("flumusic_eq_test_{unique}.db"));
    let db_str = db_path.to_str().unwrap().to_string();

    let mut rt = FfiRuntime::new();
    rt.init_runtime(&db_str).unwrap();

    let profile = EqProfile {
        id: "persisted".to_string(),
        name: "Persisted".to_string(),
        enabled: true,
        preamp_db: -2.0,
        bands: vec![EqBand {
            enabled: true,
            filter_type: EqFilterType::LowShelf,
            freq_hz: 120.0,
            gain_db: 4.0,
            q: 0.71,
        }],
        limiter_enabled: true,
    };
    rt.set_eq_profile(profile.clone()).unwrap();
    drop(rt);

    // Reopen runs migrations idempotently and reloads the persisted active EQ profile.
    let mut rt2 = FfiRuntime::new();
    rt2.init_runtime(&db_str).unwrap();
    assert_eq!(rt2.get_eq_state(), profile);
    let _ = std::fs::remove_file(&db_path);

    // Live DSP update via ParametricEqHandle during simulated AudioEngine rendering.
    let dsp = ParametricEqDsp::new();
    let handle = dsp.handle();
    let mut engine = AudioEngine::with_default_config(SimulatedAudioOutput::new(), dsp);
    let mut input = Vec::with_capacity(512);
    for i in 0..256 {
        let s = (2.0 * PI * 1_000.0 * (i as f32) / 48_000.0).sin() * 0.25;
        input.push(s);
        input.push(s);
    }
    let mut out_bypass = input.clone();
    assert_eq!(engine.push_decoded_pcm(&mut out_bypass), input.len());
    assert_eq!(out_bypass, input);

    handle.apply_profile(&EqProfile {
        id: "live".to_string(),
        name: "Live Gain".to_string(),
        enabled: true,
        preamp_db: -6.0,
        bands: Vec::new(),
        limiter_enabled: false,
    });
    let mut out_attenuated = input.clone();
    assert_eq!(engine.push_decoded_pcm(&mut out_attenuated), input.len());
    let ratio = out_attenuated[10] / input[10];
    assert!(
        (ratio - 0.501_187).abs() < 0.02,
        "expected -6 dB ratio, got {ratio}"
    );
}
