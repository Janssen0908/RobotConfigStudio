use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

/// Core module specs in canonical UI and merge order.
const CORE_MODULES: &[(&str, &str, &str)] = &[
    ("Robot", "R.BASIC", "整机基础"),
    ("Arm0", "R.A0", "机械臂 0"),
    ("Arm1", "R.A1", "机械臂 1"),
    ("Body", "R.B", "身体"),
    ("Head", "R.H", "头部"),
    ("AGV", "R.V", "底盘"),
];

/// Extra known prefixes preserved in canonical order when present in scanned INIs.
const EXTRA_KNOWN_ORDER: &[&str] = &["R.L", "R.R0", "R.R1"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IniSection {
    /// Section name without brackets, e.g. `R.A0.BASIC`.
    pub header: String,
    /// Full raw section block (LF-normalized), including `[header]` and any comments/lines.
    pub raw: String,
}

impl IniSection {
    /// Lines after the `[header]` line, used for display inside collapsible cards.
    pub fn body(&self) -> &str {
        match self.raw.find('\n') {
            Some(pos) => &self.raw[pos + 1..],
            None => "",
        }
    }

    pub fn body_line_count(&self) -> usize {
        let body = self.body();
        if body.is_empty() {
            0
        } else {
            body.lines().count()
        }
    }

    /// True if this section belongs in the leading `*.BASIC` header block of `robot.ini`.
    /// Note: `[R.V.BASIC]` stays grouped with `[R.V.MECH]` at the tail like real Luna configs.
    fn is_leading_basic(&self) -> bool {
        let upper = self.header.to_ascii_uppercase();
        if upper == "R.BASIC" {
            return true;
        }
        if upper == "R.V.BASIC" {
            return false;
        }
        let mut parts = upper.split('.');
        matches!(
            (parts.next(), parts.next(), parts.next(), parts.next()),
            (Some("R"), Some(_), Some("BASIC"), None)
        )
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub source_path: PathBuf,
    /// Display name relative to the opened root directory (with `/` separators).
    pub source_name: String,
    pub sections: Vec<IniSection>,
}

impl Candidate {
    pub fn text(&self) -> String {
        join_sections(&self.sections)
    }

    pub fn line_count(&self) -> usize {
        self.sections.iter().map(|s| s.raw.lines().count()).sum()
    }
}

#[derive(Clone, Debug)]
pub struct ModuleCategory {
    pub id: String,
    pub tag: String,
    pub subtitle: String,
    pub is_core: bool,
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Debug)]
pub struct Library {
    pub source_files: Vec<PathBuf>,
    pub modules: Vec<ModuleCategory>,
}

/// Maps a section header like `R.A0.L0.DH` or `R.BASIC` to `(id, tag, subtitle, is_core)`.
pub fn classify_section(header: &str) -> (String, String, String, bool) {
    let trimmed = header.trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper == "R.BASIC" {
        return ("Robot".into(), "R.BASIC".into(), "整机基础".into(), true);
    }
    if let Some(rest) = upper.strip_prefix("R.") {
        let prefix = rest.split('.').next().unwrap_or("");
        match prefix {
            "A0" => return ("Arm0".into(), "R.A0".into(), "机械臂 0".into(), true),
            "A1" => return ("Arm1".into(), "R.A1".into(), "机械臂 1".into(), true),
            "B" => return ("Body".into(), "R.B".into(), "身体".into(), true),
            "H" => return ("Head".into(), "R.H".into(), "头部".into(), true),
            "V" => return ("AGV".into(), "R.V".into(), "底盘".into(), true),
            other if !other.is_empty() => {
                let tag = format!("R.{other}");
                return (tag.clone(), tag, "扩展模块".into(), false);
            }
            _ => {}
        }
    }
    ("Other".into(), "OTHER".into(), "其他节".into(), false)
}

fn module_sort_key(id: &str) -> (u8, usize, String) {
    if let Some(pos) = CORE_MODULES.iter().position(|(k, _, _)| *k == id) {
        return (0, pos, id.to_string());
    }
    if let Some(pos) = EXTRA_KNOWN_ORDER.iter().position(|k| *k == id) {
        return (1, pos, id.to_string());
    }
    if id == "Other" {
        return (3, 0, id.to_string());
    }
    (2, 0, id.to_string())
}

/// Merge order puts `AGV` (`R.V.*`) after `R.L / R.R0 / R.R1` so output matches real `robot.ini` layout.
fn merge_order_key(id: &str) -> (u8, usize, String) {
    match id {
        "Robot" => (0, 0, id.to_string()),
        "Arm0" => (0, 1, id.to_string()),
        "Arm1" => (0, 2, id.to_string()),
        "Body" => (0, 3, id.to_string()),
        "Head" => (0, 4, id.to_string()),
        "R.L" => (0, 5, id.to_string()),
        "R.R0" => (0, 6, id.to_string()),
        "R.R1" => (0, 7, id.to_string()),
        "AGV" => (2, 0, id.to_string()),
        "Other" => (3, 0, id.to_string()),
        _ => (1, 0, id.to_string()),
    }
}

/// Parse an INI document purely by `[Section]` headers, preserving exact comments and lines.
pub fn parse_sections(text: &str) -> Vec<IniSection> {
    let cleaned = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut sections: Vec<IniSection> = Vec::new();
    let mut preamble: Vec<&str> = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();

    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() > 2 {
            if let Some(header) = current_header.take() {
                sections.push(IniSection {
                    header,
                    raw: trim_trailing_blank_lines(&current_lines),
                });
                current_lines.clear();
            }
            let header = trimmed[1..trimmed.len() - 1].trim().to_string();
            if !preamble.is_empty() {
                current_lines.append(&mut preamble);
            }
            current_lines.push(line);
            current_header = Some(header);
        } else if current_header.is_some() {
            current_lines.push(line);
        } else if !trimmed.is_empty() {
            preamble.push(line);
        }
    }

    if let Some(header) = current_header {
        sections.push(IniSection {
            header,
            raw: trim_trailing_blank_lines(&current_lines),
        });
    } else if !preamble.is_empty() {
        sections.push(IniSection {
            header: "RAW".into(),
            raw: preamble.join("\n"),
        });
    }

    sections
}

fn trim_trailing_blank_lines(lines: &[&str]) -> String {
    let mut end = lines.len();
    while end > 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    lines[..end].join("\n")
}

pub fn join_sections(sections: &[IniSection]) -> String {
    sections
        .iter()
        .map(|s| s.raw.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_text_lossy(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}

fn collect_ini_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            let hidden = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with('.'));
            if !hidden {
                collect_ini_files(&path, out)?;
            }
        } else if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
            && !path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("robot.ini"))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Recursively scan all `.ini` files under `root` and split/group their sections by module prefix.
/// Works seamlessly on both whole-machine INI directories (`cfg_default/*.ini`) and pre-split folder layouts.
pub fn scan(root: &Path) -> io::Result<Library> {
    let mut source_files = Vec::new();
    collect_ini_files(root, &mut source_files)?;
    if source_files.is_empty() {
        return Err(io::Error::other(
            "所选目录及其子目录中未找到任何 .ini 配置文件。",
        ));
    }

    let mut meta: HashMap<String, (String, String, bool)> = HashMap::new();
    for &(id, tag, subtitle) in CORE_MODULES {
        meta.insert(id.into(), (tag.into(), subtitle.into(), true));
    }
    let mut grouped: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    for &(id, _, _) in CORE_MODULES {
        grouped.insert(id.into(), Vec::new());
    }

    for path in &source_files {
        let text = match read_text_lossy(path) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let sections = parse_sections(&text);
        if sections.is_empty() {
            continue;
        }
        let source_name = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");

        let mut per_module: BTreeMap<String, Vec<IniSection>> = BTreeMap::new();
        for section in sections {
            let (id, tag, subtitle, is_core) = classify_section(&section.header);
            meta.entry(id.clone()).or_insert((tag, subtitle, is_core));
            per_module.entry(id).or_default().push(section);
        }

        for (id, secs) in per_module {
            grouped.entry(id).or_default().push(Candidate {
                source_path: path.clone(),
                source_name: source_name.clone(),
                sections: secs,
            });
        }
    }

    let mut keys: Vec<String> = grouped.keys().cloned().collect();
    keys.sort_by_key(|k| module_sort_key(k));

    let mut modules = Vec::new();
    for id in keys {
        let candidates = grouped.remove(&id).unwrap_or_default();
        let (tag, subtitle, is_core) = meta
            .get(&id)
            .cloned()
            .unwrap_or_else(|| (id.clone(), "扩展模块".into(), false));
        // Always keep core modules visible even if empty, and include any non-empty extra modules.
        if is_core || !candidates.is_empty() {
            modules.push(ModuleCategory {
                id,
                tag,
                subtitle,
                is_core,
                candidates,
            });
        }
    }

    if modules.iter().all(|m| m.candidates.is_empty()) {
        return Err(io::Error::other(
            "目录中的 .ini 文件未包含可识别的 [Section] 配置节。",
        ));
    }

    Ok(Library {
        source_files,
        modules,
    })
}

/// Merge selected module texts into a complete `robot.ini`.
/// Keeps all non-AGV `*.BASIC` sections at the top, followed by module details, and `AGV (R.V.*)` at the tail,
/// matching the exact structure of real controller `robot.ini` files.
pub fn merge_modules<'a>(selected: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut items: Vec<(&'a str, Vec<IniSection>)> = selected
        .into_iter()
        .filter_map(|(id, text)| {
            let secs = parse_sections(text);
            (!secs.is_empty()).then_some((id, secs))
        })
        .collect();

    items.sort_by_key(|(id, _)| merge_order_key(id));

    let mut leading_basics: Vec<String> = Vec::new();
    let mut body_sections: Vec<String> = Vec::new();
    let mut tail_sections: Vec<String> = Vec::new();

    for (id, secs) in items {
        let is_tail = id == "AGV" || id == "Other";
        for sec in secs {
            if is_tail {
                tail_sections.push(sec.raw);
            } else if sec.is_leading_basic() {
                leading_basics.push(sec.raw);
            } else {
                body_sections.push(sec.raw);
            }
        }
    }

    let mut all =
        Vec::with_capacity(leading_basics.len() + body_sections.len() + tail_sections.len());
    all.extend(leading_basics);
    all.extend(body_sections);
    all.extend(tail_sections);
    all.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_classify_mixed_sections() {
        let sample = "\u{feff}[R.BASIC]\nName=Luna\n[R.A0.BASIC]\nDof=7\n[R.H.BASIC]\nDof=2\n[R.A0.CTRL]\nK=1\n[R.V.BASIC]\nValid=1\n[R.V.MECH]\nM=90\n";
        let secs = parse_sections(sample);
        assert_eq!(secs.len(), 6);
        assert_eq!(classify_section(&secs[0].header).0, "Robot");
        assert_eq!(classify_section(&secs[1].header).0, "Arm0");
        assert_eq!(classify_section(&secs[2].header).0, "Head");
        assert_eq!(classify_section(&secs[3].header).0, "Arm0");
        assert_eq!(classify_section(&secs[4].header).0, "AGV");
        assert_eq!(classify_section(&secs[5].header).0, "AGV");
    }

    #[test]
    fn merge_restores_canonical_basic_first_order() {
        let robot = "[R.BASIC]\nName=Luna";
        let arm0 = "[R.A0.BASIC]\nDof=7\n[R.A0.CTRL]\nA=1";
        let head = "[R.H.BASIC]\nDof=2\n[R.H.L0.BASIC]\nVel=180";
        let agv = "[R.V.BASIC]\nValid=1\n[R.V.MECH]\nM=90";

        let merged = merge_modules([
            ("AGV", agv),
            ("Head", head),
            ("Arm0", arm0),
            ("Robot", robot),
        ]);
        assert_eq!(
            merged,
            "[R.BASIC]\nName=Luna\n[R.A0.BASIC]\nDof=7\n[R.H.BASIC]\nDof=2\n[R.A0.CTRL]\nA=1\n[R.H.L0.BASIC]\nVel=180\n[R.V.BASIC]\nValid=1\n[R.V.MECH]\nM=90"
        );
    }

    #[test]
    fn roundtrip_real_config_file_if_present() -> io::Result<()> {
        let cfg_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("config_file")
            .join("cfg_default");
        if !cfg_dir.is_dir() {
            return Ok(());
        }
        let lib = scan(&cfg_dir)?;
        assert_eq!(lib.source_files.len(), 16);
        let agv = lib.modules.iter().find(|m| m.id == "AGV").unwrap();
        assert_eq!(agv.candidates.len(), 4);

        // Selecting the exact same Luna V3 file across all modules must reproduce it line-for-line.
        let target = "GentoLuna-V3.0_M6SLC-615-B-V1.0.ini";
        let picked: Vec<(&str, String)> = lib
            .modules
            .iter()
            .filter_map(|m| {
                m.candidates
                    .iter()
                    .find(|c| c.source_name == target)
                    .map(|c| (m.id.as_str(), c.text()))
            })
            .collect();
        let merged = merge_modules(picked.iter().map(|(id, text)| (*id, text.as_str())));
        let original = fs::read_to_string(cfg_dir.join(target))?
            .replace("\r\n", "\n")
            .trim_end_matches('\n')
            .to_string();
        assert_eq!(merged, original);

        // Scanning parent `config_file/` must ignore `cfg/robot.ini` and still find only the 16 templates.
        let parent_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config_file");
        let parent_lib = scan(&parent_dir)?;
        assert_eq!(parent_lib.source_files.len(), 16);
        assert!(parent_lib.source_files.iter().all(|p| {
            !p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("robot.ini"))
        }));
        Ok(())
    }

    #[test]
    fn scan_supports_presplit_subdirectories_too() -> io::Result<()> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("split-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Head"))?;
        fs::create_dir_all(root.join("Robot"))?;
        fs::write(root.join("Robot/Base.ini"), "[R.BASIC]\nName=Test\n")?;
        fs::write(root.join("Head/无头.INI"), "[R.H.BASIC]\nDof=0\n")?;

        let lib = scan(&root)?;
        let robot = lib.modules.iter().find(|m| m.id == "Robot").unwrap();
        let head = lib.modules.iter().find(|m| m.id == "Head").unwrap();
        assert_eq!(robot.candidates.len(), 1);
        assert_eq!(robot.candidates[0].source_name, "Robot/Base.ini");
        assert_eq!(head.candidates.len(), 1);
        assert_eq!(head.candidates[0].source_name, "Head/无头.INI");

        fs::remove_dir_all(root)
    }
}
