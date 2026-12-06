// QuickCSS, local Themes, and plugin stylesheet registry matching Equicord's
// @api/Styles and @api/Themes backends.

use std::fs;
use std::path::PathBuf;
use std::sync::RwLock;

use serde_json::{json, Value};

use crate::home;

const MAX_CSS_BYTES: usize = 2 << 20;

#[derive(Clone, Debug)]
struct PluginStyle {
    owner: String,
    id: String,
    css: String,
    enabled: bool,
}

static PLUGIN_STYLES: RwLock<Vec<PluginStyle>> = RwLock::new(Vec::new());

fn quick_css_path() -> PathBuf {
    home().join("settings").join("quickCss.css")
}

fn themes_dir() -> PathBuf {
    home().join("themes")
}

fn sanitize_theme_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err("invalid theme filename".to_owned());
    }
    let clean = if trimmed.ends_with(".css") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.theme.css")
    };
    Ok(clean)
}

pub fn get_quick_css() -> String {
    fs::read_to_string(quick_css_path()).unwrap_or_default()
}

pub fn set_quick_css(css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err("QuickCSS exceeds size limit".to_owned());
    }
    let path = quick_css_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("css.tmp");
    fs::write(&tmp, css).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_themes() -> Vec<String> {
    let dir = themes_dir();
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.ends_with(".css") && entry.file_type().is_ok_and(|t| t.is_file())).then_some(name)
        })
        .collect();
    names.sort();
    names
}

pub fn read_theme(name: &str) -> Result<String, String> {
    let file = sanitize_theme_name(name)?;
    fs::read_to_string(themes_dir().join(file)).map_err(|e| e.to_string())
}

pub fn write_theme(name: &str, css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err("theme exceeds size limit".to_owned());
    }
    let file = sanitize_theme_name(name)?;
    let dir = themes_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(file);
    let tmp = path.with_extension("css.tmp");
    fs::write(&tmp, css).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_theme(name: &str) -> Result<(), String> {
    let file = sanitize_theme_name(name)?;
    fs::remove_file(themes_dir().join(file)).map_err(|e| e.to_string())
}

pub fn register_style(owner: &str, id: &str, css: &str) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("style id is required".to_owned());
    }
    if css.len() > MAX_CSS_BYTES {
        return Err("stylesheet exceeds size limit".to_owned());
    }
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    list.retain(|s| !(s.owner == owner && s.id == id));
    list.push(PluginStyle {
        owner: owner.to_owned(),
        id: id.to_owned(),
        css: css.to_owned(),
        enabled: true,
    });
    Ok(())
}

pub fn set_style_enabled(owner: &str, id: &str, enabled: bool) -> bool {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    if let Some(style) = list.iter_mut().find(|s| s.owner == owner && s.id == id) {
        style.enabled = enabled;
        true
    } else {
        false
    }
}

pub fn unregister_style(owner: &str, id: &str) -> bool {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    let before = list.len();
    list.retain(|s| !(s.owner == owner && s.id == id));
    list.len() != before
}

pub fn clear_owner(owner: &str) {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    list.retain(|s| s.owner != owner);
}

pub fn list_styles() -> Value {
    let list = PLUGIN_STYLES.read().unwrap_or_else(|e| e.into_inner());
    Value::Array(
        list.iter()
            .map(|s| {
                json!({
                    "owner": s.owner,
                    "id": s.id,
                    "css": s.css,
                    "enabled": s.enabled,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_css_themes_and_plugin_styles_round_trip() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-styles-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        std::env::set_var("EQUICORD_HOME", &tmp);

        set_quick_css("/* test */\nbody { color: red; }").unwrap();
        assert_eq!(get_quick_css(), "/* test */\nbody { color: red; }");

        write_theme("midnight", "/* midnight */").unwrap();
        assert_eq!(list_themes(), vec!["midnight.theme.css"]);
        assert_eq!(read_theme("midnight").unwrap(), "/* midnight */");
        assert!(write_theme("../escape", "bad").is_err());
        delete_theme("midnight").unwrap();
        assert!(list_themes().is_empty());

        register_style("StyleTest", "main", ".x { display: none; }").unwrap();
        assert!(set_style_enabled("StyleTest", "main", false));
        assert!(list_styles()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "main" && s["enabled"] == false));
        clear_owner("StyleTest");
        assert!(list_styles()
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["owner"] != "StyleTest"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
