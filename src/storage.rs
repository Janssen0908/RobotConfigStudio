//! Saving module files is separate from exporting a merged robot.ini.
use crate::config;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn is_backup(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".backup"))
}

pub fn backup_path(root: &Path, source: &Path) -> io::Result<PathBuf> {
    let relative = source.strip_prefix(root).map_err(io::Error::other)?;
    if is_backup(source)
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(io::Error::other("不能修改备份目录或配置库外的文件"));
    }
    Ok(root.join(".backup").join(relative))
}

pub fn editor_text(original: &str) -> String {
    original
        .strip_prefix('\u{feff}')
        .unwrap_or(original)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

pub fn valid_module(text: &str) -> bool {
    let sections = config::parse_sections(text);
    !text.contains('\0') && !sections.is_empty() && sections.iter().all(|s| !s.header.is_empty())
}

// Keep the source encoding and line endings. Only the merged export mandates LF.
pub fn module_text(original: &str, edited: &str) -> io::Result<String> {
    if !valid_module(edited) {
        return Err(io::Error::other("内容无效，请保留有效的 [Section] 节"));
    }
    let mut text = editor_text(edited);
    if original.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    } else if original.contains('\r') {
        text = text.replace('\n', "\r");
    }
    if original.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    Ok(text)
}

// Stage in the same directory so a failed write never truncates a working INI.
fn stage(path: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("无效的保存路径"))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn write_output(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if is_backup(path) || is_backup(&config::template_path_key(path)?) {
        return Err(io::Error::other("不能覆盖初始备份"));
    }
    stage(path, bytes)?.persist(path).map_err(|err| err.error)?;
    Ok(())
}

pub fn update_module(
    root: &Path,
    source: &Path,
    expected: &str,
    edit: Option<&str>,
) -> io::Result<String> {
    let backup = backup_path(root, source)?;
    if !config::template_path_key(source)?.starts_with(config::template_path_key(root)?)
        || config::is_symlink_or_reparse(source)
    {
        return Err(io::Error::other("源文件位置已改变，请刷新目录"));
    }
    if backup
        .ancestors()
        .take_while(|p| *p != root)
        .any(config::is_symlink_or_reparse)
    {
        return Err(io::Error::other("备份路径包含链接，无法安全写入"));
    }
    let check_source = || -> io::Result<()> {
        if fs::read(source)? != expected.as_bytes() {
            return Err(io::Error::other(
                "原文件已在外部修改，请先另存副本，刷新后再处理",
            ));
        }
        Ok(())
    };
    check_source()?;
    let text = if let Some(edit) = edit {
        let text = module_text(expected, edit)?;
        if !backup.try_exists()? {
            fs::create_dir_all(backup.parent().unwrap())?;
            stage(&backup, expected.as_bytes())?
                .persist_noclobber(&backup)
                .map_err(|err| err.error)?;
        } else if !valid_module(&fs::read_to_string(&backup)?) {
            return Err(io::Error::other("初始备份无效，未覆盖原文件"));
        }
        text
    } else {
        let original = fs::read_to_string(&backup)?;
        if !valid_module(&original) {
            return Err(io::Error::other("初始备份无效，未重置"));
        }
        original
    };
    let staged = stage(source, text.as_bytes())?;
    check_source()?;
    staged.persist(source).map_err(|err| err.error)?;
    Ok(text)
}
