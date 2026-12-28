//! Satu tabel thinking per-model Google: level yang ditawarkan katalog
//! dan `thinkingConfig` yang dikirim ke wire berasal dari sini, jadi
//! keduanya tidak bisa berbeda.
//!
//! Sumber: Gemini thinking guide (aistudio.google.com/docs/thinking,
//! dibaca 2026-12-29) — Gemini 3/4 memakai `thinkingLevel` (bukan
//! `thinkingBudget`) dan tidak mendukung thinking-off penuh; Gemini 2.5
//! memakai `thinkingBudget`. Gemma sengaja tidak dikirimi
//! `thinkingConfig` sama sekali (keputusan ketat tahap ini; docs Gemma
//! hanya menyediakan toggle `thinkingLevel` high/minimal, budget
//! ditolak server).

use serde_json::{json, Value};

const ORDER: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh"];

enum Family {
    /// `thinkingLevel` dengan daftar level persis tabel docs.
    Level(&'static [&'static str]),
    /// `thinkingBudget` 2.5: (level ditawarkan, budget per level).
    Budget(&'static [(&'static str, u64)]),
    /// Tanpa `thinkingConfig`: Gemma dan model Google tak dikenal.
    None,
}

fn family(model: &str) -> Family {
    let m = model
        .strip_prefix("models/")
        .unwrap_or(model)
        .to_ascii_lowercase();
    if m.starts_with("gemma") {
        return Family::None;
    }
    // Satu-satunya entri image di tabel docs: nama persis, bukan pola.
    if m == "gemini-3.1-flash-lite-image" {
        return Family::Level(&["minimal", "high"]);
    }
    // Varian modalitas khusus (image/live/tts) di luar entri persis di
    // atas jangan ditebak dari substring flash/pro: levelnya terbukti
    // beda dari varian teks senama. Hanya Off, tanpa thinkingConfig.
    if m.split('-')
        .any(|seg| matches!(seg, "image" | "live" | "tts"))
    {
        return Family::None;
    }
    // Gemini 2.5: budget, rentang per varian.
    if m.starts_with("gemini-2.5-pro") {
        // Pro tidak bisa mematikan thinking (budget minimum 128).
        return Family::Budget(&[
            ("minimal", 128),
            ("low", 1_024),
            ("medium", 8_192),
            ("high", 24_576),
            ("xhigh", 32_768),
        ]);
    }
    if m.starts_with("gemini-2.5-flash") {
        // Flash dan Flash-Lite: 0 mematikan, maksimum 24.576.
        return Family::Budget(&[
            ("off", 0),
            ("minimal", 512),
            ("low", 1_024),
            ("medium", 8_192),
            ("high", 24_576),
        ]);
    }
    // Gemini 3/4: thinkingLevel, tanpa Off.
    if m.starts_with("gemini-3") || m.starts_with("gemini-4") || m == "gemini-helium" {
        if m == "gemini-3-pro-preview" {
            return Family::Level(&["low", "high"]);
        }
        if m.contains("-pro") || m.starts_with("gemini-3.8") || m.starts_with("gemini-3.7") {
            return Family::Level(&["low", "medium", "high"]);
        }
        if m.contains("neon") || m.contains("hydrogen") {
            return Family::Level(&["low", "medium", "high", "xhigh"]);
        }
        if m == "gemini-helium" {
            return Family::Level(&["minimal", "low", "medium", "high", "xhigh"]);
        }
        if m.contains("carbon") {
            return Family::Level(&["low", "medium", "high"]);
        }
        if m.contains("flash") {
            return Family::Level(&["minimal", "low", "medium", "high"]);
        }
        // Varian Gemini 3/4 tak dikenal (image/live/dll): jangan tebak.
        return Family::None;
    }
    Family::None
}

/// Level yang boleh ditawarkan untuk model Google ini, urut naik.
/// `None` berarti model ini di luar tabel (bukan keluarga Google yang
/// dikenal) — pemanggil memakai aturan generiknya.
pub fn google_thinking_levels(model: &str) -> Option<Vec<&'static str>> {
    let m = model
        .strip_prefix("models/")
        .unwrap_or(model)
        .to_ascii_lowercase();
    if !m.starts_with("gemini") && !m.starts_with("gemma") {
        return None;
    }
    Some(match family(&m) {
        Family::Level(levels) => levels.to_vec(),
        Family::Budget(pairs) => pairs.iter().map(|(lvl, _)| *lvl).collect(),
        Family::None => vec!["off"],
    })
}

/// `thinkingConfig` untuk wire, atau `None` bila model tidak boleh
/// dikirimi. Level tak didukung di-clamp ke level terdekat yang
/// didukung (Off lama di Gemini 3 menjadi level terendahnya), tidak
/// pernah terkirim apa adanya.
pub fn google_thinking_config(model: &str, level: &str) -> Option<Value> {
    google_thinking_config_with_receipt(model, level).0
}

/// Seperti `google_thinking_config`, plus baris receipt bila permintaan
/// diubah clamp atau ditolak: kenaikan senyap (Off lama menjadi level
/// terendah berbayar) dan level tak dikenal tidak lagi senyap. Level
/// tak dikenal ditolak (tanpa `thinkingConfig`), bukan dipetakan ke
/// Off/terendah. Pemanggil mencatat receipt ke guard.log.
pub fn google_thinking_config_with_receipt(
    model: &str,
    level: &str,
) -> (Option<Value>, Option<String>) {
    if !ORDER.contains(&level) {
        return (
            None,
            Some(crate::common::guard_receipt::thinking_line(
                model,
                level,
                "ditolak",
                "level-tak-dikenal",
            )),
        );
    }
    let receipt = |chosen: &str| {
        (chosen != level).then(|| {
            crate::common::guard_receipt::thinking_line(model, level, chosen, "clamp")
        })
    };
    match family(model) {
        Family::None => (None, None),
        Family::Level(levels) => {
            let chosen = clamp(level, levels);
            (
                Some(json!({ "includeThoughts": true, "thinkingLevel": chosen })),
                receipt(chosen),
            )
        }
        Family::Budget(pairs) => {
            let levels: Vec<&str> = pairs.iter().map(|(lvl, _)| *lvl).collect();
            let chosen = clamp(level, &levels);
            let Some(budget) = pairs.iter().find(|(lvl, _)| *lvl == chosen).map(|p| p.1) else {
                return (None, receipt(chosen));
            };
            let cfg = if budget == 0 {
                json!({ "thinkingBudget": 0 })
            } else {
                json!({ "includeThoughts": true, "thinkingBudget": budget })
            };
            (Some(cfg), receipt(chosen))
        }
    }
}

/// Seperti `google_thinking_config_with_receipt`, dengan metadata
/// `reasoning` model: `reasoning: false` pada model strict Google
/// tetap mengirim config level ter-clamp intersect katalog (level
/// terendah strict — Gemini 3 minimal, 2.5 Flash budget 0, 2.5 Pro
/// budget minimum), bukan tanpa config yang membiarkan server
/// memakai default thinking-nya sendiri di atas intersect katalog.
/// Gemma/unknown tetap tanpa config. Level tak dikenal tetap
/// ditolak + receipt di kedua sel.
pub fn google_thinking_config_with_reasoning_receipt(
    model: &str,
    level: &str,
    reasoning: bool,
) -> (Option<Value>, Option<String>) {
    if reasoning {
        return google_thinking_config_with_receipt(model, level);
    }
    if !ORDER.contains(&level) {
        return google_thinking_config_with_receipt(model, level);
    }
    let Some(strict) = google_thinking_levels(model) else {
        return (None, None);
    };
    let chosen = strict[0];
    let (cfg, _) = google_thinking_config_with_receipt(model, chosen);
    let receipt = (cfg.is_some() && chosen != level).then(|| {
        crate::common::guard_receipt::thinking_line(model, level, chosen, "clamp")
    });
    (cfg, receipt)
}

/// Level terdekat yang didukung: yang sama bila ada, kalau tidak yang
/// tertinggi di bawah permintaan, kalau tidak ada yang terendah.
fn clamp<'a>(requested: &str, supported: &[&'a str]) -> &'a str {
    if let Some(found) = supported.iter().find(|lvl| **lvl == requested) {
        return found;
    }
    let want = ORDER.iter().position(|lvl| *lvl == requested).unwrap_or(0);
    supported
        .iter()
        .rev()
        .find(|lvl| ORDER.iter().position(|o| o == *lvl).unwrap_or(0) < want)
        .copied()
        .unwrap_or(supported[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini3_no_off_no_budget() {
        for model in ["gemini-3.5-flash-lite", "gemini-3-flash-preview"] {
            assert_eq!(
                google_thinking_levels(model).unwrap(),
                vec!["minimal", "low", "medium", "high"]
            );
            // Off lama -> minimal, bukan budget 0.
            let cfg = google_thinking_config(model, "off").unwrap();
            assert_eq!(cfg["thinkingLevel"], "minimal");
            assert!(cfg.get("thinkingBudget").is_none());
            // xhigh tidak didukung Gemini 3 -> high.
            assert_eq!(
                google_thinking_config(model, "xhigh").unwrap()["thinkingLevel"],
                "high"
            );
        }
    }

    #[test]
    fn gemini3_pro_and_38_no_minimal() {
        assert_eq!(
            google_thinking_levels("gemini-3.1-pro-preview").unwrap(),
            vec!["low", "medium", "high"]
        );
        assert_eq!(
            google_thinking_config("gemini-3.1-pro-preview", "minimal").unwrap()["thinkingLevel"],
            "low"
        );
        assert_eq!(
            google_thinking_levels("gemini-3-pro-preview").unwrap(),
            vec!["low", "high"]
        );
        assert_eq!(
            google_thinking_config("gemini-3-pro-preview", "medium").unwrap()["thinkingLevel"],
            "low"
        );
        assert_eq!(
            google_thinking_levels("gemini-3.8-flash").unwrap(),
            vec!["low", "medium", "high"]
        );
    }

    #[test]
    fn gemma_no_thinking_config() {
        for level in ORDER {
            assert!(google_thinking_config("gemma-4-31b-it", level).is_none());
        }
        assert_eq!(google_thinking_levels("gemma-4-31b-it").unwrap(), vec!["off"]);
    }

    #[test]
    fn gemini25_budget_ranges() {
        assert_eq!(
            google_thinking_config("gemini-2.5-flash", "off").unwrap(),
            json!({ "thinkingBudget": 0 })
        );
        assert_eq!(
            google_thinking_config("gemini-2.5-flash-lite", "xhigh").unwrap()["thinkingBudget"],
            24_576
        );
        // 2.5 Pro tanpa Off: off/minimal -> budget minimum.
        assert!(!google_thinking_levels("gemini-2.5-pro")
            .unwrap()
            .contains(&"off"));
        assert_eq!(
            google_thinking_config("gemini-2.5-pro", "off").unwrap()["thinkingBudget"],
            128
        );
    }

    #[test]
    fn image_live_tts_outside_exact_entry_off_only_no_config() {
        // Entri persis di tabel docs tetap minimal/high.
        assert_eq!(
            google_thinking_levels("gemini-3.1-flash-lite-image").unwrap(),
            vec!["minimal", "high"]
        );
        assert_eq!(
            google_thinking_config("gemini-3.1-flash-lite-image", "low").unwrap()["thinkingLevel"],
            "minimal"
        );
        // Varian modalitas lain tidak ditebak dari substring flash/pro,
        // termasuk 2.5 (bukan budget flash) dan nyaris-entri persis.
        for model in [
            "gemini-3.5-flash-image",
            "gemini-3-pro-image-preview",
            "gemini-2.5-flash-image",
            "gemini-3.5-flash-lite-image",
            "gemini-3-flash-live-preview",
            "gemini-2.5-flash-preview-tts",
        ] {
            assert_eq!(
                google_thinking_levels(model).unwrap(),
                vec!["off"],
                "{model}"
            );
            for level in ORDER {
                assert!(
                    google_thinking_config(model, level).is_none(),
                    "{model} {level}"
                );
            }
        }
    }

    #[test]
    fn clamp_and_unknown_level_carry_receipt() {
        // Clamp menaikkan Off -> minimal: receipt, bukan senyap.
        let (cfg, receipt) =
            google_thinking_config_with_receipt("gemini-3.5-flash-lite", "off");
        assert_eq!(cfg.unwrap()["thinkingLevel"], "minimal");
        assert_eq!(
            receipt.as_deref(),
            Some("guard: thinking model=gemini-3.5-flash-lite diminta=off hasil=minimal sebab=clamp")
        );
        // Level sah: tanpa receipt.
        let (_, receipt) =
            google_thinking_config_with_receipt("gemini-3.5-flash-lite", "low");
        assert!(receipt.is_none());
        // Level tak dikenal ditolak + receipt, bukan dipetakan ke Off.
        for level in ["turbo", "Off", ""] {
            let (cfg, receipt) =
                google_thinking_config_with_receipt("gemini-2.5-flash", level);
            assert!(cfg.is_none(), "{level}");
            assert!(
                receipt.unwrap().contains("sebab=level-tak-dikenal"),
                "{level}"
            );
        }
    }

    #[test]
    fn reasoning_false_strict_google_sends_clamped_config() {
        // Gemini 3 reasoning:false: config minimal terkirim (bukan
        // kosong/default server), clamp dari Off/high ber-receipt.
        for level in ["off", "high", "xhigh"] {
            let (cfg, receipt) = google_thinking_config_with_reasoning_receipt(
                "gemini-3.5-flash-lite",
                level,
                false,
            );
            assert_eq!(cfg.unwrap()["thinkingLevel"], "minimal", "{level}");
            assert!(
                receipt.unwrap().contains("hasil=minimal sebab=clamp"),
                "{level}"
            );
        }
        // Sudah minimal: config sama, tanpa receipt.
        let (cfg, receipt) = google_thinking_config_with_reasoning_receipt(
            "gemini-3.5-flash-lite",
            "minimal",
            false,
        );
        assert_eq!(cfg.unwrap()["thinkingLevel"], "minimal");
        assert!(receipt.is_none());
        // 2.5 Flash reasoning:false -> budget 0; 2.5 Pro -> minimum.
        let (cfg, _) =
            google_thinking_config_with_reasoning_receipt("gemini-2.5-flash", "high", false);
        assert_eq!(cfg.unwrap(), json!({ "thinkingBudget": 0 }));
        let (cfg, _) =
            google_thinking_config_with_reasoning_receipt("gemini-2.5-pro", "high", false);
        assert_eq!(cfg.unwrap()["thinkingBudget"], 128);
        // Gemma reasoning:false tetap tanpa config; level tak dikenal
        // tetap ditolak + receipt.
        let (cfg, _) =
            google_thinking_config_with_reasoning_receipt("gemma-4-31b-it", "high", false);
        assert!(cfg.is_none());
        let (cfg, receipt) = google_thinking_config_with_reasoning_receipt(
            "gemini-3.5-flash-lite",
            "turbo",
            false,
        );
        assert!(cfg.is_none());
        assert!(receipt.unwrap().contains("sebab=level-tak-dikenal"));
        // reasoning:true tidak berubah.
        let (cfg, receipt) = google_thinking_config_with_reasoning_receipt(
            "gemini-3.5-flash-lite",
            "high",
            true,
        );
        assert_eq!(cfg.unwrap()["thinkingLevel"], "high");
        assert!(receipt.is_none());
    }

    #[test]
    fn unknown_google_no_config_non_google_outside_table() {
        assert!(google_thinking_config("gemini-2.0-flash", "high").is_none());
        assert_eq!(
            google_thinking_levels("gemini-2.0-flash").unwrap(),
            vec!["off"]
        );
        assert!(google_thinking_levels("claude-sonnet-4").is_none());
    }
}
