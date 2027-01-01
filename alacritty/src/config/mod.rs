use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};
use std::result::Result as StdResult;
use std::{env, fs, io};

use log::{debug, error, info, warn};
use serde::Deserialize;
use serde_yaml::Error as YamlError;
use toml::de::Error as TomlError;
use toml::ser::Error as TomlSeError;
use toml::{Table, Value};

pub mod bell;
pub mod color;
pub mod cursor;
pub mod debug;
pub mod font;
pub mod general;
pub mod monitor;
pub mod scrolling;
pub mod selection;
pub mod serde_utils;
pub mod template;
pub mod terminal;
pub mod ui_config;
pub mod window;

mod bindings;
mod lua;
mod mouse;

use crate::cli::Options;
#[cfg(test)]
pub use crate::config::bindings::Binding;
pub use crate::config::bindings::{
    Action, BindingKey, BindingMode, KeyBinding, MouseAction, MouseEvent, SearchAction, ViAction,
};
pub use crate::config::ui_config::UiConfig;
use crate::logging::LOG_TARGET_CONFIG;

/// Maximum number of depth for the configuration file imports.
pub const IMPORT_RECURSION_LIMIT: usize = 5;

/// Result from config loading.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors occurring during config loading.
#[derive(Debug)]
pub enum Error {
    /// Couldn't read $HOME environment variable.
    ReadingEnvHome(env::VarError),

    /// io error reading file.
    Io(io::Error),

    /// Invalid toml.
    Toml(TomlError),

    /// Invalid Lua configuration.
    Lua(mlua::Error),

    /// Failed toml serialization.
    TomlSe(TomlSeError),

    /// Invalid yaml.
    Yaml(YamlError),
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::ReadingEnvHome(err) => err.source(),
            Error::Io(err) => err.source(),
            Error::Toml(err) => err.source(),
            Error::Lua(err) => err.source(),
            Error::TomlSe(err) => err.source(),
            Error::Yaml(err) => err.source(),
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Error::ReadingEnvHome(err) => {
                write!(f, "Unable to read $HOME environment variable: {err}")
            },
            Error::Io(err) => write!(f, "Error reading config file: {err}"),
            Error::Toml(err) => write!(f, "Config error: {err}"),
            Error::Lua(err) => write!(f, "Lua config error: {err}"),
            Error::TomlSe(err) => write!(f, "Yaml conversion error: {err}"),
            Error::Yaml(err) => write!(f, "Config error: {err}"),
        }
    }
}

impl From<env::VarError> for Error {
    fn from(val: env::VarError) -> Self {
        Error::ReadingEnvHome(val)
    }
}

impl From<io::Error> for Error {
    fn from(val: io::Error) -> Self {
        Error::Io(val)
    }
}

impl From<TomlError> for Error {
    fn from(val: TomlError) -> Self {
        Error::Toml(val)
    }
}

impl From<TomlSeError> for Error {
    fn from(val: TomlSeError) -> Self {
        Error::TomlSe(val)
    }
}

impl From<YamlError> for Error {
    fn from(val: YamlError) -> Self {
        Error::Yaml(val)
    }
}

/// Load the configuration file.
pub fn load(options: &mut Options) -> UiConfig {
    let config_path = options
        .config_file
        .clone()
        .or_else(|| installed_config("toml"))
        .or_else(|| installed_config("yml"));

    // Load the config using the following fallback behavior:
    //  - Config path + CLI overrides
    //  - CLI overrides
    //  - Default
    let mut paths = Vec::new();
    let mut config = match config_path {
        Some(path) => load_from(&path, &mut paths).unwrap_or_else(|_| {
            let mut config = UiConfig::default();
            config.config_paths = paths;
            config
        }),
        None => {
            info!(target: LOG_TARGET_CONFIG, "No config file found; using default");
            UiConfig::default()
        },
    };

    after_loading(&mut config, options);

    config
}

/// Attempt to reload the configuration file.
pub fn reload(
    config_path: &Path,
    options: &mut Options,
    paths: &mut Vec<PathBuf>,
) -> Result<UiConfig> {
    debug!("Reloading configuration file: {config_path:?}");

    // Load config, propagating errors.
    let mut config = load_from(config_path, paths)?;

    after_loading(&mut config, options);

    Ok(config)
}

/// Modifications after the `UiConfig` object is created.
fn after_loading(config: &mut UiConfig, options: &mut Options) {
    // Override config with CLI options.
    options.override_config(config);
    if let Some(path) =
        config.window.background.path.as_mut().filter(|path| !path.as_os_str().is_empty())
    {
        let base_path =
            config.config_paths.first().map_or(Path::new("alacritty.toml"), PathBuf::as_path);
        *path = normalize_import(base_path, &*path);
    }
}

/// Load configuration file and log errors.
fn load_from(path: &Path, paths: &mut Vec<PathBuf>) -> Result<UiConfig> {
    match read_config(path, paths) {
        Ok(config) => Ok(config),
        Err(Error::Io(io)) if io.kind() == io::ErrorKind::NotFound => {
            error!(target: LOG_TARGET_CONFIG, "Unable to load config {path:?}: File not found");
            Err(Error::Io(io))
        },
        Err(err) => {
            error!(target: LOG_TARGET_CONFIG, "Unable to load config {path:?}: {err}");
            Err(err)
        },
    }
}

/// Deserialize configuration file from path.
fn read_config(path: &Path, config_paths: &mut Vec<PathBuf>) -> Result<UiConfig> {
    let path = std::path::absolute(path)?;
    let config = parse_config(&path, config_paths, IMPORT_RECURSION_LIMIT)?;
    let config_value = apply_hooks(config, config_paths)?;

    // Deserialize to concrete type.
    let mut config = UiConfig::deserialize(config_value)?;
    config.config_paths = config_paths.clone();

    Ok(config)
}

/// Deserialize all configuration files as generic Value.
fn parse_config(
    path: &Path,
    config_paths: &mut Vec<PathBuf>,
    recursion_limit: usize,
) -> Result<Value> {
    config_paths.push(path.to_owned());

    // Deserialize the configuration file.
    let mut config = deserialize_config(path, false)?;
    normalize_background_path(&mut config, path);
    if let Some(Value::Array(hooks)) =
        config.get_mut("general").and_then(|general| general.get_mut("lua_hooks"))
    {
        for hook in hooks {
            if let Some(hook_path) = hook.as_str().filter(|path| !path.is_empty()) {
                *hook =
                    Value::String(normalize_import(path, hook_path).to_string_lossy().into_owned());
            }
        }
    }

    let imports = load_imports(&config, path, config_paths, recursion_limit);
    Ok(serde_utils::merge(imports, config))
}

fn apply_hooks(mut config: Value, config_paths: &mut Vec<PathBuf>) -> Result<Value> {
    let Some(hooks) = config
        .get_mut("general")
        .and_then(Value::as_table_mut)
        .and_then(|general| general.remove("lua_hooks"))
    else {
        return Ok(config);
    };
    let invalid =
        || Error::Lua(mlua::Error::runtime("general.lua_hooks must be an array of .lua paths"));
    let Value::Array(hooks) = hooks else { return Err(invalid()) };
    let start = config_paths.len();
    for hook in &hooks {
        let path = Path::new(hook.as_str().ok_or_else(invalid)?);
        if path.extension().is_none_or(|extension| extension != "lua") {
            return Err(invalid());
        }
        config_paths.push(path.to_owned());
    }
    for path in &config_paths[start..] {
        let result = (|| -> StdResult<Value, Box<dyn std::error::Error>> {
            let source = fs::read_to_string(path)?;
            let mut patch = lua::run_hook(path, source.trim_start_matches('\u{FEFF}'), &config)?;
            if patch.get("import").is_some()
                || patch.get("general").is_some_and(|general| {
                    general.get("import").is_some() || general.get("lua_hooks").is_some()
                })
            {
                return Err("a hook cannot change the import or hook list".into());
            }
            normalize_background_path(&mut patch, path);
            Ok(patch)
        })();
        let patch = result
            .map_err(|err| Error::Lua(mlua::Error::runtime(format!("hook {path:?}: {err}"))))?;
        config = serde_utils::merge(config, patch);
    }
    Ok(config)
}

fn normalize_background_path(config: &mut Value, path: &Path) {
    if let Some(value) = config
        .get_mut("window")
        .and_then(|window| window.get_mut("background"))
        .and_then(|background| background.get_mut("path"))
    {
        if let Some(image_path) = value.as_str().filter(|path| !path.is_empty()) {
            *value =
                Value::String(normalize_import(path, image_path).to_string_lossy().into_owned());
        }
    }
}

/// Deserialize a configuration file.
pub fn deserialize_config(path: &Path, warn_pruned: bool) -> Result<Value> {
    let mut contents = fs::read_to_string(path)?;

    // Remove UTF-8 BOM.
    if contents.starts_with('\u{FEFF}') {
        contents = contents.split_off(3);
    }

    // Convert YAML to TOML as a transitionary fallback mechanism.
    let extension = path.extension().unwrap_or_default();
    if extension == "lua" {
        return lua::deserialize(path, &contents).map_err(Error::Lua);
    }
    if (extension == "yaml" || extension == "yml") && !contents.trim().is_empty() {
        warn!(
            "YAML config {path:?} is deprecated, please migrate to TOML using `alacritty migrate`"
        );

        let mut value: serde_yaml::Value = serde_yaml::from_str(&contents)?;
        prune_yaml_nulls(&mut value, warn_pruned);
        contents = toml::to_string(&value)?;
    }

    // Load configuration file as Value.
    let config: Value = toml::from_str(&contents)?;

    Ok(config)
}

/// Load all referenced configuration files.
fn load_imports(
    config: &Value,
    base_path: &Path,
    config_paths: &mut Vec<PathBuf>,
    recursion_limit: usize,
) -> Value {
    // Get paths for all imports.
    let import_paths = match imports(config, base_path, recursion_limit) {
        Ok(import_paths) => import_paths,
        Err(err) => {
            error!(target: LOG_TARGET_CONFIG, "{err}");
            return Value::Table(Table::new());
        },
    };

    // Parse configs for all imports recursively.
    let mut merged = Value::Table(Table::new());
    for import_path in import_paths {
        let path = match import_path {
            Ok(path) => path,
            Err(err) => {
                error!(target: LOG_TARGET_CONFIG, "{err}");
                continue;
            },
        };

        match parse_config(&path, config_paths, recursion_limit - 1) {
            Ok(config) => merged = serde_utils::merge(merged, config),
            Err(Error::Io(io)) if io.kind() == io::ErrorKind::NotFound => {
                info!(target: LOG_TARGET_CONFIG, "Config import not found:\n  {:?}", path.display());
                continue;
            },
            Err(err) => {
                error!(target: LOG_TARGET_CONFIG, "Unable to import config {path:?}: {err}")
            },
        }
    }

    merged
}

/// Get all import paths for a configuration.
pub fn imports(
    config: &Value,
    base_path: &Path,
    recursion_limit: usize,
) -> StdResult<Vec<StdResult<PathBuf, String>>, String> {
    let imports =
        config.get("import").or_else(|| config.get("general").and_then(|g| g.get("import")));
    let imports = match imports {
        Some(Value::Array(imports)) => imports,
        Some(_) => return Err("Invalid import type: expected a sequence".into()),
        None => return Ok(Vec::new()),
    };

    // Limit recursion to prevent infinite loops.
    if !imports.is_empty() && recursion_limit == 0 {
        return Err("Exceeded maximum configuration import depth".into());
    }

    let mut import_paths = Vec::new();

    for import in imports {
        let path = match import {
            Value::String(path) => PathBuf::from(path),
            _ => {
                import_paths.push(Err("Invalid import element type: expected path string".into()));
                continue;
            },
        };

        let normalized = normalize_import(base_path, path);

        import_paths.push(Ok(normalized));
    }

    Ok(import_paths)
}

/// Normalize import paths.
pub fn normalize_import(base_config_path: &Path, import_path: impl Into<PathBuf>) -> PathBuf {
    let mut import_path = import_path.into();

    // Resolve paths relative to user's home directory.
    if let (Ok(stripped), Some(home_dir)) = (import_path.strip_prefix("~/"), config_home_dir()) {
        import_path = home_dir.join(stripped);
    }

    if import_path.is_relative() {
        if let Some(base_config_dir) = base_config_path.parent() {
            import_path = base_config_dir.join(import_path)
        }
    }

    import_path
}

pub(crate) fn config_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(home) = env::var_os("HOME").map(PathBuf::from).filter(|path| path.is_absolute()) {
        return Some(home);
    }
    home::home_dir()
}

/// Prune the nulls from the YAML to ensure TOML compatibility.
fn prune_yaml_nulls(value: &mut serde_yaml::Value, warn_pruned: bool) {
    fn walk(value: &mut serde_yaml::Value, warn_pruned: bool) -> bool {
        match value {
            serde_yaml::Value::Sequence(sequence) => {
                sequence.retain_mut(|value| !walk(value, warn_pruned));
                sequence.is_empty()
            },
            serde_yaml::Value::Mapping(mapping) => {
                mapping.retain(|key, value| {
                    let retain = !walk(value, warn_pruned);
                    if let Some(key_name) = key.as_str().filter(|_| !retain && warn_pruned) {
                        eprintln!("Removing null key \"{key_name}\" from the end config");
                    }
                    retain
                });
                mapping.is_empty()
            },
            serde_yaml::Value::Null => true,
            _ => false,
        }
    }

    if walk(value, warn_pruned) {
        // When the value itself is null return the mapping.
        *value = serde_yaml::Value::Mapping(Default::default());
    }
}

/// Get the location of the first found default config file paths
/// according to the following order:
///
/// 1. $XDG_CONFIG_HOME/alacritty/alacritty.toml
/// 2. $XDG_CONFIG_HOME/alacritty.toml
/// 3. $HOME/.config/alacritty/alacritty.toml
/// 4. $HOME/.alacritty.toml
/// 5. /etc/alacritty/alacritty.toml
#[cfg(not(windows))]
pub fn installed_config(suffix: &str) -> Option<PathBuf> {
    let file_name = format!("alacritty.{suffix}");

    // Try using XDG location by default.
    xdg::BaseDirectories::with_prefix("alacritty")
        .find_config_file(&file_name)
        .or_else(|| xdg::BaseDirectories::new().find_config_file(&file_name))
        .or_else(|| {
            if let Ok(home) = env::var("HOME") {
                // Fallback path: $HOME/.config/alacritty/alacritty.toml.
                let fallback = PathBuf::from(&home).join(".config/alacritty").join(&file_name);
                if fallback.exists() {
                    return Some(fallback);
                }
                // Fallback path: $HOME/.alacritty.toml.
                let hidden_name = format!(".{file_name}");
                let fallback = PathBuf::from(&home).join(hidden_name);
                if fallback.exists() {
                    return Some(fallback);
                }
            }

            let fallback = PathBuf::from("/etc/alacritty").join(&file_name);
            fallback.exists().then_some(fallback)
        })
}

#[cfg(windows)]
pub fn installed_config(suffix: &str) -> Option<PathBuf> {
    let file_name = format!("alacritty.{suffix}");
    [
        env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute()),
        config_home_dir().map(|path| path.join(".config")),
        dirs::config_dir(),
    ]
    .into_iter()
    .flatten()
    .map(|path| path.join("alacritty").join(&file_name))
    .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::window::{BackgroundEffect, BackgroundFit};

    #[test]
    fn empty_config() {
        toml::from_str::<UiConfig>("").unwrap();
    }

    #[test]
    fn borderless_settings_preserve_defaults() {
        let config: UiConfig = toml::from_str(
            r##"
            [window.borderless]
            enabled = true
            corners = "Small"
            border_color = "#8290ab"

            [window.borderless.title_bar]
            height = 40
            show_title = false
        "##,
        )
        .unwrap();
        let frame = config.window.borderless;
        assert!(frame.enabled && frame.border);
        assert_eq!(frame.corners, window::BorderlessCorners::Small);
        assert_eq!(frame.border_color, Some(crate::display::color::Rgb::new(130, 144, 171)));
        assert_eq!(frame.title_bar.height, 40);
        assert!(!frame.title_bar.show_title);
    }

    #[test]
    fn background_axis_fit_modes_deserialize() {
        for (name, fit) in
            [("FitWidth", BackgroundFit::FitWidth), ("FitHeight", BackgroundFit::FitHeight)]
        {
            let config = format!(
                "[window.background]\nfit = \"{name}\"\nscale = 1.25\noffset = {{ x = -8, y = 12 }}"
            );
            let background = toml::from_str::<UiConfig>(&config).unwrap().window.background;
            assert_eq!(background.fit, fit);
            assert_eq!(background.scale, 1.25);
            assert_eq!((background.offset.x, background.offset.y), (-8, 12));
        }
    }

    #[test]
    fn mixed_config_imports_and_background_paths() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("alacritty.toml");
        let modules = dir.path().join("modules");
        fs::create_dir(&modules).unwrap();
        fs::write(
            modules.join("style.toml"),
            r#"
            [window.background]
            path = "wallpaper.png"
            fit = "Custom"
            stretch = { x = 1.5 }
            scale = 0.75

            [window.background.mask]
            effect = "Mica"
            dim = 0.2
            "#,
        )
        .unwrap();
        fs::write(
            modules.join("local.lua"),
            r#"
            return {
                general = { import = { "style.toml" } },
                window = { background = { scale = 1 + 0.25, opacity = 0.4 } },
            }
            "#,
        )
        .unwrap();
        fs::write(modules.join("opacity.toml"), "[window.background]\nopacity = 0.6").unwrap();
        fs::write(
            &main,
            r#"
            [general]
            import = ["modules/local.lua", "modules/opacity.toml"]

            [window.background]
            offset = { x = -10, y = 14 }
            opacity = 0.8
            "#,
        )
        .unwrap();

        let config = read_config(&main, &mut Vec::new()).unwrap();
        let background = config.window.background;
        assert_eq!(background.path, Some(modules.join("wallpaper.png")));
        assert_eq!(background.fit, BackgroundFit::Custom);
        assert_eq!((background.stretch.x, background.stretch.y), (1.5, 1.));
        assert_eq!(background.scale, 1.25);
        assert_eq!(background.opacity.as_f32(), 0.8);
        assert_eq!((background.offset.x, background.offset.y), (-10, 14));
        assert_eq!(background.mask.effect, BackgroundEffect::Mica);
        assert_eq!(config.config_paths.len(), 4);

        fs::write(modules.join("local.lua"), "return { window = { background = { path = '' } } }")
            .unwrap();
        let options = &mut Options::default();
        let config = reload(&main, options, &mut Vec::new()).unwrap();
        assert_eq!(config.window.background.path, Some(PathBuf::new()));
        assert_eq!(config.config_paths.len(), 3);
    }

    #[test]
    fn lua_hooks_apply_in_order_and_track_reload_paths() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("alacritty.toml");
        let modules = dir.path().join("modules");
        fs::create_dir(&modules).unwrap();
        let first = modules.join("first.lua");
        let last = dir.path().join("last.lua");
        fs::write(
            &main,
            r#"
            [general]
            import = ["modules/style.toml"]
            lua_hooks = ["last.lua"]
            [window]
            opacity = 0.5
        "#,
        )
        .unwrap();
        fs::write(modules.join("style.toml"), "[general]\nlua_hooks = [\"first.lua\"]").unwrap();
        fs::write(
            &first,
            "return function(c) return { window = { opacity = c.window.opacity + 0.25 } } end",
        )
        .unwrap();

        let mut paths = Vec::new();
        assert!(read_config(&main, &mut paths).is_err());
        assert!(paths.ends_with(&[first, last.clone()]));

        fs::write(
            &last,
            "return function(c) return { window = { opacity = c.window.opacity - 0.125 } } end",
        )
        .unwrap();
        let config = read_config(&main, &mut Vec::new()).unwrap();
        assert_eq!(config.window.opacity.as_f32(), 0.625);
        assert_eq!(config.config_paths, paths);

        fs::write(&last, "return function() return { general = { lua_hooks = {} } } end").unwrap();
        assert!(read_config(&main, &mut Vec::new()).is_err());
    }

    #[test]
    fn keyboard_bindings_append_in_import_order() {
        use crate::config::bindings::Action;

        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("alacritty.toml");
        fs::write(
            dir.path().join("bindings.toml"),
            r#"
            [[keyboard.bindings]]
            shortcut = "Ctrl+Shift+C"
            action = "Copy"
            "#,
        )
        .unwrap();
        fs::write(
            dir.path().join("bindings.lua"),
            r#"
            return { keyboard = { bindings = {
                { shortcut = "Ctrl+Shift+C", action = "Paste" },
            } } }
            "#,
        )
        .unwrap();
        fs::write(
            &main,
            r#"
            [general]
            import = ["bindings.toml", "bindings.lua"]

            [[keyboard.bindings]]
            key = "C"
            mods = "Control|Shift"
            action = "None"
            "#,
        )
        .unwrap();

        let config = read_config(&main, &mut Vec::new()).unwrap();
        let bindings = config.key_bindings();
        let actions: Vec<_> = bindings
            .iter()
            .filter(|binding| binding.triggers_match(&bindings[0]))
            .map(|binding| &binding.action)
            .collect();
        assert_eq!(actions, [&Action::Copy, &Action::Paste, &Action::None]);
    }

    #[test]
    fn lua_rejects_invalid_config_and_stops_infinite_loops() {
        let path = Path::new("config.lua");
        for script in [
            "return { data = { [1] = 'x', [3] = 'z' } }",
            "local t = {}; t.self = t; return t",
            "return { output = io.open('test.txt', 'w') }",
            "while true do end",
        ] {
            assert!(lua::deserialize(path, script).is_err(), "{script}");
        }
    }

    fn yaml_to_toml(contents: &str) -> String {
        let mut value: serde_yaml::Value = serde_yaml::from_str(contents).unwrap();
        prune_yaml_nulls(&mut value, false);
        toml::to_string(&value).unwrap()
    }

    #[test]
    fn yaml_with_nulls() {
        let contents = r#"
        window:
            blinking: Always
            cursor:
            not_blinking: Always
            some_array:
              - { window: }
              - { window: "Hello" }

        "#;
        let toml = yaml_to_toml(contents);
        assert_eq!(
            toml.trim(),
            r#"[window]
blinking = "Always"
not_blinking = "Always"

[[window.some_array]]
window = "Hello""#
        );
    }

    #[test]
    fn empty_yaml_to_toml() {
        let contents = r#"

        "#;
        let toml = yaml_to_toml(contents);
        assert!(toml.is_empty());
    }
}
