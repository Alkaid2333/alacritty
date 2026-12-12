use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::{Builder, NamedTempFile};

use crate::cli::ConfigCommand;
use crate::config::{config_home_dir, installed_config};

const TEMPLATE: &str = include_str!("template.toml");

pub fn run(command: ConfigCommand, config_file: Option<PathBuf>) -> io::Result<()> {
    let (options, reset) = match command {
        ConfigCommand::Generate(options) => (options, false),
        ConfigCommand::Reset(options) => (options, true),
    };
    if options.stdout {
        return io::stdout().lock().write_all(TEMPLATE.as_bytes());
    }

    let path = options
        .config_file
        .or(config_file)
        .or_else(|| installed_config("toml"))
        .map_or_else(default_path, Ok)?;
    if !path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("toml")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a .toml configuration path",
        ));
    }

    write_template(&path, reset).map_err(|err| {
        io::Error::new(err.kind(), format!("could not write {}: {err}", path.display()))
    })?;
    println!("Wrote {}", path.display());
    Ok(())
}

fn default_path() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| config_home_dir().map(|home| home.join(".config")))
        .map(|path| path.join("alacritty/alacritty.toml"))
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no home directory or XDG_CONFIG_HOME")
        })
}

fn write_template(path: &Path, reset: bool) -> io::Result<()> {
    // Follow symlinks when resetting so the active configuration keeps its existing location.
    let existing = if reset {
        match path.canonicalize() {
            Ok(path) => Some(path),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        }
    } else {
        None
    };
    let target = existing.as_deref().unwrap_or(path);
    let parent =
        target.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;

    let mut template = NamedTempFile::new_in(parent)?;
    template.write_all(TEMPLATE.as_bytes())?;
    template.as_file().sync_all()?;
    if existing.is_some() {
        if !target.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "configuration must be a regular file",
            ));
        }
        let mut original = File::open(target)?;
        let mut backup = Builder::new().prefix("alacritty.toml.bak-").tempfile_in(parent)?;
        io::copy(&mut original, &mut backup)?;
        backup.as_file().sync_all()?;
        let (_, backup_path) = backup.keep()?;
        println!("Backup saved to {}", backup_path.display());
        drop(original);
        template.persist(target)?;
    } else {
        template.persist_noclobber(target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UiConfig;

    #[test]
    fn generate_preserves_existing_config_and_reset_saves_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alacritty.toml");
        write_template(&path, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        toml::from_str::<UiConfig>(TEMPLATE).unwrap();
        let examples: String = TEMPLATE
            .lines()
            .filter_map(|line| line.strip_prefix("# "))
            .filter(|line| {
                line.starts_with('[')
                    || line.split_once(" = ").is_some_and(|(key, _)| {
                        key.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    })
            })
            .flat_map(|line| line.chars().chain(['\n']))
            .collect();
        toml::from_str::<UiConfig>(&examples).unwrap();

        let original = "not even valid TOML";
        fs::write(&path, original).unwrap();
        assert_eq!(write_template(&path, false).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        write_template(&path, true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        let backup = dir
            .path()
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name().unwrap().to_string_lossy().starts_with("alacritty.toml.bak-")
            })
            .unwrap();
        assert_eq!(fs::read_to_string(backup).unwrap(), original);
    }
}
