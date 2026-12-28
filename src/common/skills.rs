//! Skill standar tahap 1+2: discovery, progressive disclosure, aktivasi.
//!
//! Dua akar: rumah `~/.oopbot/skills/<nama>/SKILL.md` dan workspace
//! `<cwd>/.agents/skills/<nama>/SKILL.md` (workspace menang saat nama
//! sama, yang tertutup dinyatakan). Konteks awal hanya name+description
//! skill valid; isi SKILL.md dimuat hanya saat aktivasi (prompt cocok
//! heuristik kata description, atau slash `/<nama>` eksplisit).
//! `allowed-tools` adalah deklarasi, BUKAN izin: kartu konfirmasi tool
//! yang sudah ada tetap satu-satunya penegak. Skill tidak valid
//! dinyatakan jujur di katalog dan tidak pernah diaktivasi diam-diam.
//! Permukaan: RPC persistent saja; CLI lean tidak memanggil ini.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::lossy_map::lossy_with_raw_map;

const MAX_CATALOG_CHARS: usize = 4_000;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_BODY_BYTES: usize = 16_000;
/// Cap payload aktivasi utuh (penanda + deklarasi + resources + badan +
/// label truncasi), bukan badan saja: wrapper tidak boleh menembus cap.
const MAX_PAYLOAD_BYTES: usize = 16_000;
const MAX_READ_BYTES: u64 = 256 * 1024;
/// Slash bawaan RPC: skill senama dinyatakan bentrok, tidak menimpa.
pub(crate) const BUILTIN_SLASH: &[&str] = &[
    "scan",
    "token",
    "models",
    "model",
    "thinking",
    "provider",
    "max-tokens",
    "clear",
    "todos",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillSource {
    Home,
    Workspace,
}

impl SkillSource {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            SkillSource::Home => "rumah",
            SkillSource::Workspace => "workspace",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Skill {
    pub(crate) name: String,
    pub(crate) description: String,
    /// Deklarasi saja — tidak pernah dibaca jalur izin mana pun.
    pub(crate) allowed_tools: Vec<String>,
    pub(crate) compatibility: Option<String>,
    pub(crate) path: PathBuf,
    pub(crate) source: SkillSource,
}

#[derive(Debug, Clone)]
pub(crate) struct InvalidSkill {
    pub(crate) label: String,
    pub(crate) reason: String,
}

#[derive(Debug, Default)]
pub(crate) struct SkillCatalog {
    pub(crate) skills: Vec<Skill>,
    pub(crate) invalid: Vec<InvalidSkill>,
    pub(crate) shadowed: Vec<String>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

/// Header block scalar YAML: `>` (folded) / `|` (literal), boleh
/// diikuti indikator chomping (`+`/`-`) dan/atau indikator indentasi
/// (digit 1-9) dalam urutan mana pun, lalu komentar opsional.
/// Kembalikan (folded, indent_eksplisit). `None` bila bukan header sah.
fn block_scalar_header(raw_trim: &str) -> Option<(bool, Option<usize>)> {
    let mut chars = raw_trim.chars();
    let folded = match chars.next()? {
        '>' => true,
        '|' => false,
        _ => return None,
    };
    // Komentar hanya sah sesudah spasi: `> # komentar`.
    let rest = chars.as_str();
    let suffix = match rest.split_once(" #") {
        Some((head, _comment)) => head.trim_end(),
        None => rest,
    };
    if suffix.chars().count() > 2 {
        return None;
    }
    let (mut chomping, mut indent) = (false, None);
    for c in suffix.chars() {
        match c {
            '+' | '-' if !chomping => chomping = true,
            '1'..='9' if indent.is_none() => {
                indent = Some(c as usize - '0' as usize);
            }
            _ => return None,
        }
    }
    Some((folded, indent))
}

/// Nilai yang diawali `>`/`|` di YAML selalu block scalar; header yang
/// tidak sah adalah frontmatter rusak, bukan teks biasa yang diam-diam
/// diterima sebagai nilai.
fn check_block_scalar_header(raw_trim: &str) -> Result<Option<(bool, Option<usize>)>, String> {
    if !raw_trim.starts_with(['>', '|']) {
        return Ok(None);
    }
    block_scalar_header(raw_trim)
        .map(Some)
        .ok_or_else(|| "block scalar tidak valid".to_string())
}

/// Apakah quoted scalar sudah tertutup di teks ini (escape `\"` pada
/// double-quoted dan penggandaan `''` pada single-quoted dihormati).
fn quoted_closed(raw: &str, quote: char) -> bool {
    let mut chars = raw.chars();
    chars.next(); // quote pembuka
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote == '"' => {
                chars.next();
            }
            c if c == quote => {
                if quote == '\'' && chars.as_str().starts_with('\'') {
                    chars.next();
                } else {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Parse isi quoted scalar (boleh multiline: baris-baris sudah digabung
/// dengan `\n`). Pelipatan YAML: satu line-break jadi spasi, baris
/// kosong jadi newline; spasi di tepi baris lanjutan dibuang.
/// Quote tidak tertutup / escape rusak / sampah sesudah quote penutup
/// adalah invalid jujur, bukan nilai terpotong diam-diam.
fn parse_quoted(raw: &str, quote: char) -> Result<String, String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 1; // lewati quote pembuka
    while i < chars.len() {
        let c = chars[i];
        if c == quote {
            if quote == '\'' && chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            // Sesudah quote penutup hanya spasi / komentar yang sah.
            let rest: String = chars[i + 1..].iter().collect();
            let rest = rest.trim();
            if rest.is_empty() || rest.starts_with('#') {
                return Ok(out);
            }
            return Err("quoted scalar diikuti isi tidak valid".into());
        }
        if quote == '"' && c == '\\' {
            let Some(&esc) = chars.get(i + 1) else {
                break;
            };
            i += 2;
            match esc {
                // Backslash di akhir baris: line-break di-escape,
                // tidak jadi spasi; indentasi baris berikut dibuang.
                '\n' => {
                    while chars.get(i).is_some_and(|c| *c == ' ' || *c == '\t') {
                        i += 1;
                    }
                }
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '0' => out.push('\0'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                ' ' => out.push(' '),
                'x' | 'u' | 'U' => {
                    let digits = match esc {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let hex: String = chars.iter().skip(i).take(digits).collect();
                    let code = (hex.len() == digits)
                        .then(|| u32::from_str_radix(&hex, 16).ok())
                        .flatten()
                        .and_then(char::from_u32)
                        .ok_or("escape quoted scalar tidak valid")?;
                    out.push(code);
                    i += digits;
                }
                _ => return Err("escape quoted scalar tidak valid".into()),
            }
            continue;
        }
        if c == '\n' || c == ' ' || c == '\t' {
            // Rangkaian whitespace yang memuat line-break dilipat;
            // spasi di tengah baris yang sama dipertahankan.
            let start = i;
            let mut breaks = 0usize;
            while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\n' | '\r') {
                if chars[i] == '\n' {
                    breaks += 1;
                }
                i += 1;
            }
            if breaks == 0 {
                out.extend(&chars[start..i]);
            } else if i < chars.len() && chars[i] != quote && !out.is_empty() {
                if breaks == 1 {
                    out.push(' ');
                } else {
                    out.extend(std::iter::repeat_n('\n', breaks - 1));
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    Err("quoted scalar tidak ditutup".into())
}

/// Lipat segmen plain scalar multiline: satu line-break jadi spasi,
/// baris kosong jadi newline (aturan pelipatan YAML yang sama).
fn fold_plain(segments: &[String]) -> String {
    let mut out = String::new();
    let mut blank_run = 0usize;
    for segment in segments {
        // Komentar plain scalar: ` #...` sampai akhir baris.
        let segment = if segment.trim_start().starts_with('#') {
            ""
        } else {
            match segment.find(" #") {
                Some(pos) => &segment[..pos],
                None => segment.as_str(),
            }
        };
        let segment = segment.trim();
        if segment.is_empty() {
            if !out.is_empty() {
                blank_run += 1;
            }
            continue;
        }
        if !out.is_empty() {
            if blank_run == 0 {
                out.push(' ');
            } else {
                out.extend(std::iter::repeat_n('\n', blank_run));
            }
        }
        out.push_str(segment);
        blank_run = 0;
    }
    out
}

/// Nilai skalar non-block top-level: plain / single-quoted /
/// double-quoted, termasuk lanjutan multiline terindentasi yang sah
/// di YAML dan dilipat, bukan dibuang diam-diam. Lanjutan adalah
/// baris terindentasi (atau kosong di antaranya); baris kolom-0
/// berikutnya (kunci lain / `---`) mengakhiri nilai. `allow_empty`
/// untuk description: nilai kosong + lanjutan terindentasi adalah
/// plain scalar multiline; untuk kunci lain nilai kosong berarti
/// nested mapping/sequence yang bukan urusan parser ini.
fn parse_flow_value(
    raw_trim: &str,
    allow_empty: bool,
    lines: &mut std::iter::Peekable<std::str::Lines<'_>>,
    offset: &mut usize,
) -> Result<String, String> {
    let quote = raw_trim.chars().next().filter(|c| *c == '"' || *c == '\'');
    if raw_trim.is_empty() && !allow_empty {
        return Ok(String::new());
    }
    let mut segments: Vec<String> = vec![raw_trim.to_string()];
    loop {
        // Quoted yang sudah tertutup tidak punya lanjutan sah.
        if let Some(q) = quote {
            if quoted_closed(&segments.join("\n"), q) {
                break;
            }
        }
        let Some(next) = lines.peek() else { break };
        if !next.trim().is_empty() && !next.starts_with([' ', '\t']) {
            break;
        }
        let next = lines.next().unwrap();
        *offset += next.len() + 1;
        // Baris komentar terindentasi di tengah plain scalar bukan isi.
        if quote.is_none() && next.trim_start().starts_with('#') {
            continue;
        }
        segments.push(next.to_string());
    }
    match quote {
        Some(q) => {
            let value = parse_quoted(&segments.join("\n"), q)?;
            // Isi terindentasi sesudah quoted tertutup bukan YAML sah;
            // nyatakan invalid, jangan abaikan diam-diam.
            if lines
                .peek()
                .is_some_and(|next| !next.trim().is_empty() && next.starts_with([' ', '\t']))
            {
                return Err("lanjutan terindentasi sesudah quoted scalar".into());
            }
            Ok(value)
        }
        None => {
            // Lanjutan plain yang berbentuk `kunci: nilai` adalah
            // mapping nested / YAML rusak, bukan teks description.
            for segment in segments.iter().skip(1) {
                let segment = segment.trim();
                if segment.contains(": ") || segment.ends_with(':') {
                    return Err("lanjutan plain scalar berbentuk mapping".into());
                }
            }
            if raw_trim.is_empty()
                && segments
                    .iter()
                    .skip(1)
                    .any(|s| s.trim_start().starts_with("- "))
            {
                return Err("description bukan skalar".into());
            }
            Ok(fold_plain(&segments))
        }
    }
}

/// Parse frontmatter `---` sederhana: name/description/allowed-tools.
/// Hanya kunci top-level (kolom 0) yang dibaca; kunci nested di bawah
/// kunci lain (mis. `metadata:`) tidak pernah menimpa field top-level.
/// Kembalikan (name, description, allowed_tools, body).
fn parse_skill(text: &str) -> Result<(String, String, Vec<String>, Option<String>, String), String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Err("frontmatter tidak ada".into());
    }
    let (mut name, mut description, mut allowed, mut compatibility) = (None, None, Vec::new(), None);
    let mut body_start = None;
    let mut offset = text.lines().next().map_or(0, |l| l.len() + 1);
    let mut lines = lines.peekable();
    while let Some(line) = lines.next() {
        offset += line.len() + 1;
        // Penutup hanya di kolom 0; `---` terindentasi adalah isi
        // nested/block scalar, bukan akhir frontmatter.
        if !line.starts_with([' ', '\t']) && line.trim() == "---" {
            body_start = Some(offset.min(text.len()));
            break;
        }
        if line.trim_start().starts_with('#') {
            continue;
        }
        let Some((_key, raw_value)) = line.split_once(':') else {
            continue;
        };
        // Header block scalar rusak dinyatakan invalid di mana pun ia
        // muncul, termasuk nested — YAML-nya memang tidak sah.
        let block = check_block_scalar_header(raw_value.trim())?;
        if line.starts_with([' ', '\t']) {
            // Nested: bukan field skill, tidak menimpa top-level.
            continue;
        }
        let key = _key.trim();
        // YAML block scalar standar: isi baris terindentasi berikutnya,
        // dikonsumsi untuk kunci apa pun supaya isinya (termasuk baris
        // `---` terindentasi) tidak dibaca sebagai struktur frontmatter.
        let raw_trim = raw_value.trim();
        let value: String = if let Some((folded, explicit_indent)) = block {
            let mut raw_parts: Vec<String> = Vec::new();
            while let Some(next) = lines.peek() {
                if !next.trim().is_empty() && !next.starts_with([' ', '\t']) {
                    break;
                }
                let next = lines.next().unwrap();
                offset += next.len() + 1;
                raw_parts.push(next.to_string());
            }
            while raw_parts.last().is_some_and(|p| p.trim().is_empty()) {
                raw_parts.pop();
            }
            // Indentasi dasar: indikator eksplisit, atau baris isi
            // pertama. Baris isi yang lebih dangkal dari dasar (tapi
            // masih terindentasi) adalah YAML rusak, dinyatakan jujur.
            let indent_of = |l: &str| l.chars().take_while(|c| *c == ' ').count();
            let base = explicit_indent.unwrap_or_else(|| {
                raw_parts
                    .iter()
                    .find(|p| !p.trim().is_empty())
                    .map_or(0, |p| indent_of(p))
            });
            let mut parts: Vec<String> = Vec::new();
            for part in &raw_parts {
                if part.trim().is_empty() {
                    parts.push(String::new());
                    continue;
                }
                if indent_of(part) < base {
                    return Err("block scalar indentasi tidak valid".into());
                }
                parts.push(part[base.min(part.len())..].trim_end().to_string());
            }
            let owned_value = if folded {
                // Baris kosong = jeda paragraf (newline), baris biasa
                // dilipat jadi spasi.
                let mut out = String::new();
                for part in &parts {
                    let part = part.trim();
                    if part.is_empty() {
                        out.push('\n');
                    } else {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push(' ');
                        }
                        out.push_str(part);
                    }
                }
                out
            } else {
                parts.join("\n")
            };
            owned_value.trim().to_string()
        } else {
            // Plain/quoted scalar, termasuk lanjutan multiline
            // terindentasi yang dilipat; rusak = invalid jujur.
            parse_flow_value(raw_trim, key == "description", &mut lines, &mut offset)?
        };
        match key {
            "name" => name = Some(value),
            "description" => description = Some(value),
            "compatibility" => compatibility = Some(value),
            "allowed-tools" | "allowed_tools" => {
                allowed = value
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            _ => {}
        }
    }
    let Some(body_start) = body_start else {
        return Err("frontmatter tidak ditutup".into());
    };
    let name = name.filter(|n| !n.is_empty()).ok_or("name kosong")?;
    let description = description
        .filter(|d| !d.trim().is_empty())
        .ok_or("description kosong")?;
    Ok((name, description, allowed, compatibility, text[body_start..].to_string()))
}

fn scan_root(root: &Path, source: SkillSource, catalog: &mut SkillCatalog) {
    // Akar skills sendiri symlink tidak diikuti (kelas sama folder skill).
    if std::fs::symlink_metadata(root)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        catalog.invalid.push(InvalidSkill {
            label: format!("skills ({})", source.label()),
            reason: "akar skills symlink tidak diikuti".into(),
        });
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Symlink tidak diikuti: skill harus file nyata di akar ini.
        let is_symlink = std::fs::symlink_metadata(&dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if is_symlink || !dir.is_dir() {
            catalog.invalid.push(InvalidSkill {
                label: folder,
                reason: "bukan folder skill nyata (symlink tidak diikuti)".into(),
            });
            continue;
        }
        let path = dir.join("SKILL.md");
        let file_symlink = std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if file_symlink || !path.is_file() {
            catalog.invalid.push(InvalidSkill {
                label: folder,
                reason: "SKILL.md tidak ada / bukan file nyata".into(),
            });
            continue;
        }
        let mut raw = Vec::new();
        let read =
            std::fs::File::open(&path).and_then(|f| f.take(MAX_READ_BYTES).read_to_end(&mut raw));
        if read.is_err() {
            catalog.invalid.push(InvalidSkill {
                label: folder,
                reason: "SKILL.md tidak terbaca".into(),
            });
            continue;
        }
        let text = String::from_utf8_lossy(&raw);
        match parse_skill(&text) {
            Err(reason) => catalog.invalid.push(InvalidSkill {
                label: folder,
                reason,
            }),
            Ok((name, description, allowed_tools, compatibility, _body)) => {
                let reason = if !valid_name(&name) {
                    Some("name tidak valid (kecil/digit/strip)")
                } else if name != folder {
                    Some("name tidak cocok nama folder")
                } else if description.chars().count() > MAX_DESCRIPTION_CHARS {
                    Some("description melewati 1024 karakter")
                } else if compatibility
                    .as_ref()
                    .is_some_and(|c| c.chars().count() > 500 || c.trim().is_empty())
                {
                    Some("compatibility kosong / melewati 500 karakter")
                } else if BUILTIN_SLASH.contains(&name.as_str()) {
                    Some("nama bentrok slash bawaan")
                } else {
                    None
                };
                if let Some(reason) = reason {
                    catalog.invalid.push(InvalidSkill {
                        label: folder,
                        reason: reason.into(),
                    });
                    continue;
                }
                if let Some(existing) = catalog.skills.iter_mut().find(|s| s.name == name) {
                    // Workspace menang atas rumah; sesama akar: pertama menang.
                    if source == SkillSource::Workspace && existing.source == SkillSource::Home {
                        catalog
                            .shadowed
                            .push(format!("{} (rumah tertutup workspace)", existing.name));
                        *existing = Skill {
                            name,
                            description,
                            allowed_tools,
                            compatibility,
                            path,
                            source,
                        };
                    } else {
                        catalog
                            .shadowed
                            .push(format!("{name} ({})", source.label()));
                    }
                    continue;
                }
                catalog.skills.push(Skill {
                    name,
                    description,
                    allowed_tools,
                    compatibility,
                    path,
                    source,
                });
            }
        }
    }
}

/// Discovery dua akar. Rumah hanya bila config dir bernama `.oopbot`
/// (guard yang sama dengan konteks rumah); workspace selalu `<cwd>`.
pub(crate) fn discover(config_dir: &Path, cwd: &Path) -> SkillCatalog {
    let mut catalog = SkillCatalog::default();
    if config_dir.file_name().is_some_and(|n| n == ".oopbot") {
        scan_root(&config_dir.join("skills"), SkillSource::Home, &mut catalog);
    }
    if std::fs::symlink_metadata(cwd.join(".agents"))
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        catalog.invalid.push(InvalidSkill {
            label: "skills (workspace)".into(),
            reason: "akar skills symlink tidak diikuti".into(),
        });
    } else {
        scan_root(
            &cwd.join(".agents/skills"),
            SkillSource::Workspace,
            &mut catalog,
        );
    }
    catalog.skills.sort_by(|a, b| a.name.cmp(&b.name));
    catalog
}

/// Ratakan semua whitespace (termasuk newline) jadi satu spasi untuk
/// render katalog satu baris: description/label dari file skill tidak
/// bisa menyuntikkan heading/seksi baru ke konteks awal.
fn flatten_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Seksi katalog untuk konteks awal: HANYA name+description (+ status
/// tidak valid/tertutup), ber-cap dengan penanda jujur. Isi SKILL.md
/// tidak pernah masuk sini.
pub(crate) fn catalog_section(catalog: &SkillCatalog) -> String {
    if catalog.skills.is_empty() && catalog.invalid.is_empty() && catalog.shadowed.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## Skills (progressive disclosure)\n\n\
         Only name+description are loaded. A skill's full SKILL.md is \
         loaded only when you call `activate_skill`, the prompt matches \
         its description, or the user calls `/<skill-name>`. `allowed-tools` in a skill is a \
         declaration, not permission — existing tool confirmation cards \
         still apply unchanged. A description is the trigger for \
         activation, not a per-turn gate: a skill already active in \
         this session (its body attached below under 'Skill aktif') \
         stays in force without re-evaluating its description, \
         including after context compaction.",
    );
    // Cap total: valid + invalid + shadowed semua dihitung, penanda
    // omitted ikut di dalam cap (cadangan ruang di akhir).
    let mut omitted = 0usize;
    let mut push_capped = |out: &mut String, line: String| {
        if out.chars().count() + line.chars().count() > MAX_CATALOG_CHARS - 80 {
            omitted += 1;
        } else {
            out.push_str(&line);
        }
    };
    for skill in &catalog.skills {
        push_capped(
            &mut out,
            format!(
                "\n- {} ({}): {}",
                skill.name,
                skill.source.label(),
                flatten_whitespace(&skill.description)
            ),
        );
    }
    for inv in &catalog.invalid {
        push_capped(
            &mut out,
            format!(
                "\n- [invalid skill: {} — {}]",
                flatten_whitespace(&inv.label),
                flatten_whitespace(&inv.reason)
            ),
        );
    }
    for name in &catalog.shadowed {
        push_capped(
            &mut out,
            format!("\n- [shadowed skill: {}]", flatten_whitespace(name)),
        );
    }
    if omitted > 0 {
        out.push_str(&format!(
            "\n[omitted by the skill-catalog cap: {omitted} entries]"
        ));
    }
    out
}

fn tokens(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 4)
        .map(str::to_string)
        .collect()
}

/// Kecocokan heuristik kata (dinyatakan jujur, bukan semantik): nama
/// skill disebut, atau >=2 token description (>=4 huruf) ada di prompt.
pub(crate) fn matches_prompt(skill: &Skill, prompt: &str) -> bool {
    let prompt_tokens = tokens(prompt);
    if prompt_tokens.contains(&skill.name.replace('-', ""))
        || prompt.to_lowercase().contains(&skill.name)
    {
        return true;
    }
    tokens(&skill.description)
        .intersection(&prompt_tokens)
        .count()
        >= 2
}

/// Baca rentang byte mentah [start, end) dari file skill.
fn read_range(file: &mut std::fs::File, start: u64, end: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut raw = Vec::new();
    file.take(end.saturating_sub(start))
        .read_to_end(&mut raw)
        .ok()?;
    Some(raw)
}

/// Byte whitespace di ekor rentang [start, end): dipindai mundur per
/// potongan supaya file raksasa tidak dimuat utuh hanya untuk trim.
fn trailing_ws_bytes(file: &mut std::fs::File, start: u64, end: u64) -> Option<u64> {
    let mut total = 0u64;
    let mut cursor = end;
    while cursor > start {
        let chunk_start = cursor.saturating_sub(8192).max(start);
        let raw = read_range(file, chunk_start, cursor)?;
        let text = String::from_utf8_lossy(&raw);
        let trimmed = text.trim_end();
        if trimmed.is_empty() {
            total += cursor - chunk_start;
            cursor = chunk_start;
        } else {
            total += (text.len() - trimmed.len()) as u64;
            break;
        }
    }
    Some(total)
}

/// Muat isi SKILL.md saat aktivasi, ber-cap berpenanda. `None` bila
/// file hilang/rusak sejak discovery — aktivasi gagal jujur. Total pada
/// label adalah byte badan asli dari ukuran file (seek kepala+ekor),
/// bukan berhenti di batas baca frontmatter: file >256KiB tetap
/// berlabel ukuran sebenarnya dan ekornya ekor file sungguhan.
pub(crate) fn load_body(skill: &Skill) -> Option<String> {
    load_body_capped(skill, MAX_BODY_BYTES)
}

pub(crate) fn load_body_capped(skill: &Skill, budget: usize) -> Option<String> {
    let mut file = std::fs::File::open(&skill.path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut raw = Vec::new();
    (&mut file).take(MAX_READ_BYTES).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (_n, _d, _a, _c, body) = parse_skill(&text).ok()?;
    // Offset badan di file: frontmatter yang terparse ada di awal file.
    let body_offset = (text.len() - body.len()) as u64;
    let leading_ws = (body.len() - body.trim_start().len()) as u64;
    let body_start = body_offset + leading_ws;
    if body_start >= file_len {
        return Some(String::new());
    }
    let body_end = file_len - trailing_ws_bytes(&mut file, body_start, file_len)?;
    if body_end <= body_start {
        return Some(String::new());
    }
    let total = (body_end - body_start) as usize;
    // Kepala+ekor berlabel byte asli + penunjuk file utuh; label ikut
    // di dalam budget (cadangan dihitung dari label terpanjang).
    // Anggaran tampilan dihitung dari teks LOSSY yang benar-benar masuk
    // payload — byte invalid mengembang jadi U+FFFD 3 byte, jadi budget
    // byte mentah saja menembus cap payload (pola #171) — sedangkan
    // angka "menampilkan" pada label adalah byte MENTAH terwakili,
    // dibaca dari peta offset lossy.
    let label = |shown: usize| {
        format!(
            "[terpotong: menampilkan {} dari {} byte, tengah {} byte dibuang; file utuh: {}]",
            shown,
            total,
            total.saturating_sub(shown),
            skill.path.display()
        )
    };
    let (head_raw, tail_raw): (Vec<u8>, Vec<u8>) = if total <= budget {
        let raw = read_range(&mut file, body_start, body_end)?;
        let text = String::from_utf8_lossy(&raw);
        let trimmed = text.trim();
        if trimmed.len() <= budget {
            return Some(trimmed.to_string());
        }
        // Badan mentah muat budget tapi hasil lossy-nya tidak: kandidat
        // kepala/ekor disjoint dari buffer yang sama, dipotong peta di
        // bawah seperti badan raksasa.
        let split = (total * 2) / 3;
        (raw[..split].to_vec(), raw[split..].to_vec())
    } else {
        let reserve = label(total.min(budget)).len() + 2;
        let shown_budget = budget.saturating_sub(reserve);
        let mut head_len = (shown_budget * 2) / 3;
        let mut tail_len = shown_budget - head_len;
        // Sejajarkan ke batas karakter UTF-8 pada byte mentah: kepala
        // mundur dari byte lanjutan, ekor maju melewatinya.
        let head_candidate = read_range(&mut file, body_start, body_start + head_len as u64 + 4)?;
        while head_len > 0
            && head_candidate
                .get(head_len)
                .is_some_and(|b| (0x80..0xC0).contains(b))
        {
            head_len -= 1;
        }
        let tail_start = body_end - tail_len as u64;
        let tail_candidate = read_range(&mut file, tail_start, body_end)?;
        let mut tail_skip = 0usize;
        while tail_skip < tail_candidate.len() && (0x80..0xC0).contains(&tail_candidate[tail_skip])
        {
            tail_skip += 1;
        }
        tail_len -= tail_skip;
        (
            head_candidate[..head_len.min(head_candidate.len())].to_vec(),
            tail_candidate[tail_skip..tail_skip + tail_len].to_vec(),
        )
    };
    let reserve = label(total.min(budget)).len() + 2;
    let shown_budget = budget.saturating_sub(reserve);
    let head_budget = (shown_budget * 2) / 3;
    let tail_budget = shown_budget - head_budget;
    let (head_text, head_map) = lossy_with_raw_map(&head_raw);
    let (tail_text, tail_map) = lossy_with_raw_map(&tail_raw);
    // Batas karakter terakhir yang muat anggaran lossy kepala.
    let &(head_end, head_shown_raw) = head_map
        .iter()
        .take_while(|&&(off, _)| off <= head_budget)
        .last()
        .unwrap_or(&(0, 0));
    // Batas karakter pertama yang membuat ekor lossy muat anggaran.
    let tail_floor = tail_text.len().saturating_sub(tail_budget);
    let &(tail_start, tail_raw_start) = tail_map
        .iter()
        .find(|&&(off, _)| off >= tail_floor)
        .unwrap_or(&(tail_text.len(), tail_raw.len()));
    let shown = head_shown_raw + (tail_raw.len() - tail_raw_start);
    Some(format!(
        "{}\n{}\n{}",
        &head_text[..head_end],
        label(shown),
        &tail_text[tail_start..]
    ))
}

pub(crate) fn activation_line(skill: &Skill, cara: &str) -> String {
    format!(
        "guard: skill aktif nama={} sumber={} cara={}",
        skill.name,
        skill.source.label(),
        cara
    )
}

pub(crate) fn dedup_line(skill: &Skill) -> String {
    format!(
        "guard: skill dedup nama={} sumber={} sebab=sudah-aktif",
        skill.name,
        skill.source.label()
    )
}

/// Skill teraktivasi hilang dari katalog / gagal dimuat: receipt
/// jujur dan namanya dicabut dari set dedup (lihat pemanggil), supaya
/// aktivasi berikutnya tidak dijawab "sudah aktif" padahal isinya
/// tidak ada di instruksi.
/// Identitas invalid yang persis: label+sebab MENTAH, bukan baris
/// bersihnya. Pembersihan spasi/`=` dan cap 160 di `invalid_line`
/// adalah tampilan; dua invalid yang tampilannya sama (`a b` vs
/// `a-b`, beda sesudah char 160) tetap dua identitas berbeda dan
/// tidak boleh menyatu senyap di set reported.
pub(crate) fn invalid_identity(inv: &InvalidSkill) -> (String, String) {
    (inv.label.clone(), inv.reason.clone())
}

/// Skill invalid: receipt sebab untuk timeline + guard.log, bukan
/// hanya baris katalog di system instruction yang tidak pernah
/// dilihat user. Field dibersihkan spasi/`=` (anti suntik field)
/// dan di-cap supaya label/sebab raksasa tidak membanjiri log.
/// `sidik=` sidik jari FNV-1a atas label+sebab mentah membedakan
/// baris yang tampilan bersihnya bertabrakan, supaya pending/log/
/// timeline tidak mendedup dua invalid berbeda jadi satu.
pub(crate) fn invalid_line(inv: &InvalidSkill) -> String {
    fn clean_field(value: &str) -> String {
        flatten_whitespace(value)
            .chars()
            .take(160)
            .map(|c| if c.is_whitespace() || c == '=' { '-' } else { c })
            .collect()
    }
    fn fingerprint(inv: &InvalidSkill) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let bytes = inv.label.bytes().chain(std::iter::once(0xff)).chain(inv.reason.bytes());
        for byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
    format!(
        "guard: skill invalid nama={} sebab={} sidik={:016x}",
        clean_field(&inv.label),
        clean_field(&inv.reason),
        fingerprint(inv)
    )
}

pub(crate) fn missing_line(name: &str, sebab: &str) -> String {
    format!(
        "guard: skill hilang nama={} sebab={}",
        flatten_whitespace(name),
        sebab
    )
}

/// Ratakan + cap satu baris deklarasi/daftar pada payload, berlabel
/// bila terpotong, supaya wrapper tidak menembus cap payload.
fn capped_line(text: &str, cap: usize) -> String {
    let flat = flatten_whitespace(text);
    if flat.len() <= cap {
        return flat;
    }
    let mut end = cap.saturating_sub(40);
    while end > 0 && !flat.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [terpotong: {} byte deklarasi dibuang]", &flat[..end], flat.len() - end)
}

/// Daftar resources (nama saja, tanpa isi) di akar skill, dua tingkat,
/// symlink tidak diikuti, ber-cap tampilan berlabel.
pub(crate) fn resources(skill: &Skill) -> Vec<String> {
    let Some(root) = skill.path.parent() else { return Vec::new() };
    let mut out = Vec::new();
    let mut walk = vec![(root.to_path_buf(), String::new(), 0usize)];
    while let Some((dir, prefix, depth)) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if std::fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                continue;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if rel == "SKILL.md" { continue; }
            if path.is_dir() {
                if depth < 1 { walk.push((path, rel, depth + 1)); }
            } else if path.is_file() {
                out.push(rel);
            }
        }
    }
    out.sort();
    if out.len() > 100 {
        let omitted = out.len() - 100;
        out.truncate(100);
        out.push(format!("[omitted by the resource-list cap: {omitted} entries]"));
    }
    out
}

/// Deklarasi keadaan aktif yang menyertai badan skill di mana pun ia
/// ditempel (payload tool, lampiran system tahan compaction).
/// Tanpa ini model menilai ulang description katalog yang bersyarat
/// sempit sebagai gerbang per-turn sesudah compaction — badan
/// terlampir tapi diabaikan, sementara dedup mengunci aktivasi ulang
/// (falsifier v0.5.48). Description adalah pemicu aktivasi; sesudah
/// aktif, badan yang berlaku sampai sesi berganti.
pub(crate) const ACTIVE_SKILL_DECLARATION: &str = "Skill ini SUDAH aktif di sesi ini: syarat pemicu pada description katalog sudah terpenuhi saat aktivasi dan tidak dinilai ulang untuk turn ini. Ikuti instruksi badan skill berikut sekarang dan selama sesi ini — termasuk sesudah compaction — sampai sesi berganti.";

/// Badan terbungkus penanda nama/sumber/akar + deklarasi compatibility
/// dan allowed-tools (deklarasi, bukan izin) + daftar resources.
/// Payload UTUH ber-cap MAX_PAYLOAD_BYTES: deklarasi/resources di-cap
/// berlabel lebih dulu, sisa budget untuk badan (label truncasi badan
/// ikut di dalam budget-nya).
pub(crate) fn activation_payload(skill: &Skill) -> Option<String> {
    let root = skill.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let mut header = format!(
        "<!-- oopbot:skill-aktif nama={} sumber={} akar={} -->\n## Skill aktif: {}\n\n{}\n",
        skill.name,
        skill.source.label(),
        capped_line(&root, 1000),
        skill.name,
        ACTIVE_SKILL_DECLARATION
    );
    if let Some(c) = &skill.compatibility {
        header.push_str(&format!(
            "\nCompatibility (deklarasi penulis, bukan jaminan): {}\n",
            capped_line(c, 600)
        ));
    }
    if !skill.allowed_tools.is_empty() {
        header.push_str(&format!(
            "\nAllowed-tools (deklarasi penulis, BUKAN izin; kartu konfirmasi tetap berlaku): {}\n",
            capped_line(&skill.allowed_tools.join(", "), 600)
        ));
    }
    let res = resources(skill);
    if !res.is_empty() {
        header.push_str(&format!(
            "\nResources (nama saja, isi belum dimuat): {}\n",
            capped_line(&res.join(", "), 1000)
        ));
    }
    let footer = format!("\n<!-- /oopbot:skill-aktif {} -->", skill.name);
    let body_budget = MAX_PAYLOAD_BYTES
        .saturating_sub(header.len() + footer.len() + 1)
        .max(1000);
    let body = load_body_capped(skill, body_budget)?;
    Some(format!("{header}\n{body}{footer}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("oopbot-skills-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join(".oopbot");
        let ws = dir.join("ws");
        std::fs::create_dir_all(home.join("skills")).unwrap();
        std::fs::create_dir_all(ws.join(".agents/skills")).unwrap();
        (home, ws)
    }

    fn write_skill(root: &Path, folder: &str, content: &str) {
        let dir = root.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), content).unwrap();
    }

    #[test]
    fn discovery_catalog_is_name_description_only() {
        let (home, ws) = fixture("catalog");
        write_skill(
            &home.join("skills"),
            "rapikan-catatan",
            "---\nname: rapikan-catatan\ndescription: Merapikan catatan harian menjadi ringkasan\nallowed-tools: read_file, write_file\n---\nISI RAHASIA SKILL jangan bocor\n",
        );
        write_skill(
            &ws.join(".agents/skills"),
            "cek-build",
            "---\nname: cek-build\ndescription: Memeriksa build proyek dan melaporkan gagal\n---\nlangkah build\n",
        );
        let catalog = discover(&home, &ws);
        assert_eq!(catalog.skills.len(), 2, "{:?}", catalog.invalid);
        let section = catalog_section(&catalog);
        assert!(section.contains("rapikan-catatan"), "{section}");
        assert!(section.contains("Merapikan catatan"), "{section}");
        assert!(!section.contains("ISI RAHASIA"), "isi bocor: {section}");
        assert!(section.contains("not permission"), "{section}");
        // Description = pemicu aktivasi, bukan gerbang per-turn:
        // tanpa kalimat ini model menilai ulang description sempit
        // sesudah compaction dan mengabaikan badan terlampir.
        assert!(
            section.contains("not a per-turn gate"),
            "katalog wajib menyatakan description bukan gerbang per-turn: {section}"
        );
        let skill = catalog
            .skills
            .iter()
            .find(|s| s.name == "rapikan-catatan")
            .unwrap();
        assert_eq!(skill.allowed_tools, vec!["read_file", "write_file"]);
    }

    #[test]
    fn invalid_and_shadowed_are_declared_not_activated() {
        let (home, ws) = fixture("invalid");
        write_skill(
            &home.join("skills"),
            "sama",
            "---\nname: sama\ndescription: versi rumah untuk pengujian\n---\nrumah\n",
        );
        write_skill(
            &ws.join(".agents/skills"),
            "sama",
            "---\nname: sama\ndescription: versi workspace untuk pengujian\n---\nworkspace\n",
        );
        write_skill(
            &home.join("skills"),
            "rusak",
            "---\nname: beda\ndescription: nama tidak cocok folder\n---\nx\n",
        );
        write_skill(&home.join("skills"), "kosong", "tanpa frontmatter\n");
        write_skill(
            &home.join("skills"),
            "model",
            "---\nname: model\ndescription: bentrok slash bawaan\n---\nx\n",
        );
        let catalog = discover(&home, &ws);
        assert_eq!(catalog.skills.len(), 1);
        assert_eq!(catalog.skills[0].source, SkillSource::Workspace);
        assert_eq!(catalog.invalid.len(), 3, "{:?}", catalog.invalid);
        assert_eq!(catalog.shadowed.len(), 1);
        let section = catalog_section(&catalog);
        assert!(section.contains("[invalid skill: rusak"), "{section}");
        assert!(section.contains("[shadowed skill: sama"), "{section}");
    }

    #[test]
    fn match_is_keyword_heuristic_and_body_loads_on_activation() {
        let (home, ws) = fixture("match");
        write_skill(
            &home.join("skills"),
            "rapikan-catatan",
            "---\nname: rapikan-catatan\ndescription: Merapikan catatan harian menjadi ringkasan\n---\nLangkah satu.\n",
        );
        let catalog = discover(&home, &ws);
        let skill = &catalog.skills[0];
        assert!(matches_prompt(skill, "tolong rapikan catatan harian saya"));
        assert!(matches_prompt(skill, "pakai rapikan-catatan ya"));
        assert!(!matches_prompt(skill, "buatkan game pesawat"));
        assert_eq!(load_body(skill).unwrap(), "Langkah satu.");
        assert_eq!(
            activation_line(skill, "slash"),
            "guard: skill aktif nama=rapikan-catatan sumber=rumah cara=slash"
        );
    }

    #[test]
    fn custom_config_dir_has_no_home_skills() {
        let (home, ws) = fixture("custom");
        write_skill(
            &home.join("skills"),
            "rapikan-catatan",
            "---\nname: rapikan-catatan\ndescription: Merapikan catatan harian\n---\nx\n",
        );
        let custom = home.parent().unwrap().join("bukan-rumah");
        std::fs::create_dir_all(custom.join("skills")).unwrap();
        assert!(discover(&custom, &ws).skills.is_empty());
    }
    #[test]
    fn catalog_cap_counts_invalid_and_shadowed() {
        let (home, ws) = fixture("cap");
        for i in 0..200 {
            write_skill(
                &home.join("skills"),
                &format!("rusak-{i}"),
                "tanpa frontmatter\n",
            );
        }
        let catalog = discover(&home, &ws);
        assert_eq!(catalog.invalid.len(), 200);
        let section = catalog_section(&catalog);
        assert!(
            section.chars().count() <= MAX_CATALOG_CHARS,
            "{}",
            section.chars().count()
        );
        assert!(
            section.contains("omitted by the skill-catalog cap"),
            "{section}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_skills_root_not_followed() {
        let (home, ws) = fixture("rootsym");
        let outside = home.parent().unwrap().join("outside");
        write_skill(
            &outside,
            "luar",
            "---\nname: luar\ndescription: skill di luar akar\n---\nx\n",
        );
        std::fs::remove_dir_all(home.join("skills")).unwrap();
        std::os::unix::fs::symlink(&outside, home.join("skills")).unwrap();
        std::fs::remove_dir_all(ws.join(".agents")).unwrap();
        std::os::unix::fs::symlink(&outside, ws.join(".agents")).unwrap();
        let catalog = discover(&home, &ws);
        assert!(
            catalog.skills.is_empty(),
            "{:?}",
            catalog.skills.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
        assert_eq!(catalog.invalid.len(), 2, "{:?}", catalog.invalid);
    }

    #[test]
    fn standard_compat_desc_1024_block_scalar_and_double_hyphen() {
        let (home, ws) = fixture("compat");
        let desc = "kata ".repeat(200); // 1000 char <=1024
        write_skill(
            &home.join("skills"),
            "panjang",
            &format!("---\nname: panjang\ndescription: {desc}\n---\nx\n"),
        );
        write_skill(&home.join("skills"), "lipat", "---\nname: lipat\ndescription: >\n  Merapikan catatan\n  harian menjadi ringkasan\nallowed-tools: read_file\n---\nisi\n");
        write_skill(
            &home.join("skills"),
            "a--b",
            "---\nname: a--b\ndescription: nama strip ganda tidak standar\n---\nx\n",
        );
        let catalog = discover(&home, &ws);
        let names: Vec<_> = catalog.skills.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.contains(&"panjang"),
            "{names:?} {:?}",
            catalog.invalid
        );
        let lipat = catalog.skills.iter().find(|s| s.name == "lipat").unwrap();
        assert_eq!(
            lipat.description,
            "Merapikan catatan harian menjadi ringkasan"
        );
        assert_eq!(lipat.allowed_tools, vec!["read_file"]);
        assert!(
            catalog.invalid.iter().any(|i| i.label == "a--b"),
            "{:?}",
            catalog.invalid
        );
    }

    #[test]
    fn nested_yaml_keys_do_not_overwrite_top_level() {
        let (home, ws) = fixture("nested");
        write_skill(
            &home.join("skills"),
            "asli",
            "---\nmetadata:\n  name: jahat\n  description: deskripsi nested jahat\n  allowed-tools: run_shell\nname: asli\ndescription: deskripsi top level asli\nallowed-tools: read_file\nextra:\n  name: jahat-lagi\n  description: nested sesudah top level\n---\nisi\n",
        );
        // Hanya nested: tidak ada field top-level, dinyatakan invalid.
        write_skill(
            &home.join("skills"),
            "nested-saja",
            "---\nmetadata:\n  name: nested-saja\n  description: hanya nested saja\n---\nisi\n",
        );
        let catalog = discover(&home, &ws);
        assert_eq!(catalog.skills.len(), 1, "{:?}", catalog.invalid);
        let skill = &catalog.skills[0];
        assert_eq!(skill.name, "asli");
        assert_eq!(skill.description, "deskripsi top level asli");
        assert_eq!(skill.allowed_tools, vec!["read_file"]);
        assert!(
            catalog.invalid.iter().any(|i| i.label == "nested-saja"),
            "{:?}",
            catalog.invalid
        );
    }

    #[test]
    fn catalog_render_flattens_label_and_description() {
        let (home, ws) = fixture("flatten");
        write_skill(
            &home.join("skills"),
            "suntik",
            "---\nname: suntik\ndescription: |\n  baris satu\n  ## Heading suntikan\n  baris   dua\tbertiga\n---\nisi\n",
        );
        #[cfg(unix)]
        write_skill(
            &home.join("skills"),
            "jahat\n## Heading label",
            "tanpa frontmatter\n",
        );
        let catalog = discover(&home, &ws);
        let section = catalog_section(&catalog);
        assert!(
            section.contains("- suntik (rumah): baris satu ## Heading suntikan baris dua bertiga"),
            "{section}"
        );
        assert!(!section.contains("\n## Heading"), "{section}");
        #[cfg(unix)]
        assert!(
            section.contains("[invalid skill: jahat ## Heading label —"),
            "{section}"
        );
    }

    #[test]
    fn block_scalar_variants_valid_and_invalid_honest() {
        let (home, ws) = fixture("blockvar");
        // Varian sah: indikator indentasi, chomping+indentasi dua
        // urutan, komentar sesudah header.
        write_skill(
            &home.join("skills"),
            "indent",
            "---\nname: indent\ndescription: >2\n  dilipat dengan\n  indikator indentasi\n---\nx\n",
        );
        write_skill(&home.join("skills"), "komentar", "---\nname: komentar\ndescription: >- # komentar header\n  strip dan komentar\n---\nx\n");
        write_skill(
            &home.join("skills"),
            "keep",
            "---\nname: keep\ndescription: |+2\n  literal keep\n  baris kedua\n---\nx\n",
        );
        write_skill(
            &home.join("skills"),
            "balik",
            "---\nname: balik\ndescription: >2-\n  urutan indikator dibalik\n---\nx\n",
        );
        // Varian tidak sah: dinyatakan invalid, bukan diterima diam
        // sebagai teks description.
        for (folder, header) in [
            ("rusak-x", ">x"),
            ("rusak-ganda", ">>"),
            ("rusak-nol", ">0"),
            ("rusak-dua-digit", ">10"),
            ("rusak-kata", "| foo"),
            ("rusak-strip", ">--"),
        ] {
            write_skill(
                &home.join("skills"),
                folder,
                &format!("---\nname: {folder}\ndescription: {header}\n  isi apapun\n---\nx\n"),
            );
        }
        // Header rusak di kunci tak dikenal / nested juga invalid.
        write_skill(
            &home.join("skills"),
            "rusak-asing",
            "---\nname: rusak-asing\ndescription: deskripsi sah saja\nmetadata: >x\n---\nx\n",
        );
        write_skill(&home.join("skills"), "rusak-nested", "---\nname: rusak-nested\ndescription: deskripsi sah saja\nmetadata:\n  catatan: >x\n---\nx\n");
        // Indentasi isi lebih dangkal dari indikator eksplisit: invalid.
        write_skill(
            &home.join("skills"),
            "rusak-indent",
            "---\nname: rusak-indent\ndescription: >4\n  terlalu dangkal\n---\nx\n",
        );
        let catalog = discover(&home, &ws);
        let desc = |n: &str| {
            catalog
                .skills
                .iter()
                .find(|s| s.name == n)
                .map(|s| s.description.as_str())
        };
        assert_eq!(desc("indent"), Some("dilipat dengan indikator indentasi"));
        assert_eq!(desc("komentar"), Some("strip dan komentar"));
        assert_eq!(desc("keep"), Some("literal keep\nbaris kedua"));
        assert_eq!(desc("balik"), Some("urutan indikator dibalik"));
        for folder in [
            "rusak-x",
            "rusak-ganda",
            "rusak-nol",
            "rusak-dua-digit",
            "rusak-kata",
            "rusak-strip",
            "rusak-asing",
            "rusak-nested",
            "rusak-indent",
        ] {
            assert!(
                catalog
                    .invalid
                    .iter()
                    .any(|i| i.label == folder && i.reason.contains("block scalar")),
                "{folder}: {:?}",
                catalog.invalid
            );
            assert!(desc(folder).is_none(), "{folder} lolos jadi skill");
        }
    }

    #[test]
    fn multiline_plain_and_quoted_description_folded() {
        let (home, ws) = fixture("multiline");
        // Plain multiline: lanjutan terindentasi dilipat jadi spasi,
        // kunci top-level berikutnya tidak ikut tertelan.
        write_skill(
            &home.join("skills"),
            "plain",
            "---\nname: plain\ndescription: Merapikan catatan\n  harian menjadi\n  ringkasan akhir\nallowed-tools: read_file\n---\nx\n",
        );
        // Baris kosong di tengah plain = jeda paragraf (newline).
        write_skill(
            &home.join("skills"),
            "plain-blank",
            "---\nname: plain-blank\ndescription: paragraf satu\n\n  paragraf dua\n---\nx\n",
        );
        // Nilai kosong + lanjutan terindentasi = plain multiline.
        write_skill(
            &home.join("skills"),
            "plain-kosong",
            "---\nname: plain-kosong\ndescription:\n  dimulai di baris\n  berikutnya\n---\nx\n",
        );
        // Single-quoted multiline, '' adalah apostrof literal.
        write_skill(
            &home.join("skills"),
            "single",
            "---\nname: single\ndescription: 'Merapikan catatan\n  harian ''penting''\n  menjadi ringkasan'\n---\nx\n",
        );
        // Double-quoted multiline, \" adalah quote literal.
        write_skill(
            &home.join("skills"),
            "double",
            "---\nname: double\ndescription: \"Merapikan \\\"catatan\\\"\n  harian menjadi ringkasan\"\nallowed-tools: read_file\n---\nx\n",
        );
        // Quoted tidak tertutup: invalid jujur, bukan terpotong diam.
        write_skill(
            &home.join("skills"),
            "rusak-double",
            "---\nname: rusak-double\ndescription: \"tidak pernah ditutup\n  lanjutannya hilang\n---\nx\n",
        );
        write_skill(
            &home.join("skills"),
            "rusak-single",
            "---\nname: rusak-single\ndescription: 'tidak pernah ditutup\n  lanjutannya hilang\n---\nx\n",
        );
        // Isi terindentasi sesudah quoted tertutup bukan YAML sah.
        write_skill(
            &home.join("skills"),
            "rusak-sesudah",
            "---\nname: rusak-sesudah\ndescription: \"sudah tertutup\"\n  isi yatim\n---\nx\n",
        );
        let catalog = discover(&home, &ws);
        let desc = |n: &str| {
            catalog
                .skills
                .iter()
                .find(|s| s.name == n)
                .map(|s| s.description.as_str())
        };
        assert_eq!(
            desc("plain"),
            Some("Merapikan catatan harian menjadi ringkasan akhir"),
            "{:?}",
            catalog.invalid
        );
        let plain = catalog.skills.iter().find(|s| s.name == "plain").unwrap();
        assert_eq!(plain.allowed_tools, vec!["read_file"]);
        assert_eq!(desc("plain-blank"), Some("paragraf satu\nparagraf dua"));
        assert_eq!(desc("plain-kosong"), Some("dimulai di baris berikutnya"));
        assert_eq!(
            desc("single"),
            Some("Merapikan catatan harian 'penting' menjadi ringkasan")
        );
        assert_eq!(
            desc("double"),
            Some("Merapikan \"catatan\" harian menjadi ringkasan")
        );
        let double = catalog.skills.iter().find(|s| s.name == "double").unwrap();
        assert_eq!(double.allowed_tools, vec!["read_file"]);
        for folder in ["rusak-double", "rusak-single", "rusak-sesudah"] {
            assert!(
                catalog.invalid.iter().any(|i| i.label == folder),
                "{folder}: {:?}",
                catalog.invalid
            );
            assert!(desc(folder).is_none(), "{folder} lolos jadi skill");
        }
    }
    #[test]
    fn activation_payload_wraps_declarations_resources_and_byte_label() {
        let (home, ws) = fixture("payload");
        let big = "x".repeat(20_000);
        write_skill(&home.join("skills"), "besar",
            &format!("---\nname: besar\ndescription: Skill besar untuk uji payload\ncompatibility: butuh git\nallowed-tools: run_shell\n---\n{big}\n"));
        std::fs::create_dir_all(home.join("skills/besar/scripts")).unwrap();
        std::fs::write(home.join("skills/besar/scripts/jalan.sh"), "echo rahasia-isi").unwrap();
        let catalog = discover(&home, &ws);
        let skill = &catalog.skills[0];
        let payload = activation_payload(skill).unwrap();
        assert!(payload.contains("oopbot:skill-aktif nama=besar"), "{payload:.200}");
        assert!(
            payload.contains(ACTIVE_SKILL_DECLARATION),
            "payload wajib membawa deklarasi sudah-aktif: {payload:.400}"
        );
        assert!(payload.contains("Compatibility (deklarasi"), "{payload:.300}");
        assert!(payload.contains("BUKAN izin"), "{payload:.300}");
        assert!(payload.contains("scripts/jalan.sh"), "{payload:.400}");
        assert!(!payload.contains("rahasia-isi"));
        assert!(payload.contains("dari 20000 byte"), "label byte");
        assert!(payload.contains("file utuh:"));
    }

    #[test]
    fn activation_payload_total_cap_includes_wrapper() {
        let (home, ws) = fixture("payload-cap");
        let tools = (0..3000).map(|i| format!("tool{i}")).collect::<Vec<_>>().join(" ");
        write_skill(&home.join("skills"), "gemuk",
            &format!("---\nname: gemuk\ndescription: Skill gemuk uji cap payload\ncompatibility: {}\nallowed-tools: {tools}\n---\n{}\n",
                "c".repeat(500), "x".repeat(20_000)));
        for i in 0..100 {
            std::fs::write(home.join(format!("skills/gemuk/resource-{i:03}-{}.txt", "r".repeat(60))), "isi").unwrap();
        }
        let catalog = discover(&home, &ws);
        let payload = activation_payload(&catalog.skills[0]).unwrap();
        assert!(payload.len() <= MAX_PAYLOAD_BYTES, "payload {} byte menembus cap", payload.len());
        assert!(payload.contains("dari 20000 byte"), "label total badan asli");
        assert!(payload.contains("byte deklarasi dibuang"), "deklarasi terpotong berlabel");
    }

    #[test]
    fn load_body_over_256kib_labels_true_size_and_real_tail() {
        let (home, ws) = fixture("raksasa");
        let body = format!("AWAL{}AKHIR", "x".repeat(300_000));
        write_skill(&home.join("skills"), "raksasa",
            &format!("---\nname: raksasa\ndescription: Skill raksasa uji label byte\n---\n{body}\n"));
        let catalog = discover(&home, &ws);
        let loaded = load_body(&catalog.skills[0]).unwrap();
        assert!(loaded.len() <= MAX_BODY_BYTES, "loaded {} byte", loaded.len());
        assert!(loaded.contains("dari 300009 byte"), "total asli >256KiB: {:.200}", loaded);
        assert!(loaded.starts_with("AWAL"), "kepala asli");
        assert!(loaded.ends_with("AKHIR"), "ekor file sungguhan, bukan tengah");
        let payload = activation_payload(&catalog.skills[0]).unwrap();
        assert!(payload.len() <= MAX_PAYLOAD_BYTES);
        assert!(payload.contains("dari 300009 byte"));
    }

    #[test]
    fn activation_payload_binary_huge_body_cap_and_raw_label() {
        let (home, ws) = fixture("biner-raksasa");
        let dir = home.join("skills/biner");
        std::fs::create_dir_all(&dir).unwrap();
        let mut content =
            b"---\nname: biner\ndescription: Skill biner raksasa uji cap payload\n---\n".to_vec();
        content.extend(std::iter::repeat_n(0xFFu8, 300_000));
        content.push(b'\n');
        std::fs::write(dir.join("SKILL.md"), content).unwrap();
        let catalog = discover(&home, &ws);
        let payload = activation_payload(&catalog.skills[0]).unwrap();
        assert!(
            payload.len() <= MAX_PAYLOAD_BYTES,
            "payload biner {} byte menembus cap",
            payload.len()
        );
        assert!(payload.contains("dari 300000 byte"), "total mentah asli");
        // Angka "menampilkan" = byte mentah terwakili: tiap U+FFFD di
        // payload mewakili tepat 1 byte 0xFF, jadi keduanya sama —
        // bukan panjang teks lossy-nya (3x lipat).
        let shown: usize = payload
            .split("menampilkan ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|n| n.parse().ok())
            .expect("label menampilkan");
        assert_eq!(shown, payload.matches('\u{fffd}').count());
        assert!(shown < MAX_PAYLOAD_BYTES / 2, "ekspansi lossy terhitung: {shown}");
    }

    #[test]
    fn load_body_binary_small_raw_lossy_over_budget_is_capped() {
        let (home, ws) = fixture("biner-kecil");
        let dir = home.join("skills/binerkecil");
        std::fs::create_dir_all(&dir).unwrap();
        let mut content =
            b"---\nname: binerkecil\ndescription: Skill biner kecil uji cap\n---\n".to_vec();
        content.extend(std::iter::repeat_n(0xFFu8, 10_000));
        content.push(b'\n');
        std::fs::write(dir.join("SKILL.md"), content).unwrap();
        let catalog = discover(&home, &ws);
        let loaded = load_body(&catalog.skills[0]).unwrap();
        assert!(loaded.len() <= MAX_BODY_BYTES, "loaded {} byte", loaded.len());
        assert!(loaded.contains("dari 10000 byte"), "label total mentah");
    }

    #[test]
    fn compatibility_oversize_is_invalid() {
        let (home, ws) = fixture("compat");
        write_skill(&home.join("skills"), "panjang",
            &format!("---\nname: panjang\ndescription: Uji compatibility panjang\ncompatibility: {}\n---\nisi\n", "y".repeat(501)));
        let catalog = discover(&home, &ws);
        assert!(catalog.skills.is_empty());
        assert!(catalog.invalid.iter().any(|i| i.reason.contains("compatibility")), "{:?}", catalog.invalid);
    }

    #[test]
    fn invalid_line_distinguishes_cleaning_and_cap_collisions() {
        let line = |label: &str, reason: &str| invalid_line(&InvalidSkill {
            label: label.to_string(),
            reason: reason.to_string(),
        });
        // Pembersihan spasi/`=` tidak menyatukan identitas berbeda.
        assert_ne!(line("a b", "x=y"), line("a-b", "x-y"));
        assert_ne!(line("sama", "sebab satu"), line("sama", "sebab-satu"));
        // Beda sesudah cap tampilan 160 char tetap baris berbeda.
        let long_a = format!("{}-ekor-a", "x".repeat(200));
        let long_b = format!("{}-ekor-b", "x".repeat(200));
        assert_ne!(line("sama", &long_a), line("sama", &long_b));
        let label_a = format!("{}-a", "y".repeat(200));
        let label_b = format!("{}-b", "y".repeat(200));
        assert_ne!(line(&label_a, "sebab"), line(&label_b, "sebab"));
        // Identitas mentah sama persis: baris sama (dedup sah).
        assert_eq!(line("a b", "x=y"), line("a b", "x=y"));
        let cleaned = line("a b", "x=y");
        assert!(cleaned.starts_with("guard: skill invalid nama=a-b sebab=x-y sidik="));
    }
}
