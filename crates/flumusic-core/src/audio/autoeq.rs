use crate::domain::DomainError;

use super::dsp::{
    EqBand, EqFilterType, EqProfile, EQ_MAX_FREQ_HZ, EQ_MAX_GAIN_DB, EQ_MAX_PREAMP_DB, EQ_MAX_Q,
    EQ_MIN_FREQ_HZ, EQ_MIN_GAIN_DB, EQ_MIN_PREAMP_DB, EQ_MIN_Q, MAX_EQ_BANDS,
};

fn parse_error(detail: impl Into<String>) -> DomainError {
    DomainError::InternalInvariantViolation {
        detail: detail.into(),
        recoverable: true,
    }
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "imported".to_string()
    } else {
        slug
    }
}

fn parse_filter_type(token: &str) -> Option<EqFilterType> {
    match token.to_ascii_uppercase().as_str() {
        "PK" => Some(EqFilterType::Peaking),
        "LS" | "LSC" => Some(EqFilterType::LowShelf),
        "HS" | "HSC" => Some(EqFilterType::HighShelf),
        "LP" | "LPQ" => Some(EqFilterType::LowPass),
        "HP" | "HPQ" => Some(EqFilterType::HighPass),
        _ => None,
    }
}

fn parse_checked_f32(raw: &str, label: &str, min: f32, max: f32) -> Result<f32, DomainError> {
    let value = raw
        .parse::<f32>()
        .map_err(|_| parse_error(format!("invalid {label} value '{raw}'")))?;
    if !value.is_finite() || value < min || value > max {
        return Err(parse_error(format!(
            "{label} value {value} out of allowed range {min}..={max}"
        )));
    }
    Ok(value)
}

fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(idx) => line.get(..idx).unwrap_or(""),
        None => line,
    }
    .trim()
}

fn parse_preamp_line(rhs: &str) -> Result<f32, DomainError> {
    let token = rhs
        .split_whitespace()
        .next()
        .ok_or_else(|| parse_error("missing Preamp dB value"))?;
    parse_checked_f32(token, "preamp_db", EQ_MIN_PREAMP_DB, EQ_MAX_PREAMP_DB)
}

fn parse_filter_line(rhs: &str) -> Result<EqBand, DomainError> {
    let tokens: Vec<&str> = rhs.split_whitespace().collect();
    let enabled_tok = tokens
        .first()
        .ok_or_else(|| parse_error("missing filter state (ON/OFF)"))?;
    let enabled = match enabled_tok.to_ascii_uppercase().as_str() {
        "ON" => true,
        "OFF" => false,
        other => return Err(parse_error(format!("invalid filter state '{other}'"))),
    };

    let type_tok = tokens
        .get(1)
        .ok_or_else(|| parse_error("missing filter type"))?;
    let filter_type = parse_filter_type(type_tok)
        .ok_or_else(|| parse_error(format!("unsupported filter type '{type_tok}'")))?;

    let mut freq_hz: Option<f32> = None;
    let mut gain_db: Option<f32> = None;
    let mut q: Option<f32> = None;

    let mut idx = 2usize;
    while let Some(key) = tokens.get(idx) {
        match key.to_ascii_uppercase().as_str() {
            "FC" => {
                let raw = tokens
                    .get(idx + 1)
                    .ok_or_else(|| parse_error("missing frequency value after Fc"))?;
                freq_hz = Some(parse_checked_f32(
                    raw,
                    "freq_hz",
                    EQ_MIN_FREQ_HZ,
                    EQ_MAX_FREQ_HZ,
                )?);
                idx += 2;
                if tokens
                    .get(idx)
                    .is_some_and(|u| u.eq_ignore_ascii_case("HZ"))
                {
                    idx += 1;
                }
            }
            "GAIN" => {
                let raw = tokens
                    .get(idx + 1)
                    .ok_or_else(|| parse_error("missing gain value after Gain"))?;
                gain_db = Some(parse_checked_f32(
                    raw,
                    "gain_db",
                    EQ_MIN_GAIN_DB,
                    EQ_MAX_GAIN_DB,
                )?);
                idx += 2;
                if tokens
                    .get(idx)
                    .is_some_and(|u| u.eq_ignore_ascii_case("DB"))
                {
                    idx += 1;
                }
            }
            "Q" => {
                let raw = tokens
                    .get(idx + 1)
                    .ok_or_else(|| parse_error("missing Q value after Q"))?;
                q = Some(parse_checked_f32(raw, "q", EQ_MIN_Q, EQ_MAX_Q)?);
                idx += 2;
            }
            other => {
                return Err(parse_error(format!(
                    "unexpected token '{other}' in filter line"
                )));
            }
        }
    }

    let freq_hz = freq_hz.ok_or_else(|| parse_error("missing Fc frequency in filter line"))?;
    let gain_db = match gain_db {
        Some(g) => g,
        None if matches!(filter_type, EqFilterType::LowPass | EqFilterType::HighPass) => 0.0,
        None => return Err(parse_error("missing Gain value in filter line")),
    };
    let q = match q {
        Some(val) => val,
        None if !matches!(filter_type, EqFilterType::Peaking) => 0.707,
        None => return Err(parse_error("missing Q value in peaking filter line")),
    };

    Ok(EqBand {
        enabled,
        filter_type,
        freq_hz,
        gain_db,
        q,
    })
}

/// Parses an AutoEq / oratory1990 / Equalizer APO text profile into an [`EqProfile`].
pub fn parse_autoeq_text(name: &str, text: &str) -> Result<EqProfile, DomainError> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() {
        return Err(parse_error("profile name must not be empty"));
    }

    let mut preamp_db = 0.0_f32;
    let mut bands = Vec::new();

    for (line_idx, raw_line) in text.lines().enumerate() {
        let line = strip_comment(raw_line);
        if line.is_empty() {
            continue;
        }

        let Some((lhs, rhs)) = line.split_once(':') else {
            return Err(parse_error(format!(
                "line {}: expected 'Key: Value' format",
                line_idx + 1
            )));
        };

        let key = lhs.trim().to_ascii_uppercase();
        if key == "PREAMP" {
            preamp_db = parse_preamp_line(rhs.trim())
                .map_err(|err| parse_error(format!("line {}: {err}", line_idx + 1)))?;
        } else if key.starts_with("FILTER") {
            if bands.len() >= MAX_EQ_BANDS {
                return Err(parse_error(format!(
                    "line {}: exceeds maximum of {MAX_EQ_BANDS} EQ bands",
                    line_idx + 1
                )));
            }
            let band = parse_filter_line(rhs.trim())
                .map_err(|err| parse_error(format!("line {}: {err}", line_idx + 1)))?;
            bands.push(band);
        } else {
            return Err(parse_error(format!(
                "line {}: unrecognized directive '{}'",
                line_idx + 1,
                lhs.trim()
            )));
        }
    }

    if bands.is_empty() {
        return Err(parse_error("AutoEq profile contains no filter bands"));
    }

    Ok(EqProfile {
        id: format!("autoeq-{}", slugify(trimmed_name)),
        name: trimmed_name.to_string(),
        enabled: true,
        preamp_db,
        bands,
        limiter_enabled: true,
    })
}

/// Returns the built-in factory equalizer presets.
pub fn builtin_eq_presets() -> Vec<EqProfile> {
    vec![
        EqProfile::flat(),
        EqProfile {
            id: "preset-bass-boost".to_string(),
            name: "Bass Boost".to_string(),
            enabled: true,
            preamp_db: -4.0,
            bands: vec![
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::LowShelf,
                    freq_hz: 90.0,
                    gain_db: 4.5,
                    q: 0.71,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 250.0,
                    gain_db: 1.5,
                    q: 1.2,
                },
            ],
            limiter_enabled: true,
        },
        EqProfile {
            id: "preset-vocal-clarity".to_string(),
            name: "Vocal Clarity".to_string(),
            enabled: true,
            preamp_db: -2.5,
            bands: vec![
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 220.0,
                    gain_db: -1.5,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 2_800.0,
                    gain_db: 2.5,
                    q: 1.4,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighShelf,
                    freq_hz: 7_500.0,
                    gain_db: 1.0,
                    q: 0.71,
                },
            ],
            limiter_enabled: true,
        },
        EqProfile {
            id: "preset-treble-sparkle".to_string(),
            name: "Treble Sparkle".to_string(),
            enabled: true,
            preamp_db: -3.5,
            bands: vec![
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 5_000.0,
                    gain_db: 2.0,
                    q: 1.2,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighShelf,
                    freq_hz: 10_000.0,
                    gain_db: 3.5,
                    q: 0.71,
                },
            ],
            limiter_enabled: true,
        },
        EqProfile {
            id: "preset-harman-warm".to_string(),
            name: "Harman-style Warm".to_string(),
            enabled: true,
            preamp_db: -5.0,
            bands: vec![
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::LowShelf,
                    freq_hz: 105.0,
                    gain_db: 5.0,
                    q: 0.71,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 260.0,
                    gain_db: -1.2,
                    q: 1.1,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 3_000.0,
                    gain_db: 1.8,
                    q: 1.6,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighShelf,
                    freq_hz: 8_500.0,
                    gain_db: -1.0,
                    q: 0.71,
                },
            ],
            limiter_enabled: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_oratory_autoeq_profile() {
        let raw = r#"
# oratory1990 style preset
Preamp: -6.2 dB

Filter 1:  ON   LSC   Fc 105 Hz  Gain 5.5 dB   Q 0.71
Filter 2: ON PK Fc 215 Hz Gain -2.4 dB Q 1.35 # warm cut
Filter 3: ON HSC Fc 10000 Hz Gain -1.5 dB Q 0.71
Filter 4: OFF PK Fc 3500 Hz Gain 2.0 dB Q 2.0
Filter 5: ON LPQ Fc 18000 Hz Q 0.707
Filter 6: ON HPQ Fc 30 Hz Q 0.707
"#;

        let profile = parse_autoeq_text("HD 650 (oratory1990)", raw).unwrap();
        assert_eq!(profile.id, "autoeq-hd-650-oratory1990");
        assert_eq!(profile.name, "HD 650 (oratory1990)");
        assert!(profile.enabled);
        assert!(profile.limiter_enabled);
        assert!((profile.preamp_db + 6.2).abs() < 1e-4);
        assert_eq!(profile.bands.len(), 6);

        assert_eq!(profile.bands[0].filter_type, EqFilterType::LowShelf);
        assert!(profile.bands[0].enabled);
        assert_eq!(profile.bands[1].filter_type, EqFilterType::Peaking);
        assert_eq!(profile.bands[2].filter_type, EqFilterType::HighShelf);
        assert!(!profile.bands[3].enabled);
        assert_eq!(profile.bands[4].filter_type, EqFilterType::LowPass);
        assert_eq!(profile.bands[4].gain_db, 0.0);
        assert_eq!(profile.bands[5].filter_type, EqFilterType::HighPass);
    }

    #[test]
    fn accepts_short_filter_aliases() {
        let raw = r#"
Preamp: -3.0 dB
Filter 1: ON LS Fc 100 Hz Gain 3.0 dB Q 0.71
Filter 2: ON HS Fc 8000 Hz Gain 2.0 dB Q 0.71
Filter 3: ON LP Fc 16000 Hz
Filter 4: ON HP Fc 25 Hz
"#;
        let profile = parse_autoeq_text("Aliases", raw).unwrap();
        assert_eq!(profile.bands.len(), 4);
        assert_eq!(profile.bands[0].filter_type, EqFilterType::LowShelf);
        assert_eq!(profile.bands[1].filter_type, EqFilterType::HighShelf);
        assert_eq!(profile.bands[2].filter_type, EqFilterType::LowPass);
        assert_eq!(profile.bands[3].filter_type, EqFilterType::HighPass);
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(parse_autoeq_text("   ", "Filter 1: ON PK Fc 1000 Hz Gain 1 dB Q 1").is_err());
        assert!(parse_autoeq_text("Empty", "# only comment\n\n").is_err());
        assert!(parse_autoeq_text("BadFmt", "not a directive").is_err());
        assert!(parse_autoeq_text("Unknown", "Foo: bar").is_err());
        assert!(parse_autoeq_text(
            "BadPreamp",
            "Preamp: 30 dB\nFilter 1: ON PK Fc 1000 Hz Gain 1 dB Q 1"
        )
        .is_err());
        assert!(
            parse_autoeq_text("BadState", "Filter 1: MAYBE PK Fc 1000 Hz Gain 1 dB Q 1").is_err()
        );
        assert!(
            parse_autoeq_text("BadType", "Filter 1: ON NOPE Fc 1000 Hz Gain 1 dB Q 1").is_err()
        );
        assert!(parse_autoeq_text("BadFreq", "Filter 1: ON PK Fc 5 Hz Gain 1 dB Q 1").is_err());
        assert!(parse_autoeq_text("BadGain", "Filter 1: ON PK Fc 1000 Hz Gain 50 dB Q 1").is_err());
        assert!(parse_autoeq_text("BadQ", "Filter 1: ON PK Fc 1000 Hz Gain 1 dB Q 50").is_err());
        assert!(parse_autoeq_text("BadTok", "Filter 1: ON PK Fc 1000 Hz BOGUS 1").is_err());
        assert!(parse_autoeq_text("NoGain", "Filter 1: ON PK Fc 1000 Hz Q 1").is_err());
        assert!(parse_autoeq_text("NoQ", "Filter 1: ON PK Fc 1000 Hz Gain 2 dB").is_err());

        let too_many: String = (1..=17)
            .map(|i| format!("Filter {i}: ON PK Fc 1000 Hz Gain 0 dB Q 1\n"))
            .collect();
        assert!(parse_autoeq_text("TooMany", &too_many).is_err());
    }

    #[test]
    fn builtin_presets_are_valid_and_distinct() {
        let presets = builtin_eq_presets();
        assert_eq!(presets.len(), 5);
        assert_eq!(presets[0].name, "Flat");
        assert!(!presets[0].enabled);
        assert!(presets
            .iter()
            .skip(1)
            .all(|p| p.enabled && !p.bands.is_empty()));
        assert_eq!(presets[1].name, "Bass Boost");
        assert_eq!(presets[2].name, "Vocal Clarity");
        assert_eq!(presets[3].name, "Treble Sparkle");
        assert_eq!(presets[4].name, "Harman-style Warm");
    }
}
