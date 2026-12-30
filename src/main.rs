#![windows_subsystem = "windows"]

mod config;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, TitleBar,
        input::{Editor, EditorState, GutterStyle, InputEvent},
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../assets/app-icon-256.png").to_vec(),
    ))
});

// Arke light + Arke 橙 + Mica-friendly palette
const SHELL_BG: u32 = 0xeeeff3e6; // Soft cool-neutral light shell letting Win11 Mica subtly breathe
const PANEL_BG: u32 = 0xffffff;
const INSPECTOR_BG: u32 = 0xf8f9fb;
const CODE_BG: u32 = 0xf5f6f9;
const STATUS_BG: u32 = 0xf7f8fa;

const ACCENT: u32 = 0xb8623d; // Muted Arke terracotta (calmer saturation)
const ACCENT_HOVER: u32 = 0xa05130;
const ACCENT_SOFT: u32 = 0xf5ebe6;
const ACCENT_SOFT_HOVER: u32 = 0xebdcd4;
const ACCENT_BORDER: u32 = 0xdfc5b8;
const ACCENT_TEXT_SOFT: u32 = 0x9a4c2c;

const INK: u32 = 0x1c1e21;
const MUTED: u32 = 0x656c76;
const FAINT: u32 = 0x9198a1;
const BORDER: u32 = 0xe3e6ec;
const CARD_BORDER: u32 = 0xe7eaf0;

const SIDEBAR_HOVER: u32 = 0x0000000c;
const SIDEBAR_ACTIVE: u32 = 0x00000014;
const ROW_HOVER: u32 = 0xf4f5f8;
const ROW_INSPECTED: u32 = 0xf0f2f6;
const ROW_SELECTED_INSPECTED: u32 = 0xf9f1ed;

const DEFAULT_SIDEBAR_W: f32 = 240.0;
const MIN_SIDEBAR_W: f32 = 176.0;
const MAX_SIDEBAR_W: f32 = 480.0;

const DEFAULT_LIST_W: f32 = 310.0;
const MIN_LIST_W: f32 = 200.0;
const MAX_LIST_W: f32 = 560.0;

const MIN_INSPECTOR_W: f32 = 420.0;
const SPLIT_CHROME_W: f32 = 25.0;

const DEFAULT_CODE_FONT: f32 = 13.0;
const MIN_CODE_FONT: f32 = 10.0;
const MAX_CODE_FONT: f32 = 26.0;

#[derive(Clone, Copy)]
enum DragSplit {
    Sidebar { start_x: f32, start_w: f32 },
    CandidateList { start_x: f32, start_w: f32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ViewMode {
    #[default]
    Sections,
    RawEdit,
}

struct Selection {
    candidate: usize,
    editor: Option<Entity<EditorState>>,
    /// True if edited content diverges from the disk template (persists across exports).
    customized: bool,
    /// True if there are unexported edits since the last save.
    dirty: bool,
    /// A cached candidate is available only while its original selection is retained.
    source_missing: bool,
    _changes: Option<Subscription>,
}

impl Selection {
    fn clean(candidate: usize) -> Self {
        Self {
            candidate,
            editor: None,
            customized: false,
            dirty: false,
            source_missing: false,
            _changes: None,
        }
    }
}

struct Slot {
    category: config::ModuleCategory,
    inspected: Option<usize>,
    selected: Option<Selection>,
}

impl Slot {
    fn clear_selection(&mut self) {
        if let Some(sel) = self.selected.take()
            && sel.source_missing
        {
            // Refresh appends the cached candidate last, so live indices stay stable.
            debug_assert_eq!(sel.candidate + 1, self.category.candidates.len());
            self.category.candidates.pop();
            if self.inspected == Some(sel.candidate) {
                self.inspected = (!self.category.candidates.is_empty()).then_some(0);
            }
        }
    }

    fn selected_text(&self, cx: &App) -> Option<String> {
        let sel = self.selected.as_ref()?;
        if let Some(editor) = &sel.editor {
            Some(editor.read(cx).value().to_string())
        } else {
            self.category
                .candidates
                .get(sel.candidate)
                .map(config::Candidate::text)
        }
    }

    fn is_selected_blank(&self, cx: &App) -> bool {
        let Some(sel) = &self.selected else {
            return false;
        };
        if let Some(editor) = &sel.editor {
            editor.read(cx).value().trim().is_empty()
        } else {
            self.category
                .candidates
                .get(sel.candidate)
                .is_none_or(|c| c.sections.is_empty())
        }
    }

    fn selected_name(&self) -> Option<&str> {
        let sel = self.selected.as_ref()?;
        self.category
            .candidates
            .get(sel.candidate)
            .map(|c| c.source_name.as_str())
    }
}

struct Studio {
    root: PathBuf,
    source_files: Vec<PathBuf>,
    canonical_sources: HashSet<PathBuf>,
    slots: Vec<Slot>,
    active: usize,
    view_mode: ViewMode,
    expanded: HashSet<usize>,
    preview: Option<Entity<EditorState>>,
    status: String,
    sidebar_width: f32,
    list_width: f32,
    dragging: Option<DragSplit>,
    code_font_size: f32,
    last_export_path: Option<PathBuf>,
    force_close: bool,
    scanning: bool,
    scan_gen: u64,
    edit_revision: u64,
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            source_files: Vec::new(),
            canonical_sources: HashSet::new(),
            slots: Vec::new(),
            active: 0,
            view_mode: ViewMode::Sections,
            expanded: HashSet::new(),
            preview: None,
            status: String::new(),
            sidebar_width: DEFAULT_SIDEBAR_W,
            list_width: DEFAULT_LIST_W,
            dragging: None,
            code_font_size: DEFAULT_CODE_FONT,
            last_export_path: None,
            force_close: false,
            scanning: false,
            scan_gen: 0,
            edit_revision: 0,
        }
    }
}

fn make_editor(text: String, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
    cx.new(|cx| {
        EditorState::new(window, cx)
            .line_number(true)
            .default_value(text)
    })
}

fn row() -> Div {
    div().flex().items_center().gap_2()
}

fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

fn icon(name: IconName, sz: f32) -> Icon {
    Icon::new(name).size(px(sz))
}

fn clean_display_path(path: &Path) -> String {
    let s = path.display().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn zoom_scroll_capture(entity: WeakEntity<Studio>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.on_mouse_event(move |ev: &ScrollEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && ev.modifiers.control
                    && bounds.contains(&ev.position)
                {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(p) => p.y,
                        ScrollDelta::Pixels(p) => f32::from(p.y),
                    };
                    if dy != 0.0 {
                        let step = if dy > 0.0 { 1.0 } else { -1.0 };
                        let _ = entity.update(cx, |this, cx| this.adjust_code_font(step, cx));
                        cx.stop_propagation();
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn short_name(source_name: &str) -> &str {
    source_name.rsplit('/').next().unwrap_or(source_name)
}

impl Studio {
    fn adjust_code_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.code_font_size + delta).clamp(MIN_CODE_FONT, MAX_CODE_FONT);
        if (next - self.code_font_size).abs() > f32::EPSILON {
            self.code_font_size = next;
            cx.notify();
        }
    }

    fn reset_code_font(&mut self, cx: &mut Context<Self>) {
        if (self.code_font_size - DEFAULT_CODE_FONT).abs() > f32::EPSILON {
            self.code_font_size = DEFAULT_CODE_FONT;
            cx.notify();
        }
    }

    fn editor_gutter_style(&self) -> GutterStyle {
        GutterStyle::default()
            .with_line_number_font_size(px((self.code_font_size - 1.0).max(MIN_CODE_FONT)))
    }

    fn effective_widths(&self, viewport_w: f32) -> (f32, f32) {
        let budget =
            (viewport_w - MIN_INSPECTOR_W - SPLIT_CHROME_W).max(MIN_SIDEBAR_W + MIN_LIST_W);
        let mut sw = self.sidebar_width.clamp(MIN_SIDEBAR_W, MAX_SIDEBAR_W);
        let mut lw = self.list_width.clamp(MIN_LIST_W, MAX_LIST_W);
        let overflow = (sw + lw) - budget;
        if overflow > 0.0 {
            let cut_list = overflow.min(lw - MIN_LIST_W);
            lw -= cut_list;
            let rem = overflow - cut_list;
            if rem > 0.0 {
                sw = (sw - rem).max(MIN_SIDEBAR_W);
            }
        }
        (sw, lw)
    }

    fn has_modifications(&self) -> bool {
        self.slots
            .iter()
            .any(|s| s.selected.as_ref().is_some_and(|d| d.dirty))
    }

    fn confirm_async(
        &mut self,
        message: &str,
        detail: Option<&str>,
        ok_label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_confirm: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let rx = window.prompt(
            PromptLevel::Warning,
            message,
            detail,
            &[PromptButton::ok(ok_label), PromptButton::cancel("取消")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    on_confirm(this, window, cx);
                });
            }
        })
        .detach();
    }

    fn alert_async(
        &mut self,
        message: &str,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = window.prompt(
            PromptLevel::Critical,
            message,
            Some(detail),
            &[PromptButton::ok("确定")],
            cx,
        );
        cx.spawn_in(window, async move |_, _| {
            let _ = rx.await;
        })
        .detach();
    }

    fn selected_count(&self) -> usize {
        self.slots.iter().filter(|s| s.selected.is_some()).count()
    }

    fn source_module_count(&self, source_path: &Path) -> usize {
        self.slots
            .iter()
            .filter(|s| {
                s.category
                    .candidates
                    .iter()
                    .any(|c| c.source_path == source_path)
            })
            .count()
    }

    fn reset_default_folds(&mut self, cx: &App) {
        self.expanded.clear();
        let Some(slot) = self.slots.get(self.active) else {
            return;
        };
        let Some(idx) = slot.inspected else {
            return;
        };
        let count = self.inspected_section_count(slot, idx, cx);
        if count <= 4 {
            for i in 0..count {
                self.expanded.insert(i);
            }
        } else if count > 0 {
            // Expand the leading BASIC section by default so key info is visible immediately.
            self.expanded.insert(0);
        }
    }

    fn inspected_section_count(&self, slot: &Slot, idx: usize, cx: &App) -> usize {
        if let Some(sel) = &slot.selected
            && sel.candidate == idx
            && let Some(editor) = &sel.editor
        {
            return config::parse_sections(&editor.read(cx).value()).len();
        }
        slot.category
            .candidates
            .get(idx)
            .map_or(0, |c| c.sections.len())
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择配置目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            if let Some(root) = paths.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.load(root, window, cx);
                });
            }
        })
        .detach();
    }

    fn load(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_modifications() {
            self.confirm_async(
                "仍有未保存的修改，确定切换配置目录吗？",
                Some("切换后当前未保存的编辑将丢失，源模板文件不受影响。"),
                "放弃并切换",
                window,
                cx,
                move |this, window, cx| {
                    this.start_load_scan(root, window, cx);
                },
            );
        } else {
            self.start_load_scan(root, window, cx);
        }
    }

    fn start_load_scan(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.scan_gen += 1;
        let generation = self.scan_gen;
        let edit_revision = self.edit_revision;
        self.scanning = true;
        self.status = "正在扫描配置目录...".into();
        cx.notify();

        let bg_root = root.clone();
        let scan_task = cx
            .background_executor()
            .spawn(async move { config::scan(&bg_root) });

        cx.spawn_in(window, async move |this, cx| {
            let result = scan_task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.scan_gen != generation {
                    return;
                }
                this.scanning = false;
                match result {
                    Ok(lib) => {
                        if this.apply_loaded_library(root, lib, edit_revision) {
                            this.reset_default_folds(cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        this.status = format!("加载失败 · {err}");
                        this.alert_async("配置目录无法加载", &err.to_string(), window, cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn apply_loaded_library(
        &mut self,
        root: PathBuf,
        lib: config::Library,
        edit_revision: u64,
    ) -> bool {
        if self.edit_revision != edit_revision {
            self.status = "扫描期间有新编辑，已取消切换目录并保留当前配置".into();
            return false;
        }
        let file_count = lib.source_files.len();
        let module_count = lib.modules.len();
        let warn_count = lib.warnings.len();
        self.source_files = lib.source_files;
        self.canonical_sources = lib.canonical_sources;
        self.slots = lib
            .modules
            .into_iter()
            .map(|category| {
                let inspected = (!category.candidates.is_empty()).then_some(0);
                Slot {
                    category,
                    inspected,
                    selected: None,
                }
            })
            .collect();
        self.root = root;
        self.last_export_path = None;
        self.active = self
            .slots
            .iter()
            .position(|s| !s.category.candidates.is_empty())
            .unwrap_or(0);
        self.view_mode = ViewMode::Sections;
        self.preview = None;
        let base = if lib.is_modular_dir {
            format!("已加载模块库：{module_count} 个模块目录，共 {file_count} 份部件配置")
        } else {
            format!("已扫描 {file_count} 份 INI，拆分为 {module_count} 个模块分类")
        };
        self.status = if warn_count > 0 {
            format!("{base}（跳过 {warn_count} 个编码异常或无效文件）")
        } else {
            base
        };
        true
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scanning || self.root.as_os_str().is_empty() {
            return;
        }
        self.scan_gen += 1;
        let generation = self.scan_gen;
        self.scanning = true;
        self.status = "正在刷新目录...".into();
        cx.notify();

        let bg_root = self.root.clone();
        let scan_task = cx
            .background_executor()
            .spawn(async move { config::scan(&bg_root) });

        cx.spawn_in(window, async move |this, cx| {
            let result = scan_task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.scan_gen != generation {
                    return;
                }
                this.scanning = false;
                match result {
                    Ok(lib) => this.apply_refreshed_library(lib, window, cx),
                    Err(err) => {
                        this.status = format!("刷新失败 · {err}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn refresh_slots(&mut self, lib: config::Library) -> usize {
        struct PrevSlot {
            category_meta: (String, String, bool),
            inspected: Option<PathBuf>,
            selected: Option<(config::Candidate, Selection)>,
        }

        let active_id = self.slots.get(self.active).map(|s| s.category.id.clone());
        let mut prev_map: HashMap<String, PrevSlot> = HashMap::new();
        for slot in self.slots.drain(..) {
            let inspected = slot
                .inspected
                .and_then(|i| slot.category.candidates.get(i))
                .map(|c| c.source_path.clone());
            let selected = slot.selected.and_then(|sel| {
                slot.category
                    .candidates
                    .get(sel.candidate)
                    .cloned()
                    .map(|cand| (cand, sel))
            });
            prev_map.insert(
                slot.category.id,
                PrevSlot {
                    category_meta: (
                        slot.category.tag,
                        slot.category.subtitle,
                        slot.category.is_core,
                    ),
                    inspected,
                    selected,
                },
            );
        }

        self.source_files = lib.source_files;
        // Keep protecting unavailable templates until the user switches libraries.
        self.canonical_sources.extend(lib.canonical_sources);
        let mut preserved_missing = 0usize;

        self.slots = lib
            .modules
            .into_iter()
            .map(|mut category| {
                let (inspected_path, selected_info) = match prev_map.remove(&category.id) {
                    Some(prev) => (prev.inspected, prev.selected),
                    None => (None, None),
                };

                let selected = selected_info.map(|(old_cand, mut sel)| {
                    if let Some(new_idx) = category
                        .candidates
                        .iter()
                        .position(|c| c.source_path == old_cand.source_path)
                    {
                        sel.candidate = new_idx;
                        sel.source_missing = false;
                        // Only reload disk text when user has NOT customized this module.
                        if !sel.customized && !sel.dirty {
                            sel.editor = None;
                            sel._changes = None;
                        }
                    } else {
                        let new_idx = category.candidates.len();
                        category.candidates.push(old_cand);
                        sel.candidate = new_idx;
                        sel.source_missing = true;
                        preserved_missing += 1;
                    }
                    sel
                });

                let inspected = inspected_path
                    .and_then(|p| category.candidates.iter().position(|c| c.source_path == p))
                    .or_else(|| selected.as_ref().map(|s| s.candidate))
                    .or_else(|| (!category.candidates.is_empty()).then_some(0));

                Slot {
                    category,
                    inspected,
                    selected,
                }
            })
            .collect();

        // Keep selected modules even if their entire folder disappeared.
        for (id, prev) in prev_map {
            if let Some((old_cand, mut sel)) = prev.selected {
                let (tag, subtitle, is_core) = prev.category_meta;
                sel.candidate = 0;
                sel.source_missing = true;
                preserved_missing += 1;
                self.slots.push(Slot {
                    category: config::ModuleCategory {
                        id,
                        tag,
                        subtitle,
                        is_core,
                        candidates: vec![old_cand],
                    },
                    inspected: Some(0),
                    selected: Some(sel),
                });
            }
        }

        self.active = active_id
            .and_then(|id| self.slots.iter().position(|s| s.category.id == id))
            .or_else(|| {
                self.slots
                    .iter()
                    .position(|s| !s.category.candidates.is_empty())
            })
            .unwrap_or(0);

        if let Some(slot) = self.slots.get(self.active) {
            let viewing_selected = slot
                .selected
                .as_ref()
                .is_some_and(|s| slot.inspected == Some(s.candidate) && s.editor.is_some());
            if !viewing_selected && self.view_mode == ViewMode::RawEdit {
                self.view_mode = ViewMode::Sections;
            }
        } else {
            self.view_mode = ViewMode::Sections;
        }
        preserved_missing
    }

    fn apply_refreshed_library(
        &mut self,
        lib: config::Library,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file_count = lib.source_files.len();
        let warn_count = lib.warnings.len();
        let preserved_missing = self.refresh_slots(lib);
        self.reset_default_folds(cx);

        if self.preview.is_some() {
            if self.empty_selected_modules(cx).is_empty() {
                self.preview = self.combined(cx).map(|text| make_editor(text, window, cx));
            } else {
                self.preview = None;
            }
        }

        let mut notes = Vec::new();
        if preserved_missing > 0 {
            notes.push(format!(
                "{preserved_missing} 个模块源不可用，已保留选中和当前内容"
            ));
        }
        if warn_count > 0 {
            notes.push(format!("跳过 {warn_count} 个异常/被占用文件"));
        }
        self.status = if notes.is_empty() {
            format!("已刷新目录，共 {file_count} 份 INI")
        } else {
            format!("已刷新目录（共 {file_count} 份 INI；{}）", notes.join("，"))
        };
        cx.notify();
    }

    fn select_module_tab(&mut self, module_idx: usize, cx: &mut Context<Self>) {
        if module_idx >= self.slots.len() {
            return;
        }
        self.active = module_idx;
        self.preview = None;
        self.view_mode = ViewMode::Sections;
        self.reset_default_folds(cx);
        cx.notify();
    }

    fn inspect_candidate(&mut self, cand_idx: usize, cx: &mut Context<Self>) {
        let Some(slot) = self.slots.get_mut(self.active) else {
            return;
        };
        if cand_idx >= slot.category.candidates.len() || slot.inspected == Some(cand_idx) {
            return;
        }
        slot.inspected = Some(cand_idx);
        let is_selected = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx);
        if !is_selected && self.view_mode == ViewMode::RawEdit {
            self.view_mode = ViewMode::Sections;
        }
        self.reset_default_folds(cx);
        cx.notify();
    }

    fn toggle_select(&mut self, cand_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(slot) = self.slots.get(active) else {
            return;
        };
        let already = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx);
        let is_dirty = slot.selected.as_ref().is_some_and(|s| s.dirty);

        if already {
            if is_dirty {
                self.confirm_async(
                    "取消选用将放弃该模块未保存的修改，是否继续？",
                    Some("如需保留本次修改，可先按 Ctrl+S 导出 robot.ini。"),
                    "放弃并取消选用",
                    window,
                    cx,
                    move |this, _, cx| {
                        this.clear_selection_unchecked(active, cx);
                    },
                );
            } else {
                self.clear_selection_unchecked(active, cx);
            }
            return;
        }

        if is_dirty {
            self.confirm_async(
                "切换选用来源将放弃该模块未保存的修改，是否继续？",
                Some("如需保留本次修改，可先按 Ctrl+S 导出 robot.ini。"),
                "放弃并切换",
                window,
                cx,
                move |this, _, cx| {
                    this.select_candidate_unchecked(active, cand_idx, cx);
                },
            );
        } else {
            self.select_candidate_unchecked(active, cand_idx, cx);
        }
    }

    fn select_candidate_unchecked(
        &mut self,
        slot_idx: usize,
        cand_idx: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.slots.get_mut(slot_idx) else {
            return;
        };
        if cand_idx >= slot.category.candidates.len()
            || slot
                .selected
                .as_ref()
                .is_some_and(|sel| sel.candidate == cand_idx)
        {
            return;
        }
        let prev_inspected = slot.inspected;
        slot.clear_selection();
        slot.selected = Some(Selection::clean(cand_idx));
        let inspect_changed = prev_inspected != Some(cand_idx);
        slot.inspected = Some(cand_idx);
        if slot_idx == self.active {
            self.view_mode = ViewMode::Sections;
            if inspect_changed {
                self.reset_default_folds(cx);
            }
        }
        self.status.clear();
        cx.notify();
    }

    fn clear_selection_unchecked(&mut self, slot_idx: usize, cx: &mut Context<Self>) {
        let Some(slot) = self.slots.get_mut(slot_idx) else {
            return;
        };
        let inspected = slot.inspected;
        slot.clear_selection();
        if slot_idx == self.active {
            self.view_mode = ViewMode::Sections;
            if slot.inspected != inspected {
                self.reset_default_folds(cx);
            }
        }
        self.status.clear();
        cx.notify();
    }

    fn clear_active_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let is_dirty = self
            .slots
            .get(active)
            .and_then(|s| s.selected.as_ref())
            .is_some_and(|s| s.dirty);
        if is_dirty {
            self.confirm_async(
                "取消选用将放弃该模块未保存的修改，是否继续？",
                Some("如需保留本次修改，可先按 Ctrl+S 导出 robot.ini。"),
                "放弃并取消选用",
                window,
                cx,
                move |this, _, cx| {
                    this.clear_selection_unchecked(active, cx);
                },
            );
        } else {
            self.clear_selection_unchecked(active, cx);
        }
    }

    fn apply_source_to_all(
        &mut self,
        source_path: PathBuf,
        source_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_modifications() {
            self.confirm_async(
                "套用全模块将放弃当前未保存的修改，是否继续？",
                Some("如需保留本次修改，可先按 Ctrl+S 导出 robot.ini。"),
                "放弃并套用",
                window,
                cx,
                move |this, _, cx| {
                    this.apply_source_to_all_unchecked(source_path, source_name, cx);
                },
            );
        } else {
            self.apply_source_to_all_unchecked(source_path, source_name, cx);
        }
    }

    fn apply_source_to_all_unchecked(
        &mut self,
        source_path: PathBuf,
        source_name: String,
        cx: &mut Context<Self>,
    ) {
        if !self.source_files.contains(&source_path) {
            self.status = "源文件不可用，请刷新目录后重试".into();
            cx.notify();
            return;
        }
        let mut applied = 0usize;
        for slot in &mut self.slots {
            slot.clear_selection();
            if let Some(pos) = slot
                .category
                .candidates
                .iter()
                .position(|c| c.source_path == source_path)
            {
                slot.selected = Some(Selection::clean(pos));
                slot.inspected = Some(pos);
                applied += 1;
            }
        }
        self.preview = None;
        self.view_mode = ViewMode::Sections;
        self.reset_default_folds(cx);
        self.status = format!("已按 {} 套用 {applied} 个模块", short_name(&source_name));
        cx.notify();
    }

    fn enter_raw_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(slot) = self.slots.get(active) else {
            return;
        };
        let Some(cand_idx) = slot.inspected else {
            return;
        };
        let same_selected = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx);
        let is_dirty = slot.selected.as_ref().is_some_and(|s| s.dirty);

        if !same_selected && is_dirty {
            self.confirm_async(
                "编辑当前来源将替换该模块未保存的修改，是否继续？",
                Some("如需保留此前修改，可先按 Ctrl+S 导出 robot.ini。"),
                "替换并编辑",
                window,
                cx,
                move |this, window, cx| {
                    this.enter_raw_edit_unchecked(active, cand_idx, window, cx);
                },
            );
        } else {
            self.enter_raw_edit_unchecked(active, cand_idx, window, cx);
        }
    }

    fn mark_edited(&mut self, module_id: &str) {
        if let Some(sel) = self
            .slots
            .iter_mut()
            .find(|s| s.category.id == module_id)
            .and_then(|s| s.selected.as_mut())
        {
            self.edit_revision += 1;
            sel.customized = true;
            sel.dirty = true;
            self.status.clear();
        }
    }

    fn enter_raw_edit_unchecked(
        &mut self,
        slot_idx: usize,
        cand_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.slots.get_mut(slot_idx) else {
            return;
        };
        if cand_idx >= slot.category.candidates.len() {
            return;
        }
        let module_id = slot.category.id.clone();

        let same_selected = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx);
        if !same_selected {
            slot.clear_selection();
            slot.selected = Some(Selection::clean(cand_idx));
        }

        let needs_editor = slot.selected.as_ref().is_some_and(|s| s.editor.is_none());
        if needs_editor {
            let text = slot.category.candidates[cand_idx].text();
            let editor = make_editor(text, window, cx);
            let sub = cx.subscribe(&editor, move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.mark_edited(&module_id);
                    cx.notify();
                }
            });
            if let Some(sel) = slot.selected.as_mut() {
                sel.editor = Some(editor);
                sel._changes = Some(sub);
            }
        }

        self.active = slot_idx;
        self.view_mode = ViewMode::RawEdit;
        cx.notify();
    }

    fn revert_active_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(slot) = self.slots.get_mut(active) else {
            return;
        };
        let module_id = slot.category.id.clone();
        let Some(sel) = slot.selected.as_mut() else {
            return;
        };
        if sel.source_missing {
            return;
        }
        let cand_idx = sel.candidate;
        let text = slot.category.candidates[cand_idx].text();
        let editor = make_editor(text, window, cx);
        let sub = cx.subscribe(&editor, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.mark_edited(&module_id);
                cx.notify();
            }
        });
        sel.editor = Some(editor);
        sel._changes = Some(sub);
        sel.customized = false;
        sel.dirty = false;
        self.status = "已还原该模块为源 INI 内容".into();
        cx.notify();
    }

    fn empty_selected_modules(&self, cx: &App) -> Vec<String> {
        self.slots
            .iter()
            .filter_map(|slot| {
                let text = slot.selected_text(cx)?;
                config::parse_sections(&text)
                    .is_empty()
                    .then(|| slot.category.id.clone())
            })
            .collect()
    }

    fn combined(&self, cx: &App) -> Option<String> {
        let items: Vec<(&str, String)> = self
            .slots
            .iter()
            .filter_map(|slot| {
                let text = slot.selected_text(cx)?;
                (!text.trim().is_empty()).then_some((slot.category.id.as_str(), text))
            })
            .collect();
        if items.is_empty() {
            return None;
        }
        let merged = config::merge_modules(items.iter().map(|(id, text)| (*id, text.as_str())));
        (!merged.trim().is_empty()).then_some(merged)
    }

    fn validate_and_combine(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.selected_count() == 0 {
            self.status = "请先选用至少一个模块".into();
            cx.notify();
            return None;
        }
        let empty = self.empty_selected_modules(cx);
        if !empty.is_empty() {
            let names = empty.join("、");
            let msg = format!("{names} 模块的配置内容为空或缺少 [Section] 节");
            self.status = format!("无法继续：{msg}，请补全或取消选用");
            self.alert_async(
                "存在空白或无效的已选模块",
                &format!("{msg}。\n\n请补充有效配置内容，或取消选用对应模块后再预览或保存。"),
                window,
                cx,
            );
            cx.notify();
            return None;
        }
        self.combined(cx)
    }

    fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            self.preview = None;
            cx.notify();
        } else if let Some(text) = self.validate_and_combine(window, cx) {
            self.preview = Some(make_editor(text, window, cx));
            cx.notify();
        }
    }

    fn quick_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.validate_and_combine(window, cx) else {
            return;
        };
        if let Some(path) = self.last_export_path.clone() {
            self.write_export(path, text);
            cx.notify();
        } else {
            self.prompt_save_as(text, cx);
        }
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.validate_and_combine(window, cx) else {
            return;
        };
        self.prompt_save_as(text, cx);
    }

    fn prompt_save_as(&mut self, text: String, cx: &mut Context<Self>) {
        let initial_dir = self
            .last_export_path
            .as_ref()
            .and_then(|p| p.parent())
            .filter(|p| p.is_dir())
            .or_else(|| self.root.parent().filter(|p| p.is_dir()))
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone());
        let root = self.root.clone();
        let receiver = cx.prompt_for_new_path(&initial_dir, Some("robot.ini"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.root != root
                    || !this.empty_selected_modules(cx).is_empty()
                    || this.combined(cx).as_ref() != Some(&text)
                {
                    this.status = "选择保存路径期间配置发生变化，请重新导出".into();
                } else {
                    this.write_export(path, text);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn write_export(&mut self, path: PathBuf, text: String) {
        let Ok(key) = config::template_path_key(&path) else {
            self.status = "无法确认保存位置，请检查目标目录".into();
            return;
        };
        if self.canonical_sources.contains(&key) {
            self.status = "不能覆盖扫描库中的源 INI 文件，请另选保存路径".into();
            return;
        }
        if let Err(err) = fs::write(&path, config::to_linux_ini_bytes(&text)) {
            self.status = format!("保存失败 · {err}");
            return;
        }
        let mut used_cache = false;
        for sel in self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.selected.as_mut())
        {
            sel.dirty = false;
            used_cache |= sel.source_missing;
        }
        let note = if used_cache {
            "含缓存模块，源模板未修改"
        } else {
            "源模板未修改"
        };
        self.status = format!("已导出（{note}）→ {}", clean_display_path(&path));
        self.last_export_path = Some(path);
    }

    fn title_bar(&self) -> impl IntoElement {
        let count = self.selected_count();
        TitleBar::new()
            .h(px(40.))
            .border_b_0()
            .bg(rgba(0x00000000))
            .text_color(rgb(INK))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(
                        row()
                            .gap_2()
                            .child(img(APP_ICON.clone()).size(px(22.)))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK))
                                    .child("Config Tool"),
                            ),
                    )
                    .when(!self.slots.is_empty(), |bar| {
                        bar.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .bg(rgba(0x0000000a))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(if self.preview.is_some() {
                                    "完整配置预览".to_string()
                                } else {
                                    format!("已选 {count} 个模块")
                                }),
                        )
                    })
                    .child(div().flex_1()),
            )
    }

    fn sidebar_item(&self, idx: usize, slot: &Slot, cx: &Context<Self>) -> impl IntoElement {
        let active = self.active == idx && self.preview.is_none();
        let selected = slot.selected.as_ref();
        let is_blank = slot.is_selected_blank(cx);
        let cand_count = slot.category.candidates.len();
        let sub_text = if is_blank {
            "内容为空".into()
        } else {
            selected
                .and_then(|_| slot.selected_name())
                .map(|n| short_name(n).to_string())
                .unwrap_or_else(|| {
                    if cand_count == 0 {
                        "库中无此模块".into()
                    } else {
                        "未选用".into()
                    }
                })
        };

        row()
            .id(("module", idx))
            .relative()
            .px_3()
            .py(px(7.))
            .flex_none()
            .rounded_lg()
            .cursor_pointer()
            .when(active, |r| r.bg(rgba(SIDEBAR_ACTIVE)))
            .when(!active, |r| r.hover(|s| s.bg(rgba(SIDEBAR_HOVER))))
            .when(active, |r| {
                r.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(rgb(ACCENT)),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(if selected.is_some() || active {
                        ACCENT
                    } else {
                        MUTED
                    }))
                    .child(icon(
                        if selected.is_some() {
                            IconName::CircleCheck
                        } else {
                            IconName::Folder
                        },
                        15.,
                    )),
            )
            .child(
                column()
                    .flex_1()
                    .gap(px(1.))
                    .child(
                        row()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(rgb(INK))
                                    .child(slot.category.id.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(FAINT))
                                    .child(slot.category.tag.clone()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(if selected.is_some() { ACCENT } else { MUTED }))
                            .child(sub_text),
                    ),
            )
            .child(
                row()
                    .flex_none()
                    .gap_1()
                    .when(selected.is_some_and(|s| s.dirty), |r| {
                        r.child(
                            div()
                                .text_color(rgb(ACCENT))
                                .child(icon(IconName::Asterisk, 12.)),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(FAINT))
                            .child(format!("{cand_count}")),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select_module_tab(idx, cx)))
    }

    fn sidebar(&self, has_selection: bool, sidebar_w: f32, cx: &Context<Self>) -> Div {
        let previewing = self.preview.is_some();
        let can_toggle_preview = previewing || has_selection;
        let core_indices: Vec<usize> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.category.is_core)
            .map(|(i, _)| i)
            .collect();
        let extra_indices: Vec<usize> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.category.is_core)
            .map(|(i, _)| i)
            .collect();

        column()
            .w(px(sidebar_w))
            .flex_none()
            .pl(px(10.))
            .pr(px(4.))
            .pb(px(10.))
            .gap_2()
            .child(
                column()
                    .id("sidebar-modules")
                    .overflow_y_scroll()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .px_3()
                            .pt_1()
                            .pb_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child("核心模块"),
                    )
                    .children(
                        core_indices
                            .into_iter()
                            .map(|i| self.sidebar_item(i, &self.slots[i], cx)),
                    )
                    .when(!extra_indices.is_empty(), |col| {
                        col.child(
                            div()
                                .px_3()
                                .pt_3()
                                .pb_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(MUTED))
                                .child("扩展模块"),
                        )
                        .children(
                            extra_indices
                                .into_iter()
                                .map(|i| self.sidebar_item(i, &self.slots[i], cx)),
                        )
                    }),
            )
            .child(
                row()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgba(0x00000012))
                    .child(
                        row()
                            .id("sidebar-preview")
                            .flex_1()
                            .px_3()
                            .py(px(7.))
                            .rounded_lg()
                            .when(previewing, |r| {
                                r.bg(rgb(ACCENT_SOFT))
                                    .text_color(rgb(ACCENT))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ACCENT_SOFT_HOVER)))
                            })
                            .when(!previewing && has_selection, |r| {
                                r.text_color(rgb(INK))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(SIDEBAR_HOVER)))
                            })
                            .when(!can_toggle_preview, |r| r.text_color(rgb(FAINT)))
                            .child(icon(
                                if previewing {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                },
                                14.,
                            ))
                            .child(div().flex_1().truncate().text_sm().child(if previewing {
                                "取消预览"
                            } else {
                                "预览"
                            }))
                            .when(can_toggle_preview, |r| {
                                r.on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_preview(window, cx);
                                }))
                            }),
                    ),
            )
    }

    fn card_toolbar(&self, has_selection: bool, cx: &Context<Self>) -> Div {
        let path_label = if self.root.as_os_str().is_empty() {
            "未打开配置目录".to_string()
        } else {
            clean_display_path(&self.root)
        };
        let scanning = self.scanning;

        row()
            .h(px(46.))
            .flex_none()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL_BG))
            .child(
                row()
                    .id("open-dir")
                    .cursor_pointer()
                    .px_3()
                    .h(px(30.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(PANEL_BG))
                    .text_color(rgb(INK))
                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                    .child(
                        div()
                            .text_color(rgb(ACCENT))
                            .child(icon(IconName::FolderOpen, 14.)),
                    )
                    .child("打开目录")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pick_folder(window, cx);
                    })),
            )
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .h(px(30.))
                    .px_3()
                    .rounded_md()
                    .bg(rgb(CODE_BG))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(div().flex_1().min_w_0().truncate().child(path_label)),
            )
            .when(!self.slots.is_empty(), |bar| {
                bar.child(
                    row()
                        .id("refresh-dir")
                        .size(px(30.))
                        .justify_center()
                        .rounded_md()
                        .text_color(rgb(if scanning { FAINT } else { MUTED }))
                        .when(!scanning, |b| {
                            b.cursor_pointer()
                                .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(INK)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.refresh(window, cx);
                                }))
                        })
                        .child(icon(
                            if scanning {
                                IconName::LoaderCircle
                            } else {
                                IconName::RefreshCw
                            },
                            14.,
                        )),
                )
            })
            .child(
                row()
                    .id("export-btn")
                    .h(px(30.))
                    .px_3()
                    .rounded_md()
                    .text_color(rgb(0xffffff))
                    .bg(rgb(if has_selection { ACCENT } else { 0xc9cdd4 }))
                    .child(icon(IconName::ArrowDown, 14.))
                    .child("另存为 robot.ini")
                    .when(has_selection, |b| {
                        b.cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_HOVER)))
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)))
                    }),
            )
    }

    fn candidate_list(&self, slot: &Slot, list_w: f32, cx: &Context<Self>) -> Div {
        let has_selected = slot.selected.is_some();

        column()
            .w(px(list_w))
            .flex_none()
            .bg(rgb(PANEL_BG))
            .child(
                row()
                    .h(px(40.))
                    .flex_none()
                    .px_3()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK))
                            .child(slot.category.id.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(slot.category.subtitle.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(CODE_BG))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!("{} 份", slot.category.candidates.len())),
                    )
                    .child(div().flex_1())
                    .when(has_selected, |h| {
                        h.child(
                            div()
                                .id("clear-slot")
                                .cursor_pointer()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(ACCENT)))
                                .child("取消选用")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_active_selection(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                column()
                    .id(("candidates", self.active))
                    .overflow_y_scroll()
                    .flex_1()
                    .p_2()
                    .gap(px(3.))
                    .when(slot.category.candidates.is_empty(), |list| {
                        list.child(
                            column()
                                .p_4()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child("当前目录的 INI 中未包含此模块"),
                        )
                    })
                    .children(
                        slot.category
                            .candidates
                            .iter()
                            .enumerate()
                            .map(|(i, cand)| {
                                let inspected = slot.inspected == Some(i);
                                let selected =
                                    slot.selected.as_ref().is_some_and(|s| s.candidate == i);
                                let is_dirty = slot
                                    .selected
                                    .as_ref()
                                    .is_some_and(|s| s.candidate == i && s.dirty);
                                let is_customized = slot
                                    .selected
                                    .as_ref()
                                    .is_some_and(|s| s.candidate == i && s.customized);
                                let is_missing = slot
                                    .selected
                                    .as_ref()
                                    .is_some_and(|s| s.candidate == i && s.source_missing);

                                row()
                                    .id(("cand", i))
                                    .flex_none()
                                    .px_2()
                                    .py(px(7.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(selected && inspected, |r| {
                                        r.bg(rgb(ROW_SELECTED_INSPECTED))
                                    })
                                    .when(!selected && inspected, |r| r.bg(rgb(ROW_INSPECTED)))
                                    .when(!inspected, |r| r.hover(|s| s.bg(rgb(ROW_HOVER))))
                                    .child(
                                        // Direct check toggle circle: click to select/deselect
                                        div()
                                            .id(("cand-check", i))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_none()
                                            .size(px(18.))
                                            .rounded_full()
                                            .border_1()
                                            .when(selected, |c| {
                                                c.border_color(rgb(ACCENT))
                                                    .bg(rgb(ACCENT))
                                                    .text_color(rgb(0xffffff))
                                                    .child(icon(IconName::Check, 11.))
                                            })
                                            .when(!selected, |c| {
                                                c.border_color(rgb(0xc8cdd6))
                                                    .bg(rgb(PANEL_BG))
                                                    .hover(|s| s.border_color(rgb(ACCENT)))
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.toggle_select(i, window, cx);
                                            })),
                                    )
                                    .child(
                                        column()
                                            .flex_1()
                                            .gap(px(1.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(if selected || inspected {
                                                        FontWeight::MEDIUM
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(rgb(if selected {
                                                        ACCENT
                                                    } else {
                                                        INK
                                                    }))
                                                    .child(
                                                        short_name(&cand.source_name).to_string(),
                                                    ),
                                            )
                                            .child(
                                                row()
                                                    .gap_2()
                                                    .text_xs()
                                                    .text_color(rgb(FAINT))
                                                    .child(format!(
                                                        "{} 节 · {} 行",
                                                        cand.sections.len(),
                                                        cand.line_count()
                                                    ))
                                                    .when(is_missing, |r| {
                                                        r.child(
                                                            div()
                                                                .text_color(rgb(ACCENT))
                                                                .child("源不可用"),
                                                        )
                                                    })
                                                    .when(is_dirty, |r| {
                                                        r.child(
                                                            div()
                                                                .text_color(rgb(ACCENT))
                                                                .child("未保存"),
                                                        )
                                                    })
                                                    .when(!is_dirty && is_customized, |r| {
                                                        r.child(
                                                            div()
                                                                .text_color(rgb(MUTED))
                                                                .child("已修改"),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_candidate(i, cx);
                                    }))
                            }),
                    ),
            )
    }

    fn section_card(
        &self,
        idx: usize,
        section: &config::IniSection,
        expanded: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let body = section.body().to_string();
        let line_count = section.body_line_count();

        column()
            .flex_none()
            .rounded_lg()
            .border_1()
            .border_color(rgb(if expanded { 0xd8dce5 } else { CARD_BORDER }))
            .bg(rgb(PANEL_BG))
            .overflow_hidden()
            .child(
                row()
                    .id(("sec-hdr", idx))
                    .cursor_pointer()
                    .px_3()
                    .py(px(8.))
                    .bg(rgb(PANEL_BG))
                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                    .child(
                        div()
                            .text_color(rgb(if expanded { ACCENT } else { MUTED }))
                            .child(icon(
                                if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                },
                                14.,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family("Consolas")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if expanded { ACCENT } else { INK }))
                            .child(format!("[{}]", section.header)),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(CODE_BG))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!("{line_count} 行")),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded.remove(&idx) {
                            this.expanded.insert(idx);
                        }
                        cx.notify();
                    })),
            )
            .when(expanded, |card| {
                card.child(
                    div()
                        .border_t_1()
                        .border_color(rgb(CARD_BORDER))
                        .bg(rgb(CODE_BG))
                        .px_3()
                        .py_2()
                        .font_family("Consolas")
                        .text_size(px(self.code_font_size))
                        .text_color(rgb(INK))
                        .child(if body.is_empty() {
                            "(空节)".to_string()
                        } else {
                            body
                        }),
                )
            })
    }

    fn inspector(&self, slot: &Slot, cx: &Context<Self>) -> Div {
        let Some(cand_idx) = slot.inspected else {
            return column()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(rgb(INSPECTOR_BG))
                .text_color(rgb(MUTED))
                .child("选择左侧 INI 文件以展开阅读或选用");
        };
        let cand = &slot.category.candidates[cand_idx];
        let is_selected = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx);
        let is_dirty = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx && s.dirty);
        let is_customized = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx && s.customized);
        let is_missing = slot
            .selected
            .as_ref()
            .is_some_and(|s| s.candidate == cand_idx && s.source_missing);

        // Only parse sections in Sections view; skip parsing completely during RawEdit typing!
        let sections: Vec<config::IniSection> = if self.view_mode == ViewMode::Sections {
            if is_selected {
                if let Some(editor) = slot.selected.as_ref().and_then(|s| s.editor.as_ref()) {
                    config::parse_sections(&editor.read(cx).value())
                } else {
                    cand.sections.clone()
                }
            } else {
                cand.sections.clone()
            }
        } else {
            Vec::new()
        };
        let total_sections = sections.len();
        let all_expanded = total_sections > 0 && self.expanded.len() >= total_sections;
        let multi_modules = self.source_module_count(&cand.source_path) > 1;
        let apply_path = cand.source_path.clone();
        let apply_name = cand.source_name.clone();

        column()
            .flex_1()
            .min_w(px(MIN_INSPECTOR_W))
            .bg(rgb(INSPECTOR_BG))
            .child(
                // Inspector header
                row()
                    .h(px(40.))
                    .flex_none()
                    .px_3()
                    .gap_2()
                    .bg(rgb(PANEL_BG))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child(icon(IconName::FileText, 14.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(INK))
                            .child(cand.source_name.clone()),
                    )
                    .when(is_missing, |h| {
                        h.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .bg(rgb(ACCENT_SOFT))
                                .text_xs()
                                .text_color(rgb(ACCENT_TEXT_SOFT))
                                .child("源不可用 · 使用缓存"),
                        )
                    })
                    .when(is_dirty, |h| {
                        h.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .bg(rgb(ACCENT_SOFT))
                                .text_xs()
                                .text_color(rgb(ACCENT_TEXT_SOFT))
                                .child("未导出 · Ctrl+S"),
                        )
                    })
                    .when(!is_dirty && is_customized, |h| {
                        h.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .bg(rgb(CODE_BG))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child("已修改（已导出）"),
                        )
                    })
                    .when(is_customized && !is_missing, |h| {
                        h.child(
                            div()
                                .id("revert-btn")
                                .cursor_pointer()
                                .px_2()
                                .py(px(3.))
                                .rounded_md()
                                .bg(rgb(CODE_BG))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(INK)))
                                .child("还原原文")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.revert_active_edits(window, cx);
                                })),
                        )
                    })
                    .when(
                        self.view_mode == ViewMode::Sections && total_sections > 1,
                        |h| {
                            h.child(
                                row()
                                    .id("fold-all")
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(3.))
                                    .rounded_md()
                                    .bg(rgb(CODE_BG))
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(INK)))
                                    .gap_1()
                                    .child(icon(IconName::ChevronsUpDown, 12.))
                                    .child(if all_expanded {
                                        "全部折叠"
                                    } else {
                                        "全部展开"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if all_expanded {
                                            this.expanded.clear();
                                        } else {
                                            this.expanded = (0..total_sections).collect();
                                        }
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    // Mode switcher: 折叠阅读 / 文本编辑
                    .child(
                        row()
                            .p(px(2.))
                            .rounded_md()
                            .bg(rgb(CODE_BG))
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("mode-sections")
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .text_xs()
                                    .when(self.view_mode == ViewMode::Sections, |b| {
                                        b.bg(rgb(PANEL_BG))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(INK))
                                    })
                                    .when(self.view_mode != ViewMode::Sections, |b| {
                                        b.text_color(rgb(MUTED))
                                    })
                                    .child("折叠阅读")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.view_mode = ViewMode::Sections;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("mode-edit")
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .text_xs()
                                    .when(self.view_mode == ViewMode::RawEdit, |b| {
                                        b.bg(rgb(PANEL_BG))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(INK))
                                    })
                                    .when(self.view_mode != ViewMode::RawEdit, |b| {
                                        b.text_color(rgb(MUTED))
                                    })
                                    .child("文本编辑")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.enter_raw_edit(window, cx);
                                    })),
                            ),
                    )
                    .when(multi_modules && !is_missing, |h| {
                        h.child(
                            div()
                                .id("apply-all")
                                .cursor_pointer()
                                .px_2()
                                .py(px(3.))
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(BORDER))
                                .bg(rgb(PANEL_BG))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(INK)))
                                .child("套用全模块")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_source_to_all(
                                        apply_path.clone(),
                                        apply_name.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    })
                    .child(
                        row()
                            .id("select-toggle")
                            .cursor_pointer()
                            .px(px(10.))
                            .py(px(3.))
                            .rounded_md()
                            .border_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .gap_1()
                            .when(is_selected, |b| {
                                b.border_color(rgb(ACCENT_BORDER))
                                    .bg(rgb(ACCENT_SOFT))
                                    .text_color(rgb(ACCENT_TEXT_SOFT))
                                    .hover(|s| s.bg(rgb(ACCENT_SOFT_HOVER)))
                                    .child(icon(IconName::Check, 12.))
                                    .child("已选用")
                            })
                            .when(!is_selected, |b| {
                                b.border_color(rgb(ACCENT_BORDER))
                                    .bg(rgb(PANEL_BG))
                                    .text_color(rgb(ACCENT_TEXT_SOFT))
                                    .hover(|s| s.bg(rgb(ACCENT_SOFT)))
                                    .child("选用此配置")
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_select(cand_idx, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(match self.view_mode {
                        ViewMode::Sections => column()
                            .id(("sec-list", self.active * 1000 + cand_idx))
                            .overflow_y_scroll()
                            .flex_1()
                            .p_3()
                            .gap_2()
                            .children(sections.iter().enumerate().map(|(idx, sec)| {
                                self.section_card(idx, sec, self.expanded.contains(&idx), cx)
                            }))
                            .into_any_element(),
                        ViewMode::RawEdit => {
                            if let Some(editor) =
                                slot.selected.as_ref().and_then(|s| s.editor.as_ref())
                            {
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .p_2()
                                    .bg(rgb(PANEL_BG))
                                    .child(
                                        Editor::new(editor)
                                            .readonly(false)
                                            .bordered(false)
                                            .text_size(px(self.code_font_size))
                                            .gutter_style(self.editor_gutter_style())
                                            .h(relative(1.)),
                                    )
                                    .into_any_element()
                            } else {
                                div().flex_1().into_any_element()
                            }
                        }
                    })
                    .child(zoom_scroll_capture(cx.entity().downgrade())),
            )
    }

    fn preview_pane(&self, preview: &Entity<EditorState>, cx: &Context<Self>) -> Div {
        let included: Vec<&str> = self
            .slots
            .iter()
            .filter(|s| s.selected.is_some())
            .map(|s| s.category.id.as_str())
            .collect();
        let line_count = preview.read(cx).value().lines().count();

        column()
            .flex_1()
            .bg(rgb(PANEL_BG))
            .child(
                row()
                    .h(px(40.))
                    .flex_none()
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_color(rgb(ACCENT))
                            .child(icon(IconName::FileText, 14.)),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK))
                            .child("robot.ini · 合并预览"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!(
                                "包含：{}  ·  共 {} 行",
                                included.join(" + "),
                                line_count
                            )),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .child(
                        Editor::new(preview)
                            .readonly(true)
                            .bordered(false)
                            .text_size(px(self.code_font_size))
                            .gutter_style(self.editor_gutter_style())
                            .h(relative(1.)),
                    )
                    .child(zoom_scroll_capture(cx.entity().downgrade())),
            )
    }

    fn empty_state(&self, cx: &Context<Self>) -> Div {
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(PANEL_BG))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(52.))
                    .rounded(px(14.))
                    .bg(rgb(ACCENT_SOFT))
                    .text_color(rgb(ACCENT))
                    .child(icon(IconName::FolderOpen, 24.)),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK))
                    .child("打开配置目录"),
            )
            .child(
                div().text_xs().text_color(rgb(MUTED)).child(
                    "打开按部件分目录组织的模块化配置库，自由组合并生成 Linux 兼容 robot.ini",
                ),
            )
            .child(
                row().pt_2().child(
                    row()
                        .id("empty-open")
                        .cursor_pointer()
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(0xffffff))
                        .hover(|s| s.bg(rgb(ACCENT_HOVER)))
                        .child(icon(IconName::FolderOpen, 14.))
                        .child("选择配置目录")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_folder(window, cx);
                        })),
                ),
            )
    }

    fn list_splitter(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = matches!(self.dragging, Some(DragSplit::CandidateList { .. }));
        div()
            .id("split-list")
            .w(px(7.))
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .bg(rgb(PANEL_BG))
            .child(
                div()
                    .w(px(if active { 3. } else { 1. }))
                    .h_full()
                    .bg(rgb(if active { ACCENT } else { BORDER })),
            )
            .hover(|s| s.bg(rgb(ROW_HOVER)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        this.list_width = DEFAULT_LIST_W;
                        this.dragging = None;
                    } else {
                        let (_, eff_list_w) =
                            this.effective_widths(f32::from(window.viewport_size().width));
                        this.list_width = eff_list_w;
                        this.dragging = Some(DragSplit::CandidateList {
                            start_x: f32::from(ev.position.x),
                            start_w: eff_list_w,
                        });
                    }
                    cx.notify();
                }),
            )
    }

    fn sidebar_splitter(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = matches!(self.dragging, Some(DragSplit::Sidebar { .. }));
        div()
            .id("split-sidebar")
            .w(px(8.))
            .flex_none()
            .h_full()
            .pb(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(3.))
                    .h(px(if active { 48. } else { 28. }))
                    .rounded_full()
                    .when(active, |p| p.bg(rgb(ACCENT)))
                    .when(!active, |p| p.bg(rgba(0x00000000))),
            )
            .hover(|s| s.bg(rgba(0x00000008)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        this.sidebar_width = DEFAULT_SIDEBAR_W;
                        this.dragging = None;
                    } else {
                        let (eff_sidebar_w, _) =
                            this.effective_widths(f32::from(window.viewport_size().width));
                        this.sidebar_width = eff_sidebar_w;
                        this.dragging = Some(DragSplit::Sidebar {
                            start_x: f32::from(ev.position.x),
                            start_w: eff_sidebar_w,
                        });
                    }
                    cx.notify();
                }),
            )
    }

    fn main_card(&self, has_selection: bool, list_w: f32, cx: &Context<Self>) -> Div {
        let count = self.selected_count();
        let message = self.status.clone();

        column()
            .flex_1()
            .mr(px(8.))
            .mb(px(8.))
            .when(self.slots.is_empty(), |c| c.ml(px(8.)))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL_BG))
            .overflow_hidden()
            .child(self.card_toolbar(has_selection, cx))
            .child(if let Some(preview) = &self.preview {
                self.preview_pane(preview, cx)
            } else if self.slots.is_empty() {
                self.empty_state(cx)
            } else {
                let slot = &self.slots[self.active];
                row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .items_stretch()
                    .gap_0()
                    .child(self.candidate_list(slot, list_w, cx))
                    .child(self.list_splitter(cx))
                    .child(self.inspector(slot, cx))
            })
            .child(
                row()
                    .h(px(30.))
                    .flex_none()
                    .px_3()
                    .gap_4()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(STATUS_BG))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .when(!self.slots.is_empty(), |bar| {
                        bar.child(format!(
                            "已选用 {count} / {} 个模块  ·  共 {} 份 INI",
                            self.slots.len(),
                            self.source_files.len()
                        ))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(message))
                    .when(!self.slots.is_empty(), |bar| {
                        bar.child(
                            div()
                                .id("font-size-reset")
                                .cursor_pointer()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(INK)))
                                .child(format!("{}px", self.code_font_size.round() as i32))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_code_font(cx);
                                })),
                        )
                    })
                    .child("UTF-8 · LF"),
            )
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_selection = self.selected_count() > 0;
        let viewport_w = f32::from(window.viewport_size().width);
        let (sidebar_w, list_w) = self.effective_widths(viewport_w);

        column()
            .size_full()
            .text_sm()
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(INK))
            .bg(rgba(SHELL_BG))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let Some(drag) = this.dragging else {
                    return;
                };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.dragging = None;
                    cx.notify();
                    return;
                }
                let viewport_w = f32::from(window.viewport_size().width);
                let dx = f32::from(ev.position.x)
                    - match drag {
                        DragSplit::Sidebar { start_x, .. }
                        | DragSplit::CandidateList { start_x, .. } => start_x,
                    };
                match drag {
                    DragSplit::Sidebar { start_w, .. } => {
                        let max_w =
                            (viewport_w - MIN_INSPECTOR_W - SPLIT_CHROME_W - this.list_width)
                                .clamp(MIN_SIDEBAR_W, MAX_SIDEBAR_W);
                        this.sidebar_width = (start_w + dx).clamp(MIN_SIDEBAR_W, max_w);
                    }
                    DragSplit::CandidateList { start_w, .. } => {
                        let max_w =
                            (viewport_w - MIN_INSPECTOR_W - SPLIT_CHROME_W - this.sidebar_width)
                                .clamp(MIN_LIST_W, MAX_LIST_W);
                        this.list_width = (start_w + dx).clamp(MIN_LIST_W, max_w);
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(self.title_bar())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .items_stretch()
                    .gap_0()
                    .when(!self.slots.is_empty(), |r| {
                        r.child(self.sidebar(has_selection, sidebar_w, cx))
                            .child(self.sidebar_splitter(cx))
                    })
                    .child(self.main_card(has_selection, list_w, cx)),
            )
    }
}

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1240.), px(780.)), cx)),
            window_min_size: Some(size(px(900.), px(560.))),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            ..TitleBar::window_options()
        };
        open_window(options, cx, |window, cx| {
            window.set_window_title("Config Tool");
            let studio = cx.new(|_| Studio::default());
            let weak_close = studio.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let Some(studio) = weak_close.upgrade() else {
                    return true;
                };
                if studio.read(cx).force_close || !studio.read(cx).has_modifications() {
                    return true;
                }
                let rx = window.prompt(
                    PromptLevel::Warning,
                    "仍有未保存的修改，确定退出吗？",
                    Some("退出后当前未导出的编辑将不会保留，源模板文件不受影响。"),
                    &[PromptButton::ok("放弃并退出"), PromptButton::cancel("取消")],
                    cx,
                );
                window
                    .spawn(cx, async move |cx| {
                        if rx.await == Ok(0) {
                            let _ = cx.update(|window, cx| {
                                studio.update(cx, |s, _| s.force_close = true);
                                window.remove_window();
                            });
                        }
                    })
                    .detach();
                false
            });
            let weak_keys = studio.downgrade();
            cx.intercept_keystrokes(move |ev, window, cx| {
                let ks = &ev.keystroke;
                if !ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                if !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("s") {
                    let _ = weak_keys.update(cx, |this, cx| this.quick_save(window, cx));
                    cx.stop_propagation();
                    return;
                }
                let action = match ks.key.as_str() {
                    "=" | "+" => Some(1.0),
                    "-" | "_" => Some(-1.0),
                    "0" => Some(0.0),
                    _ => None,
                };
                if let Some(delta) = action {
                    let _ = weak_keys.update(cx, |this, cx| {
                        if delta == 0.0 {
                            this.reset_code_font(cx);
                        } else {
                            this.adjust_code_font(delta, cx);
                        }
                    });
                    cx.stop_propagation();
                }
            })
            .detach();
            studio
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{PathBuf, Selection, Studio, config, fs};
    use std::io;

    const ROBOT: &str = "[R.BASIC]\nName=Test\n";

    fn selected_studio(case: &str) -> io::Result<Studio> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("studio-{case}-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("Robot"))?;
        fs::create_dir(root.join("Head"))?;
        fs::write(root.join("Robot/base.ini"), ROBOT)?;
        fs::write(root.join("Head/head.ini"), "[R.H.BASIC]\nDof=2\n")?;
        let mut studio = Studio::default();
        let lib = config::scan(&root)?;
        assert!(studio.apply_loaded_library(root, lib, 0));
        for slot in &mut studio.slots {
            slot.selected = Some(Selection::clean(0));
        }
        Ok(studio)
    }

    #[cfg(windows)]
    #[test]
    fn locked_selection_survives_refresh_and_unlock_does_not_allow_overwrite() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let mut studio = selected_studio("lock")?;
        let source = studio.root.join("Robot/base.ini");
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&source)?;
        let lib = config::scan(&studio.root)?;
        assert_eq!(lib.source_files.len(), 1);
        assert_eq!(studio.refresh_slots(lib), 1);
        assert_eq!(studio.selected_count(), 2);
        let robot = &studio.slots[0];
        assert!(robot.selected.as_ref().unwrap().source_missing);
        assert_eq!(robot.category.candidates[0].source_path, source);
        drop(lock);

        studio.mark_edited("Head");
        studio.write_export(source.clone(), "merged".into());
        assert_eq!(fs::read_to_string(&source)?, ROBOT);
        assert!(studio.last_export_path.is_none());
        assert!(studio.has_modifications());
        assert_eq!(studio.refresh_slots(config::scan(&studio.root)?), 0);
        assert_eq!(studio.selected_count(), 2);
        assert!(!studio.slots[0].selected.as_ref().unwrap().source_missing);
        assert_eq!(studio.slots[0].category.candidates.len(), 1);
        fs::remove_dir_all(studio.root)
    }

    #[test]
    fn missing_template_stays_protected_and_cache_expires_on_deselect() -> io::Result<()> {
        let mut studio = selected_studio("missing")?;
        let source = studio.root.join("Robot/base.ini");
        studio.mark_edited("Robot");
        fs::remove_file(&source)?;
        fs::write(
            studio.root.join("Robot/other.ini"),
            "[R.BASIC]\nName=Other\n",
        )?;
        for _ in 0..2 {
            assert_eq!(studio.refresh_slots(config::scan(&studio.root)?), 1);
            assert_eq!(studio.slots[0].category.candidates.len(), 2);
        }
        studio.write_export(source.clone(), "merged".into());
        assert!(!source.exists());
        assert!(studio.has_modifications());
        #[cfg(windows)]
        {
            let upper_case = studio.root.join("Robot/BASE.INI");
            studio.write_export(upper_case.clone(), "merged".into());
            assert!(!upper_case.exists());
        }
        let slot = &mut studio.slots[0];
        slot.clear_selection();
        assert!(slot.selected.is_none());
        assert_eq!(slot.inspected, Some(0));
        assert_eq!(slot.category.candidates.len(), 1);
        assert_eq!(slot.category.candidates[0].source_name, "other.ini");
        fs::remove_dir_all(studio.root)
    }

    #[test]
    fn edits_during_load_cancel_switch_even_if_already_dirty() -> io::Result<()> {
        let mut studio = selected_studio("switch")?;
        studio.mark_edited("Head");
        let before_scan = studio.edit_revision;
        let lib = config::scan(&studio.root)?;
        studio.mark_edited("Head");
        assert!(!studio.apply_loaded_library(PathBuf::from("other"), lib, before_scan));
        assert_eq!(studio.selected_count(), 2);
        assert!(studio.has_modifications());
        fs::remove_dir_all(studio.root)
    }
}
