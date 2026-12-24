use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Find a program as PowerShell and Bash do: on PATH, never in the current folder.
/// A repository could otherwise replace `npx` with a file of its own.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let extensions = read_variable("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    let extensions: Vec<&str> = extensions
        .split(';')
        .filter(|extension| !extension.is_empty())
        .collect();
    if name.contains(['/', '\\', ':']) {
        return find_with_extension(Path::new(name), &extensions);
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|folder| folder.is_absolute())
        .find_map(|folder| find_with_extension(&folder.join(name), &extensions))
}

fn find_with_extension(path: &Path, extensions: &[&str]) -> Option<PathBuf> {
    let text = path.to_str()?;
    let is_complete = extensions
        .iter()
        .any(|extension| ends_with_ignoring_case(text, extension));
    let complete = is_complete.then(|| path.to_path_buf());
    let extended = extensions
        .iter()
        .map(|extension| PathBuf::from(format!("{text}{}", extension.to_lowercase())));
    complete
        .into_iter()
        .chain(extended)
        .find(|path| is_program(path))
}

pub fn ends_with_ignoring_case(text: &str, ending: &str) -> bool {
    text.len() >= ending.len()
        && text.as_bytes()[text.len() - ending.len()..].eq_ignore_ascii_case(ending.as_bytes())
}

fn is_program(path: &Path) -> bool {
    // Windows cannot follow the links that Microsoft Store programs use.
    fs::metadata(path)
        .or_else(|_| fs::symlink_metadata(path))
        .is_ok_and(|details| !details.is_dir())
}

/// Read an environment variable. An empty one counts as missing.
pub fn read_variable(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

/// The folder in an environment variable, or `default` when it is not set.
pub fn find_folder(variable: &str, default: &str) -> PathBuf {
    PathBuf::from(read_variable(variable).unwrap_or_else(|| default.into()))
}

pub fn find_user_folder() -> PathBuf {
    env::home_dir().unwrap_or_default()
}
