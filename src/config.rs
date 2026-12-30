use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

/// Core module specs in canonical UI and merge order: `(id, section_tag, subtitle)`.
const CORE_MODULES: &[(&str, &str, &str)] = &[
    ("Robot", "R.BASIC", "整机基础"),
    ("Arm0", "R.A0", "机械臂 0"),
    ("Arm1", "R.A1", "机械臂 1"),
    ("Body", "R.B", "身体"),
    ("Head", "R.H", "头部"),
    ("AGV", "R.V", "底盘"),
];

/// Extra known prefixes preserved in canonical order when present.
const EXTRA_KNOWN_ORDER: &[&str] = &["R.L", "R.R0", "R.R1"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IniSection {
    /// Section name without brackets, e.g. `R.A0.BASIC`.
    pub header: String,
    /// Full raw section block (LF-normalized, no BOM), including `[header]` and any comments/lines.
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
    /// `[R.V.BASIC]` stays grouped with `[R.V.MECH]` at the tail like real Luna configs.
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
    /// Display name relative to its module folder (modular mode) or root (auto-split mode).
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
    /// True when loaded from a directory-structured modular library (`Robot/`, `Arm0/`, ...).
    pub is_modular_dir: bool,
}

fn known_module_meta(name: &str) -> Option<(String, String, String, bool)> {
    for &(id, tag, subtitle) in CORE_MODULES {
        if name.eq_ignore_ascii_case(id) {
            return Some((id.into(), tag.into(), subtitle.into(), true));
        }
    }
    for &extra in EXTRA_KNOWN_ORDER {
        if name.eq_ignore_ascii_case(extra) {
            return Some((extra.into(), extra.into(), "扩展模块".into(), false));
        }
    }
    None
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
    if let Some(pos) = CORE_MODULES
        .iter()
        .position(|(k, _, _)| k.eq_ignore_ascii_case(id))
    {
        return (0, pos, id.to_ascii_lowercase());
    }
    if let Some(pos) = EXTRA_KNOWN_ORDER
        .iter()
        .position(|k| k.eq_ignore_ascii_case(id))
    {
        return (1, pos, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Other") {
        return (3, 0, id.to_ascii_lowercase());
    }
    (2, 0, id.to_ascii_lowercase())
}

/// Merge order puts `AGV` (`R.V.*`) after `R.L / R.R0 / R.R1` so output matches real `robot.ini` layout.
fn merge_order_key(id: &str) -> (u8, usize, String) {
    if id.eq_ignore_ascii_case("Robot") {
        return (0, 0, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Arm0") {
        return (0, 1, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Arm1") {
        return (0, 2, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Body") {
        return (0, 3, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Head") {
        return (0, 4, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("R.L") {
        return (0, 5, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("R.R0") {
        return (0, 6, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("R.R1") {
        return (0, 7, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("AGV") {
        return (2, 0, id.to_ascii_lowercase());
    }
    if id.eq_ignore_ascii_case("Other") {
        return (3, 0, id.to_ascii_lowercase());
    }
    (1, 0, id.to_ascii_lowercase())
}

/// Normalize text to Linux-safe UTF-8 (no BOM, pure LF `\n`).
pub fn normalize_linux_text(text: &str) -> String {
    text.replace('\u{feff}', "")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// Convert merged INI text into guaranteed Linux-ready raw bytes:
/// UTF-8 without BOM, strictly `\n` (zero `\r` bytes), and a single trailing `\n`.
pub fn to_linux_ini_bytes(text: &str) -> Vec<u8> {
    let mut clean = normalize_linux_text(text);
    while clean.ends_with('\n') {
        clean.pop();
    }
    if !clean.is_empty() {
        clean.push('\n');
    }
    clean.into_bytes()
}

/// Parse an INI document purely by `[Section]` headers, preserving comments and lines as Linux LF.
pub fn parse_sections(text: &str) -> Vec<IniSection> {
    let cleaned = normalize_linux_text(text);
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

fn is_template_ini(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
        && !path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("robot.ini"))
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
        } else if is_template_ini(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// Detect whether `root` is organized as a modular subdirectory library (`Robot/`, `Arm0/`, ...).
fn scan_modular_subdirs(root: &Path) -> io::Result<Option<Library>> {
    let mut entries = fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());

    let mut subdirs: Vec<(String, PathBuf, Vec<PathBuf>)> = Vec::new();
    for entry in entries {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let mut files = Vec::new();
        collect_ini_files(&path, &mut files)?;
        if !files.is_empty() || known_module_meta(&name).is_some() {
            subdirs.push((name, path, files));
        }
    }

    let known_dir_count = subdirs
        .iter()
        .filter(|(name, _, _)| known_module_meta(name).is_some())
        .count();
    let populated_dir_count = subdirs.iter().filter(|(_, _, f)| !f.is_empty()).count();

    // Treat as modular directory library if we see any known module folder (Robot/Arm0/...)
    // or >= 2 populated module folders whose files are direct children (not nested container dirs like `config_file/`).
    let has_direct_ini_in_subdirs = subdirs.iter().any(|(_, dir, files)| {
        files
            .iter()
            .any(|f| f.parent().is_some_and(|p| p == dir.as_path()))
    });
    if !(known_dir_count >= 1 || (populated_dir_count >= 2 && has_direct_ini_in_subdirs)) {
        return Ok(None);
    }

    let mut source_files = Vec::new();
    let mut modules = Vec::new();
    for (dir_name, dir_path, files) in subdirs {
        let (id, tag, subtitle, is_core) = known_module_meta(&dir_name).unwrap_or_else(|| {
            (
                dir_name.clone(),
                dir_name.clone(),
                "自定义模块".into(),
                false,
            )
        });
        let mut candidates = Vec::new();
        for path in files {
            let text = match read_text_lossy(&path) {
                Ok(t) => t,
                Err(_) => continue,
            };
            let sections = parse_sections(&text);
            if sections.is_empty() {
                continue;
            }
            let source_name = path
                .strip_prefix(&dir_path)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            source_files.push(path.clone());
            candidates.push(Candidate {
                source_path: path,
                source_name,
                sections,
            });
        }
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

    if source_files.is_empty() {
        return Ok(None);
    }

    modules.sort_by_key(|m| module_sort_key(&m.id));
    Ok(Some(Library {
        source_files,
        modules,
        is_modular_dir: true,
    }))
}

/// Scan `root` for INI modules.
/// - Primary mode: directory-structured modular library (`Robot/*.ini`, `Arm0/*.ini`, `Head/*.ini`, ...).
/// - Compatibility fallback: flat whole-machine INI directory (`cfg_default/*.ini`), auto-split by `[Section]` prefix.
pub fn scan(root: &Path) -> io::Result<Library> {
    if let Some(modular) = scan_modular_subdirs(root)? {
        return Ok(modular);
    }

    let mut source_files = Vec::new();
    collect_ini_files(root, &mut source_files)?;
    if source_files.is_empty() {
        return Err(io::Error::other(
            "所选目录及其子目录中未找到任何 .ini 模板文件。",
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
        is_modular_dir: false,
    })
}

/// Merge selected module texts into a Linux-ready `robot.ini`:
/// - UTF-8 without BOM
/// - Pure LF (`\n`) line endings with a single trailing `\n`
/// - Canonical controller layout: non-AGV `*.BASIC` first, module details next, `AGV (R.V.*)` at tail.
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
        let is_tail = id.eq_ignore_ascii_case("AGV") || id.eq_ignore_ascii_case("Other");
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
    if all.is_empty() {
        return String::new();
    }
    let mut out = all.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_classify_mixed_sections() {
        let sample = "\u{feff}[R.BASIC]\r\nName=Luna\r\n[R.A0.BASIC]\nDof=7\n[R.H.BASIC]\nDof=2\n[R.A0.CTRL]\nK=1\n[R.V.BASIC]\nValid=1\n[R.V.MECH]\nM=90\n";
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
    fn merge_outputs_linux_utf8_no_bom_lf_with_trailing_newline() {
        let robot = "\u{feff}[R.BASIC]\r\n; 中文注释\r\nName=Luna\r\n";
        let arm0 = "[R.A0.BASIC]\r\nDof=7\r\n[R.A0.CTRL]\r\nA=1";
        let head = "[R.H.BASIC]\rDof=2\r[R.H.L0.BASIC]\rVel=180";
        let agv = "[R.V.BASIC]\r\nValid=1\r\n[R.V.MECH]\r\nM=90";

        let merged = merge_modules([
            ("AGV", agv),
            ("Head", head),
            ("Arm0", arm0),
            ("Robot", robot),
        ]);
        assert!(!merged.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(!merged.as_bytes().contains(&b'\r'));
        assert!(merged.ends_with('\n'));
        assert!(!merged.ends_with("\n\n"));
        assert_eq!(
            merged,
            "[R.BASIC]\n; 中文注释\nName=Luna\n[R.A0.BASIC]\nDof=7\n[R.H.BASIC]\nDof=2\n[R.A0.CTRL]\nA=1\n[R.H.L0.BASIC]\nVel=180\n[R.V.BASIC]\nValid=1\n[R.V.MECH]\nM=90\n"
        );
    }

    #[test]
    fn exported_disk_file_has_zero_cr_no_bom_and_lf_only() -> io::Result<()> {
        let dirty = "\u{feff}[R.BASIC]\r\nName=Luna\r\n[R.H.BASIC]\rDof=2\r\n\r\n";
        let bytes = to_linux_ini_bytes(dirty);
        let out_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("lf-verify-{}.ini", std::process::id()));
        fs::write(&out_path, &bytes)?;
        let disk_bytes = fs::read(&out_path)?;
        let _ = fs::remove_file(&out_path);

        assert!(!disk_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(!disk_bytes.contains(&b'\r'));
        assert!(disk_bytes.contains(&b'\n'));
        assert!(disk_bytes.ends_with(b"\n"));
        assert!(!disk_bytes.ends_with(b"\n\n"));
        assert_eq!(
            std::str::from_utf8(&disk_bytes).unwrap(),
            "[R.BASIC]\nName=Luna\n[R.H.BASIC]\nDof=2\n"
        );
        Ok(())
    }

    #[test]
    fn scan_modular_directory_keeps_blocks_intact_and_supports_custom_folders() -> io::Result<()> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("modular-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Robot"))?;
        fs::create_dir_all(root.join("Head"))?;
        fs::create_dir_all(root.join("Gripper"))?;
        fs::write(
            root.join("Robot/Base.ini"),
            "[R.BASIC]\r\nName=Test\r\n[R.L.BASIC]\r\nDof=0\r\n",
        )?;
        fs::write(root.join("Head/无头.INI"), "[R.H.BASIC]\nDof=0\n")?;
        fs::write(root.join("Gripper/Claw.ini"), "[GRIPPER]\nForce=10\n")?;
        fs::write(root.join("robot.ini"), "[R.BASIC]\nName=Ignored\n")?;

        let lib = scan(&root)?;
        assert!(lib.is_modular_dir);
        let robot = lib.modules.iter().find(|m| m.id == "Robot").unwrap();
        let head = lib.modules.iter().find(|m| m.id == "Head").unwrap();
        let gripper = lib.modules.iter().find(|m| m.id == "Gripper").unwrap();
        // Robot/Base.ini keeps both [R.BASIC] and [R.L.BASIC] intact inside Robot
        assert_eq!(robot.candidates.len(), 1);
        assert_eq!(robot.candidates[0].source_name, "Base.ini");
        assert_eq!(robot.candidates[0].sections.len(), 2);
        assert_eq!(head.candidates[0].source_name, "无头.INI");
        assert_eq!(gripper.candidates[0].source_name, "Claw.ini");

        fs::remove_dir_all(root)
    }

    #[test]
    fn roundtrip_real_configs_if_present() -> io::Result<()> {
        let cfg_default = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("config_file")
            .join("cfg_default");
        if !cfg_default.is_dir() {
            return Ok(());
        }
        let lib = scan(&cfg_default)?;
        assert!(!lib.is_modular_dir);
        assert_eq!(lib.source_files.len(), 16);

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
        let mut original = fs::read_to_string(cfg_default.join(target))?
            .replace("\r\n", "\n")
            .trim_end_matches('\n')
            .to_string();
        original.push('\n');
        assert_eq!(merged, original);

        // If `config_file/cfg_modular` has been generated, verify modular mode roundtrip too.
        let cfg_modular = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("config_file")
            .join("cfg_modular");
        if cfg_modular.is_dir() {
            let mod_lib = scan(&cfg_modular)?;
            assert!(mod_lib.is_modular_dir);
            assert!(mod_lib.modules.len() >= 9);
            let picks = [
                ("Robot", "GentoLuna-V3.0_M6SLC-615-B-V1.0.ini"),
                ("Arm0", "GentoLuna-V2-V3_M6SLC-615-B-V1.0.ini"),
                ("Arm1", "GentoLuna-V2-V3_M6SLC-615-B-V1.0.ini"),
                ("Body", "GentoLuna-V3.0.ini"),
                ("Head", "GentoLuna-V3.0.ini"),
                ("AGV", "GentoLuna-AGV.ini"),
                ("R.L", "None-Dof0.ini"),
                ("R.R0", "None-Dof0.ini"),
                ("R.R1", "None-Dof0.ini"),
            ];
            let mod_picked: Vec<(&str, String)> = picks
                .iter()
                .map(|&(mid, fname)| {
                    let m = mod_lib.modules.iter().find(|m| m.id == mid).unwrap();
                    let c = m
                        .candidates
                        .iter()
                        .find(|c| c.source_name == fname)
                        .unwrap();
                    (mid, c.text())
                })
                .collect();
            let mod_merged =
                merge_modules(mod_picked.iter().map(|(id, text)| (*id, text.as_str())));
            assert_eq!(mod_merged, original);
        }

        Ok(())
    }
}
