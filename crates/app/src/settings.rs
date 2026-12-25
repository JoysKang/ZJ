//! User settings, persisted as a small JSON file shared by all windows.
//!
//! macOS: `~/Library/Application Support/ZJ/settings.json`; elsewhere
//! `$XDG_CONFIG_HOME/zj/settings.json` (or `~/.config/zj/settings.json`). `ZJ_SETTINGS`
//! overrides the path (tests, screenshots). A missing or unreadable file means defaults; a
//! write failure (including refusing to overwrite a file that is not valid JSON) is reported in
//! the window that made the change.

use crate::hidden_files::HiddenFiles;
use gpui_kit::AppContext as _;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
pub const EDITOR_FONT_DEFAULT: f32 = 13.;
pub const EDITOR_FONT_MIN: f32 = 10.;
pub const EDITOR_FONT_MAX: f32 = 24.;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Code editor and diff editor font size in pixels (⌘= / ⌘- / ⌘0).
    pub editor_font_size: f32,
    /// Show files and folders matching the hidden rules (⌘⇧.).
    pub show_hidden: bool,
    /// Ordered name patterns: matching rules hide names, `!` rules keep them visible.
    pub hidden_files: HiddenFiles,
    /// The diff editor opens inline (top / bottom) instead of side by side.
    pub diff_inline: bool,
    /// Single clicks in Source Control navigate the repository review by default.
    pub combined_review: bool,
    /// Source Control lists only repositories with changes.
    pub hide_clean_repos: bool,
    /// Full-text search skips what `.gitignore` ignores (and dot files hidden by default).
    pub search_use_excludes: bool,
    /// The Search view's 排除的文件: prefilled with the usual build and dependency folders,
    /// edited there (an emptied list stays empty).
    pub search_exclude: String,
    /// macOS: the Dock icon's cursor blinks while the app runs (off by default; never with
    /// 减少动态效果).
    pub dock_icon_blink: bool,
    /// macOS: entering a terminal switches to the English input source. On by default.
    pub auto_input_source: bool,
    /// files.autoSave: "afterDelay" (default; 1 s after the last edit), "off" or
    /// "onFocusChange" (when the window loses focus or another tab is chosen).
    pub auto_save: crate::save::AutoSave,
    /// Repositories added by hand to a workspace (开发说明 R03): the workspace folder to the
    /// repositories discovery did not find (deeper than 4 levels, in an ignored folder).
    pub extra_repos: BTreeMap<String, Vec<String>>,
}

/// What 排除的文件 starts with: folders of builds, dependencies and caches, and generated
/// bundles; the user deletes what they do want searched.
pub const SEARCH_EXCLUDE_DEFAULT: &str = "node_modules, target, dist, build, .venv, venv, \
     __pycache__, .next, .nuxt, coverage, *.min.js, *.map";

impl Default for Settings {
    fn default() -> Self {
        Self {
            editor_font_size: EDITOR_FONT_DEFAULT,
            show_hidden: false,
            hidden_files: HiddenFiles::default(),
            diff_inline: true,
            combined_review: true,
            hide_clean_repos: false,
            search_use_excludes: true,
            search_exclude: SEARCH_EXCLUDE_DEFAULT.into(),
            dock_icon_blink: false,
            auto_input_source: true,
            auto_save: crate::save::AutoSave::default(),
            extra_repos: BTreeMap::new(),
        }
    }
}

impl gpui_kit::Global for Settings {}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        // Parallel UI tests need separate settings, recovery and session files.
        if cfg!(test) {
            return Some(
                std::env::temp_dir()
                    .join(format!(
                        "zj-test-settings-{}-{:?}",
                        std::process::id(),
                        std::thread::current().id()
                    ))
                    .join("settings.json"),
            );
        }
        if let Some(path) = std::env::var_os("ZJ_SETTINGS") {
            return Some(PathBuf::from(path));
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if cfg!(target_os = "macos") {
            return home.map(|home| home.join("Library/Application Support/ZJ/settings.json"));
        }
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.map(|home| home.join(".config")))
            .map(|dir| dir.join("zj/settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) => Self::from_json(&value),
                Err(error) => {
                    eprintln!("event=settings_invalid error={error}");
                    Self::default()
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                eprintln!("event=settings_unreadable error={error}");
                Self::default()
            }
        }
    }

    /// Unknown keys are ignored and missing or mistyped ones keep their defaults, so files
    /// written by other versions still load.
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        let flag =
            |key: &str, default: bool| value.get(key).and_then(Value::as_bool).unwrap_or(default);
        Self {
            editor_font_size: value
                .get("editor_font_size")
                .and_then(Value::as_f64)
                .map(|size| (size as f32).clamp(EDITOR_FONT_MIN, EDITOR_FONT_MAX))
                .unwrap_or(defaults.editor_font_size),
            show_hidden: flag("show_hidden", defaults.show_hidden),
            hidden_files: value
                .get("hidden_files")
                .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
                .and_then(|patterns| HiddenFiles::new(patterns).ok())
                .unwrap_or(defaults.hidden_files),
            diff_inline: flag("diff_inline", defaults.diff_inline),
            combined_review: flag("combined_review", defaults.combined_review),
            hide_clean_repos: flag("hide_clean_repos", defaults.hide_clean_repos),
            search_use_excludes: flag("search_use_excludes", defaults.search_use_excludes),
            search_exclude: value
                .get("search_exclude")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or(defaults.search_exclude),
            dock_icon_blink: flag("dock_icon_blink", defaults.dock_icon_blink),
            auto_input_source: flag("auto_input_source", defaults.auto_input_source),
            auto_save: value
                .get("auto_save")
                .and_then(Value::as_str)
                .map(crate::save::AutoSave::parse)
                .unwrap_or(defaults.auto_save),
            extra_repos: value
                .get("extra_repos")
                .and_then(Value::as_object)
                .map(|roots| {
                    roots
                        .iter()
                        .map(|(root, repos)| {
                            let repos = repos
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|repo| repo.as_str().map(str::to_string))
                                .collect();
                            (root.clone(), repos)
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "editor_font_size": self.editor_font_size,
            "show_hidden": self.show_hidden,
            "hidden_files": self.hidden_files.patterns(),
            "diff_inline": self.diff_inline,
            "combined_review": self.combined_review,
            "hide_clean_repos": self.hide_clean_repos,
            "search_use_excludes": self.search_use_excludes,
            "search_exclude": self.search_exclude,
            "dock_icon_blink": self.dock_icon_blink,
            "auto_input_source": self.auto_input_source,
            "auto_save": self.auto_save.as_str(),
            "extra_repos": self.extra_repos,
        })
    }

    /// Settings from the file the user edited by hand: unlike `load_from`, a file that does
    /// not parse is an error, so a typo never puts the defaults into effect.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(value @ Value::Object(_)) => {
                let mut settings = Self::from_json(&value);
                if let Some(value) = value.get("hidden_files") {
                    let patterns =
                        serde_json::from_value::<Vec<String>>(value.clone()).map_err(|_| {
                            "hidden_files 必须是文件或文件夹名称模式的字符串数组".to_string()
                        })?;
                    settings.hidden_files = HiddenFiles::new(patterns)?;
                }
                Ok(settings)
            }
            Ok(_) => Err("设置文件不是 JSON 对象".into()),
            Err(error) => Err(format!("设置文件不是有效的 JSON：{error}")),
        }
    }

    /// Adds the editable rule list without replacing existing text or unknown settings.
    /// The returned offset is a UTF-8 byte index for a reversible buffer insertion.
    pub fn hidden_files_insertion(&self, text: &str) -> Option<(usize, String)> {
        let value: Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        if object.contains_key("hidden_files") {
            return None;
        }
        let offset = text.rfind('}')?;
        let comma = if object.is_empty() { "" } else { "," };
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let patterns = serde_json::to_string(self.hidden_files.patterns()).ok()?;
        Some((
            offset,
            format!("{comma}{newline}  \"hidden_files\": {patterns}{newline}"),
        ))
    }

    /// Writes through a temporary file and a rename, so a crash never leaves half a file. Keys
    /// this version does not know are kept. A file that is not a JSON object is left alone and
    /// reported, so a typo made by hand never costs the rest of the settings.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let mut merged = match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => map,
                Ok(_) => return Err(io::Error::other("设置文件不是 JSON 对象，未覆盖")),
                Err(error) => {
                    return Err(io::Error::other(format!(
                        "设置文件不是有效的 JSON（{error}），未覆盖"
                    )));
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Default::default(),
            Err(error) => return Err(error),
        };
        if let Value::Object(known) = self.to_json() {
            merged.extend(known);
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("json.tmp");
        let text = serde_json::to_vec_pretty(&Value::Object(merged)).map_err(io::Error::other)?;
        fs::write(&temporary, text)?;
        fs::rename(&temporary, path)
    }
}

/// Orders background writes: each change takes a number, and a write that finds a newer one
/// already on disk is skipped, so rapid changes (⌘= ⌘= ⌘=) never leave an older value behind.
static NEXT_WRITE: AtomicU64 = AtomicU64::new(1);
#[cfg(not(test))]
static WRITTEN: Mutex<u64> = Mutex::new(0);
#[cfg(test)]
std::thread_local! {
    static TEST_WRITTEN: std::sync::Arc<Mutex<u64>> = std::sync::Arc::new(Mutex::new(0));
}

fn save_in_order(
    written: &Mutex<u64>,
    settings: &Settings,
    path: &Path,
    write: u64,
) -> io::Result<()> {
    let mut written = written
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *written > write {
        return Ok(());
    }
    settings.save_to(path)?;
    *written = write;
    Ok(())
}

/// Puts settings read from the file into effect in every window, without writing them back.
pub fn apply(settings: Settings, cx: &mut gpui_kit::App) {
    crate::theme::apply_editor_font(settings.editor_font_size, cx);
    cx.set_global(settings);
    cx.refresh_windows();
}

/// Changes the settings for every window and saves them in the background. Returns the
/// receiver of the write result so the caller can show a failure.
pub fn update(
    cx: &mut gpui_kit::App,
    change: impl FnOnce(&mut Settings),
) -> gpui_kit::Task<io::Result<()>> {
    let mut settings = cx.global::<Settings>().clone();
    change(&mut settings);
    crate::theme::apply_editor_font(settings.editor_font_size, cx);
    cx.set_global(settings.clone());
    cx.refresh_windows();
    let write = NEXT_WRITE.fetch_add(1, Ordering::Relaxed);
    // Capture the caller's test namespace before dispatching to the background executor.
    let path = Settings::path();
    #[cfg(test)]
    let written = TEST_WRITTEN.with(Clone::clone);
    cx.background_spawn(async move {
        match path {
            Some(path) => {
                #[cfg(test)]
                let written = written.as_ref();
                #[cfg(not(test))]
                let written = &WRITTEN;
                save_in_order(written, &settings, &path, write)
            }
            None => Err(io::Error::other("找不到设置目录（HOME 未设置）")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_edited_files_parse_or_say_why() {
        let parsed = Settings::parse(br#"{"editor_font_size": 18, "show_hidden": true}"#).unwrap();
        assert_eq!(parsed.editor_font_size, 18.);
        assert!(parsed.show_hidden);
        assert!(Settings::parse(b"{ \"editor_font_size\": 18,").is_err());
        assert!(Settings::parse(b"[]").is_err());
    }

    #[test]
    fn hidden_file_settings_defaults_and_round_trip() {
        for value in [
            json!({}),
            json!({"hidden_files": false}),
            json!({"hidden_files": [1]}),
        ] {
            assert_eq!(
                Settings::from_json(&value).hidden_files,
                HiddenFiles::default()
            );
        }
        for value in [
            json!({"hidden_files": false}),
            json!({"hidden_files": "*.log"}),
            json!({"hidden_files": ["*.log", 1]}),
        ] {
            assert_eq!(
                Settings::from_json(&value).hidden_files,
                HiddenFiles::default()
            );
            let error = Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap_err();
            assert!(error.contains("hidden_files"), "{error}");
        }
        for patterns in [vec!["*.log", "!keep.log"], vec![]] {
            let value = json!({"hidden_files": patterns});
            let settings = Settings::from_json(&value);
            assert_eq!(settings.to_json()["hidden_files"], value["hidden_files"]);
            assert_eq!(
                Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
                settings
            );
        }
        for pattern in ["src/cache", "!", "[z-a]"] {
            let value = json!({"hidden_files": [pattern]});
            let error = Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap_err();
            assert!(error.contains("hidden_files"), "{error}");
            assert_eq!(
                Settings::from_json(&value).hidden_files,
                HiddenFiles::default()
            );
        }
    }

    #[test]
    fn hidden_file_insertion_preserves_the_original_buffer() {
        let settings = Settings {
            hidden_files: HiddenFiles::new(vec!["*.log".into(), "!keep.log".into()]).unwrap(),
            ..Settings::default()
        };
        for text in [
            "{}",
            "{  }\n",
            "{\n  \"future_key\": {\"名字\": [1, 2]},\n  \"show_hidden\": true\n}\n",
            "{\r\n  \"future_key\": 1\r\n}\r\n",
        ] {
            let (offset, insertion) = settings.hidden_files_insertion(text).unwrap();
            assert_eq!(offset, text.rfind('}').unwrap());
            let result = format!("{}{}{}", &text[..offset], insertion, &text[offset..]);
            assert!(result.starts_with(&text[..offset]));
            assert!(result.ends_with(&text[offset..]));
            let before: Value = serde_json::from_str(text).unwrap();
            let after: Value = serde_json::from_str(&result).unwrap();
            for (key, value) in before.as_object().unwrap() {
                assert_eq!(&after[key], value);
            }
            assert_eq!(
                after["hidden_files"],
                json!(settings.hidden_files.patterns())
            );
        }
        let (offset, insertion) = Settings::default().hidden_files_insertion("{}").unwrap();
        let result = format!("{{{insertion}}}");
        assert_eq!(offset, 1);
        assert_eq!(
            Settings::parse(result.as_bytes()).unwrap(),
            Settings::default()
        );
        for text in [
            r#"{"hidden_files": []}"#,
            r#"{"hidden_files": false}"#,
            "[]",
            "{",
            "",
        ] {
            assert!(settings.hidden_files_insertion(text).is_none(), "{text}");
        }
    }

    #[test]
    fn tests_never_touch_the_users_settings_file() {
        let path = Settings::path().unwrap();
        assert!(path.starts_with(std::env::temp_dir()), "{}", path.display());
    }

    #[test]
    fn parallel_test_settings_keep_independent_write_order() {
        let path = Settings::path().unwrap();
        let written = TEST_WRITTEN.with(Clone::clone);
        let write = NEXT_WRITE.fetch_add(1, Ordering::Relaxed);
        let settings = Settings {
            editor_font_size: 19.,
            ..Settings::default()
        };
        let peer_path = std::thread::spawn(|| {
            let path = Settings::path().unwrap();
            let written = TEST_WRITTEN.with(Clone::clone);
            let write = NEXT_WRITE.fetch_add(1, Ordering::Relaxed);
            let settings = Settings {
                editor_font_size: 11.,
                ..Settings::default()
            };
            save_in_order(&written, &settings, &path, write).unwrap();
            path
        })
        .join()
        .unwrap();
        // A newer write in another test must not suppress this test's earlier write.
        save_in_order(&written, &settings, &path, write).unwrap();
        assert_ne!(path, peer_path);
        assert_eq!(Settings::load_from(&path), settings);
        assert_eq!(Settings::load_from(&peer_path).editor_font_size, 11.);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        fs::remove_dir_all(peer_path.parent().unwrap()).unwrap();
    }

    #[test]
    fn settings_round_trip_and_tolerate_bad_files() {
        let dir = std::env::temp_dir().join(format!("zj-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested/settings.json");
        assert_eq!(Settings::load_from(&path), Settings::default());
        let changed = Settings {
            editor_font_size: 16.,
            show_hidden: true,
            hidden_files: HiddenFiles::new(vec!["*.log".into(), "!keep.log".into()]).unwrap(),
            diff_inline: false,
            combined_review: false,
            hide_clean_repos: true,
            search_use_excludes: false,
            search_exclude: "*.log".into(),
            dock_icon_blink: true,
            auto_input_source: false,
            auto_save: crate::save::AutoSave::AfterDelay,
            extra_repos: BTreeMap::from([("/w".into(), vec!["/w/deep/repo".into()])]),
        };
        changed.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), changed);
        assert!(!path.with_extension("json.tmp").exists());
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        // A hand-made typo is reported, not replaced by defaults.
        assert!(Settings::default().save_to(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        // Keys from other versions survive a write.
        fs::write(&path, r#"{"future_key": [1, 2], "agent": {"default_agent": "legacy", "custom": [{"id": "old"}]}, "show_hidden": false}"#).unwrap();
        changed.save_to(&path).unwrap();
        let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["future_key"], json!([1, 2]));
        assert_eq!(
            written["agent"],
            json!({"default_agent": "legacy", "custom": [{"id": "old"}]})
        );
        assert!(changed.to_json().get("agent").is_none());
        assert_eq!(Settings::load_from(&path), changed);
        // An older write that lands after a newer one is skipped.
        let written = Mutex::new(0);
        save_in_order(&written, &changed, &path, 2).unwrap();
        save_in_order(&written, &Settings::default(), &path, 1).unwrap();
        assert_eq!(Settings::load_from(&path), changed);
        fs::write(
            &path,
            r#"{"editor_font_size": 99, "show_hidden": "yes", "x": 1}"#,
        )
        .unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.editor_font_size, EDITOR_FONT_MAX);
        assert!(!loaded.show_hidden);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_auto_save_defaults_to_after_delay_and_an_explicit_off_stays_off() {
        assert_eq!(
            Settings::from_json(&json!({ "editor_font_size": 13 })),
            Settings::default()
        );
        assert_eq!(
            Settings::from_json(&json!({})).auto_save,
            crate::save::AutoSave::AfterDelay
        );
        assert_eq!(
            Settings::from_json(&json!({ "auto_save": "off" })).auto_save,
            crate::save::AutoSave::Off
        );
        assert_eq!(
            Settings::default().auto_save,
            crate::save::AutoSave::AfterDelay
        );
    }
}
