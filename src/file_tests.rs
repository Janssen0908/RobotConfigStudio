use super::{Studio, config, storage};
use std::{fs, io, path::Path};
use tempfile::TempDir;

const INITIAL: &str = "\u{feff}; 初始值\r\n\r\n[R.BASIC]\r\nName=Old\r\n\r\n";
const EDIT: &str = "; 初始值\n\n[R.BASIC]\nName=Edited\n\n";

fn open(root: &Path) -> io::Result<Studio> {
    let mut app = Studio::default();
    assert!(app.apply_loaded_library(root.to_owned(), config::scan(root)?, 0));
    Ok(app)
}

fn setup() -> io::Result<(TempDir, Studio)> {
    let dir = tempfile::tempdir_in(Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))?;
    let root = dir.path().join("cfg_modular");
    fs::create_dir_all(root.join("Robot/V3"))?;
    fs::write(root.join("Robot/V3/a.ini"), INITIAL)?;
    fs::write(root.join("Robot/V3/b.ini"), "[R.BASIC]\nName=B\n")?;
    Ok((dir, open(&root)?))
}

#[test]
fn save_twice_then_reopen_and_reset_exact_original() -> io::Result<()> {
    let (_dir, mut app) = setup()?;
    let source = app.root.join("Robot/V3/a.ini");
    let backup = app.root.join(".backup/Robot/V3/a.ini");
    assert!(!app.current().unwrap().has_backup);
    app.record_edit(&source, EDIT.into());
    assert_eq!(app.selected_count(), 0);
    assert!(!backup.exists());
    app.save_current();
    assert!(!app.has_modifications(), "{}", app.status);
    assert_eq!(
        fs::read_to_string(&source)?,
        INITIAL.replace("Old", "Edited")
    );
    assert_eq!(fs::read_to_string(&backup)?, INITIAL);
    app.record_edit(&source, EDIT.replace("Edited", "Again"));
    app.save_current();
    assert_eq!(
        fs::read_to_string(&source)?,
        INITIAL.replace("Old", "Again")
    );
    let mut reopened = open(&app.root)?;
    assert_eq!(reopened.source_files.len(), 2);
    assert!(reopened.current().unwrap().has_backup);
    reopened.record_edit(&source, EDIT.into());
    reopened.write_module(&source, true)?;
    assert!(!reopened.has_modifications());
    assert_eq!(fs::read_to_string(&source)?, INITIAL);
    assert_eq!(fs::read_to_string(&backup)?, INITIAL);
    assert_eq!(
        reopened.file_text(reopened.current().unwrap()),
        storage::editor_text(INITIAL)
    );
    Ok(())
}

#[test]
fn independent_drafts_export_copy_save_and_undo() -> io::Result<()> {
    let (dir, mut app) = setup()?;
    let a = app.root.join("Robot/V3/a.ini");
    let b = app.root.join("Robot/V3/b.ini");
    let original_b = fs::read(&b)?;
    app.select_file(Some(0));
    app.record_edit(&a, EDIT.into());
    app.slots[0].inspected = Some(1);
    app.record_edit(&b, "[R.BASIC]\nName=Second\n".into());
    app.refresh_slots(config::scan(&app.root)?);
    assert_eq!(app.drafts.len(), 2);
    assert_eq!(app.current().unwrap().source_path, b);
    let export = dir.path().join("robot.ini");
    app.write_export(export.clone(), app.combined().unwrap());
    let merged = fs::read_to_string(export)?;
    assert!(merged.contains("Name=Edited") && !merged.contains("Second"));
    assert!(!merged.contains('\r') && !merged.starts_with('\u{feff}'));
    assert_eq!(app.drafts.len(), 2);
    assert_eq!(fs::read_to_string(&a)?, INITIAL);
    assert!(app.save_copy(a.clone()).is_err());
    let copy = dir.path().join("copy.ini");
    app.save_copy(copy.clone())?;
    assert!(fs::read_to_string(copy)?.contains("Second"));
    assert_eq!(fs::read(&b)?, original_b);
    assert_eq!(app.drafts.len(), 2);
    app.save_current();
    assert!(fs::read_to_string(&b)?.contains("Second"));
    assert_eq!(app.drafts.len(), 1);
    assert_eq!(app.slots[0].selected_file().unwrap().source_path, a);
    app.select_file(None);
    app.slots[0].inspected = Some(0);
    app.undo_file();
    assert!(!app.has_modifications());
    assert_eq!(fs::read_to_string(&a)?, INITIAL);
    assert!(!app.root.join(".backup/Robot/V3/a.ini").exists());
    Ok(())
}

#[test]
fn invalid_content_conflicts_and_failed_backups_keep_edits() -> io::Result<()> {
    let (_dir, mut app) = setup()?;
    let a = app.root.join("Robot/V3/a.ini");
    app.select_file(Some(0));
    for invalid in ["", "; comment", "[ ]\nvalue=0", "[R.BASIC]\n\0"] {
        app.record_edit(&a, invalid.into());
        assert_eq!(app.empty_selected_modules(), ["Robot"]);
        assert!(!app.save_all());
        assert!(app.has_modifications());
        assert_eq!(fs::read_to_string(&a)?, INITIAL);
    }
    app.record_edit(&a, EDIT.into());
    fs::write(app.root.join(".backup"), "not a directory")?;
    assert!(!app.save_all());
    assert_eq!(fs::read_to_string(&a)?, INITIAL);
    fs::remove_file(app.root.join(".backup"))?;
    fs::write(&a, "[R.BASIC]\nName=External\n")?;
    app.refresh_slots(config::scan(&app.root)?);
    assert!(!app.save_all());
    assert!(app.has_modifications());
    assert!(fs::read_to_string(&a)?.contains("External"));
    app.undo_file();
    assert!(app.file_text(app.current().unwrap()).contains("External"));
    Ok(())
}

#[test]
fn save_all_preserves_distinct_files_and_protects_backups() -> io::Result<()> {
    let (_dir, mut app) = setup()?;
    let a = app.root.join("Robot/V3/a.ini");
    let b = app.root.join("Robot/V3/b.ini");
    app.record_edit(&a, EDIT.into());
    app.slots[0].inspected = Some(1);
    app.record_edit(&b, "[R.BASIC]\nName=Second\n".into());
    assert!(app.save_all(), "{}", app.status);
    assert!(!app.has_modifications());
    let backup = app.root.join(".backup/Robot/V3/a.ini");
    assert!(app.save_copy(backup.clone()).is_err());
    app.write_export(backup.clone(), "bad".into());
    assert_eq!(fs::read_to_string(backup)?, INITIAL);
    assert!(config::scan(&app.root.join(".backup")).is_err());
    assert!(fs::read_to_string(a)?.contains("Edited"));
    assert!(fs::read_to_string(b)?.contains("Second"));
    Ok(())
}

#[test]
fn split_machine_is_read_only_but_exportable() -> io::Result<()> {
    let dir = tempfile::tempdir_in(Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))?;
    let machine = dir.path().join("machine.ini");
    let original = "[R.BASIC]\nName=Full\n[R.H.BASIC]\nDof=2\n";
    fs::write(&machine, original)?;
    let mut app = open(dir.path())?;
    assert!(app.current().unwrap().original.is_none());
    app.record_edit(&machine, EDIT.into());
    assert!(!app.has_modifications());
    assert!(app.write_module(&machine, true).is_err());
    assert!(app.save_copy(dir.path().join("split.ini")).is_err());
    for slot in &mut app.slots {
        if !slot.category.candidates.is_empty() {
            slot.selected = Some(0);
        }
    }
    assert_eq!(app.selected_count(), 2);
    let out = dir.path().join("robot.ini");
    app.write_export(out.clone(), app.combined().unwrap());
    assert_eq!(fs::read_to_string(out)?, original);
    assert_eq!(fs::read_to_string(machine)?, original);
    Ok(())
}

#[cfg(windows)]
#[test]
fn exclusive_lock_blocks_save_and_retry_keeps_first_version() -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let (_dir, mut app) = setup()?;
    let a = app.root.join("Robot/V3/a.ini");
    app.record_edit(&a, EDIT.to_owned());
    let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&a)?;
    app.save_current();
    assert!(app.has_modifications());
    assert_eq!(app.refresh_slots(config::scan(&app.root)?), 1);
    assert!(app.current().unwrap().missing);
    drop(lock);
    assert_eq!(fs::read_to_string(&a)?, INITIAL);
    assert_eq!(app.refresh_slots(config::scan(&app.root)?), 0);
    app.save_current();
    assert!(!app.has_modifications(), "{}", app.status);
    assert_eq!(
        fs::read_to_string(app.root.join(".backup/Robot/V3/a.ini"))?,
        INITIAL
    );
    Ok(())
}

#[test]
fn real_module_copies_survive_bulk_save_reopen_and_reset() -> io::Result<()> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let originals = project.join("config_file/cfg_modular");
    if !originals.is_dir() {
        return Ok(());
    }
    let dir = tempfile::tempdir_in(project.join("target"))?;
    let root = dir.path().join("library");
    let templates = config::scan(&originals)?.source_files;
    for source in &templates {
        let dest = root.join(source.strip_prefix(&originals).unwrap());
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(source, dest)?;
    }
    let mut app = open(&root)?;
    for i in 0..app.slots.len() {
        app.active = i;
        for j in 0..app.slots[i].category.candidates.len() {
            app.slots[i].inspected = Some(j);
            let c = app.current().unwrap();
            let path = c.source_path.clone();
            let text = format!("; file-save-test\n{}", app.file_text(c));
            app.record_edit(&path, text);
        }
    }
    assert_eq!(app.drafts.len(), templates.len());
    assert_eq!(app.selected_count(), 0);
    assert!(app.save_all(), "{}", app.status);
    let mut reopened = open(&root)?;
    assert_eq!(reopened.source_files.len(), templates.len());
    for source in templates {
        let dest = root.join(source.strip_prefix(&originals).unwrap());
        assert!(fs::read_to_string(&dest)?.contains("; file-save-test"));
        reopened.write_module(&dest, true)?;
        assert_eq!(fs::read(&dest)?, fs::read(&source)?);
    }
    Ok(())
}
