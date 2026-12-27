//! Sanitasi pasangan tool-call pada salinan request, satu titik untuk semua
//! wire (OpenAI-compatible, Responses, Anthropic, Gemini). Riwayat tersimpan
//! tidak disentuh; yang dibuang meninggalkan penanda ringkas, bukan hilang diam.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct Call {
    content: usize,
    part: usize,
    id: Option<String>,
    name: String,
    order: usize,
    matched: bool,
    keep: bool,
}

fn part_call(part: &Value) -> Option<(Option<String>, String)> {
    let fc = part.get("functionCall")?;
    Some((
        fc.get("id").and_then(Value::as_str).map(str::to_string),
        fc.get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    ))
}
fn part_response(part: &Value) -> Option<(Option<String>, String)> {
    let fr = part.get("functionResponse")?;
    Some((
        fr.get("id").and_then(Value::as_str).map(str::to_string),
        fr.get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    ))
}

/// Rapikan pasangan functionCall/functionResponse dalam `contents` (format
/// internal) terhadap tool yang terdeklarasi saat ini.
/// Kembalikan salinan tersanitasi + baris guard bila ada yang dibuang,
/// supaya pemanggil menampilkannya di timeline (bukan hanya file log).
pub(super) fn sanitize_tool_pairs(
    contents: &[Value],
    declarations: &[Value],
) -> (Vec<Value>, Option<String>) {
    let declared: HashSet<&str> = declarations
        .iter()
        .filter_map(|d| d.get("name").and_then(Value::as_str))
        .collect();
    let mut calls: Vec<Call> = Vec::new();
    // response (content, part) -> order panggilan pasangannya
    let mut response_order: HashMap<(usize, usize), usize> = HashMap::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut dropped: HashMap<usize, Vec<String>> = HashMap::new();
    let mut drop = |dropped: &mut HashMap<usize, Vec<String>>, c: usize, why: &str| {
        dropped.entry(c).or_default().push(why.to_string());
    };

    for (ci, content) in contents.iter().enumerate() {
        let Some(parts) = content.get("parts").and_then(Value::as_array) else {
            continue;
        };
        for (pi, part) in parts.iter().enumerate() {
            if let Some((id, name)) = part_call(part) {
                let dup = id.as_ref().is_some_and(|i| !seen_ids.insert(i.clone()));
                let keep = !dup && declared.contains(name.as_str());
                if dup {
                    drop(&mut dropped, ci, "duplikat id");
                } else if !keep {
                    drop(&mut dropped, ci, "tool tak terdeklarasi");
                }
                calls.push(Call {
                    content: ci,
                    part: pi,
                    id,
                    name,
                    order: calls.len(),
                    matched: false,
                    keep,
                });
            } else if let Some((id, name)) = part_response(part) {
                // Pasangan: panggilan keep paling awal yang belum terjawab,
                // id sama bila dua-duanya ada, selain itu nama sama.
                let found = calls.iter_mut().find(|c| {
                    c.keep
                        && !c.matched
                        && match (&c.id, &id) {
                            (Some(a), Some(b)) => a == b,
                            _ => c.name == name,
                        }
                });
                match found {
                    Some(c) => {
                        c.matched = true;
                        response_order.insert((ci, pi), c.order);
                    }
                    None => drop(&mut dropped, ci, "jawaban yatim"),
                }
            }
        }
    }
    for c in &calls {
        if c.keep && !c.matched {
            drop(&mut dropped, c.content, "panggilan tanpa jawaban");
        }
    }
    let keep_call: HashSet<(usize, usize)> = calls
        .iter()
        .filter(|c| c.keep && c.matched)
        .map(|c| (c.content, c.part))
        .collect();

    let dropped_total: usize = dropped.values().map(Vec::len).sum();
    let guard = if dropped_total > 0 {
        let mut sebab: Vec<&str> = Vec::new();
        for whys in dropped.values() {
            for w in whys {
                if !sebab.contains(&w.as_str()) {
                    sebab.push(w.as_str());
                }
            }
        }
        Some(crate::common::guard_receipt::record(
            crate::common::guard_receipt::sanitize_line(dropped_total, &sebab.join(",")),
        ))
    } else {
        None
    };
    let mut out: Vec<Value> = Vec::new();
    for (ci, content) in contents.iter().enumerate() {
        let Some(parts) = content.get("parts").and_then(Value::as_array) else {
            out.push(content.clone());
            continue;
        };
        let mut kept: Vec<(usize, Value)> = Vec::new(); // (kunci urut, part)
        for (pi, part) in parts.iter().enumerate() {
            if part_call(part).is_some() {
                if keep_call.contains(&(ci, pi)) {
                    kept.push((pi, part.clone()));
                }
            } else if part_response(part).is_some() {
                if let Some(order) = response_order.get(&(ci, pi)) {
                    // Jawaban mengikuti urutan panggilan, bukan urutan simpan.
                    kept.push((*order, part.clone()));
                }
            } else {
                // Teks user sesudah jawaban tool (tool_result harus memimpin
                // di Anthropic); teks model tetap urutan simpan.
                let key = if content.get("role").and_then(Value::as_str) == Some("user") {
                    1000 + pi
                } else {
                    pi
                };
                kept.push((key, part.clone()));
            }
        }
        kept.sort_by_key(|(k, _)| *k);
        let mut new_parts: Vec<Value> = kept.into_iter().map(|(_, p)| p).collect();
        if let Some(whys) = dropped.get(&ci) {
            let mut uniq: Vec<&str> = Vec::new();
            for w in whys {
                if !uniq.contains(&w.as_str()) {
                    uniq.push(w);
                }
            }
            new_parts.push(json!({ "text": format!(
                "[sanitasi: {} bagian tool dibuang ({})]",
                whys.len(), uniq.join(", ")
            )}));
        }
        if new_parts.is_empty() {
            continue; // turn kosong dibuang
        }
        let mut c = content.clone();
        c["parts"] = json!(new_parts);
        out.push(c);
    }
    (out, guard)
}
