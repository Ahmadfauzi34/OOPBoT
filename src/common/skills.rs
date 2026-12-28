//! Skill standar tahap 1: discovery + progressive disclosure.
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
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_CATALOG_CHARS: usize = 4_000;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_BODY_CHARS: usize = 16_000;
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

/// Parse frontmatter `---` sederhana: name/description/allowed-tools.
/// Kembalikan (name, description, allowed_tools, body).
fn parse_skill(text: &str) -> Result<(String, String, Vec<String>, String), String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Err("frontmatter tidak ada".into());
    }
    let (mut name, mut description, mut allowed) = (None, None, Vec::new());
    let mut body_start = None;
    let mut offset = text.lines().next().map_or(0, |l| l.len() + 1);
    let mut lines = lines.peekable();
    while let Some(line) = lines.next() {
        offset += line.len() + 1;
        if line.trim() == "---" {
            body_start = Some(offset.min(text.len()));
            break;
        }
        let Some((key, raw_value)) = line.split_once(':') else {
            continue;
        };
        // YAML block scalar standar: `description: >` (folded) / `|`
        // (literal), isi baris terindentasi berikutnya.
        let raw_trim = raw_value.trim();
        let owned_value;
        let value = if matches!(raw_trim, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let folded = raw_trim.starts_with('>');
            let mut parts: Vec<String> = Vec::new();
            while let Some(next) = lines.peek() {
                if next.trim() == "---" || (!next.is_empty() && !next.starts_with([' ', '\t'])) {
                    break;
                }
                let next = lines.next().unwrap();
                offset += next.len() + 1;
                parts.push(next.trim().to_string());
            }
            while parts.last().is_some_and(|p| p.is_empty()) {
                parts.pop();
            }
            owned_value = if folded {
                parts.join(" ")
            } else {
                parts.join("\n")
            };
            owned_value.trim()
        } else {
            raw_trim.trim_matches('"').trim_matches('\'')
        };
        match key.trim() {
            "name" => name = Some(value.to_string()),
            "description" => description = Some(value.to_string()),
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
    Ok((name, description, allowed, text[body_start..].to_string()))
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
            Ok((name, description, allowed_tools, _body)) => {
                let reason = if !valid_name(&name) {
                    Some("name tidak valid (kecil/digit/strip)")
                } else if name != folder {
                    Some("name tidak cocok nama folder")
                } else if description.chars().count() > MAX_DESCRIPTION_CHARS {
                    Some("description melewati 1024 karakter")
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
         loaded only when the prompt matches its description or the user \
         calls `/<skill-name>`. `allowed-tools` in a skill is a \
         declaration, not permission — existing tool confirmation cards \
         still apply unchanged.",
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
                skill.description
            ),
        );
    }
    for inv in &catalog.invalid {
        push_capped(
            &mut out,
            format!("\n- [invalid skill: {} — {}]", inv.label, inv.reason),
        );
    }
    for name in &catalog.shadowed {
        push_capped(&mut out, format!("\n- [shadowed skill: {name}]"));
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

/// Muat isi SKILL.md saat aktivasi, ber-cap berpenanda. `None` bila
/// file hilang/rusak sejak discovery — aktivasi gagal jujur.
pub(crate) fn load_body(skill: &Skill) -> Option<String> {
    let mut raw = Vec::new();
    std::fs::File::open(&skill.path)
        .ok()?
        .take(MAX_READ_BYTES)
        .read_to_end(&mut raw)
        .ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (_n, _d, _a, body) = parse_skill(&text).ok()?;
    let body = body.trim();
    if body.chars().count() > MAX_BODY_CHARS {
        let shown: String = body.chars().take(MAX_BODY_CHARS).collect();
        Some(format!(
            "{shown}\n\n[truncated: showing first {MAX_BODY_CHARS} chars of SKILL.md]"
        ))
    } else {
        Some(body.to_string())
    }
}

pub(crate) fn activation_line(skill: &Skill, cara: &str) -> String {
    format!(
        "guard: skill aktif nama={} sumber={} cara={}",
        skill.name,
        skill.source.label(),
        cara
    )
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
}
