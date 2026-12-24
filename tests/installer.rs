mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{Finished, HOOK, Place, SETUP, WINGATE, read_lines, wait_until};
use serde_json::{Value, json};
use wingate::shared::state::Settings;

const AGENTS: [&str; 3] = ["claude", "codex", "gemini"];
const PROGRAM: &str = r"C:\Users\a b\wingate\bin\wingate-hook.exe";

fn change_hook(place: &Place, arguments: &[&str]) -> Finished {
    place
        .command(SETUP)
        .args(arguments)
        .output()
        .unwrap()
        .into()
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn other_hooks() -> Value {
    json!({
        "theme": "oscuro ñ",
        "hooks": {
            "PreToolUse": [{"matcher": "*", "hooks": [{"command": "other.exe"}]}],
            "Stop": [{"hooks": [{"command": "stop.exe"}]}],
        },
        "a": 1,
    })
}

fn list_backups(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path());
    files
        .filter(|path| path.to_string_lossy().contains(".bak-wingate-"))
        .collect()
}

#[test]
fn file_is_restored_when_hook_is_added_and_removed() {
    for agent in AGENTS {
        let place = Place::new();
        let (path, text) = (place.path("settings.json"), place.text("settings.json"));
        let original = serde_json::to_string_pretty(&other_hooks()).unwrap() + "\n";
        fs::write(&path, &original).unwrap();

        assert_eq!(
            change_hook(&place, &["add-hook", agent, &text, PROGRAM]).code,
            0
        );
        let settings = read(&path);
        assert_eq!(settings["hooks"]["Stop"], other_hooks()["hooks"]["Stop"]);
        assert_eq!(
            settings["hooks"]["PreToolUse"][0],
            other_hooks()["hooks"]["PreToolUse"][0]
        );
        let backups = list_backups(&place.path(""));
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), original);

        assert_eq!(change_hook(&place, &["remove-hook", &text]).code, 0);
        // The order of the settings stays too.
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn hook_is_what_each_agent_expects() {
    let place = Place::new();
    let add = |agent: &str, program: &str| {
        let name = format!("{agent}{}.json", program.len());
        change_hook(&place, &["add-hook", agent, &place.text(&name), program]);
        read(&place.path(&name))["hooks"].take()
    };
    let claude = json!({"type": "command", "command": PROGRAM, "args": ["claude"], "timeout": 10});
    let claude = json!([{"matcher": "Bash|PowerShell", "hooks": [claude]}]);
    assert_eq!(
        add("claude", PROGRAM),
        json!({"PreToolUse": claude, "PostToolUse": claude, "PostToolUseFailure": claude})
    );
    let codex = format!("& '{PROGRAM}' codex");
    let codex = json!({"type": "command", "command": codex, "timeout": 10});
    let codex = json!([{"matcher": "Bash", "hooks": [codex]}]);
    assert_eq!(
        add("codex", PROGRAM),
        json!({"PreToolUse": codex, "PostToolUse": codex})
    );
    let gemini = format!("& '{PROGRAM}' gemini");
    let gemini = json!({"type": "command", "command": gemini, "timeout": 10_000});
    let gemini = json!([{"matcher": "run_shell_command", "hooks": [gemini]}]);
    assert_eq!(
        add("gemini", PROGRAM),
        json!({"BeforeTool": gemini, "AfterTool": gemini})
    );

    let simple = add("codex", r"C:\Users\a\wingate-hook.exe");
    let command = &simple["PreToolUse"][0]["hooks"][0]["command"];
    assert_eq!(command, r"C:\Users\a\wingate-hook.exe codex");
}

/// Claude asks about each part of a command, so the part that waits needs a rule.
#[test]
fn claude_rules_are_added_and_removed_with_the_hook() {
    let place = Place::new();
    let (path, text) = (place.path("settings.json"), place.text("settings.json"));
    let ours = ["Bash(wingate hold:*)", "PowerShell(wingate hold:*)"];
    for (before, during) in [
        (json!({}), json!({"allow": ours})),
        (
            json!({"permissions": {"allow": ["Bash(ls)"], "deny": ["Bash(rm:*)"]}}),
            json!({"allow": ["Bash(ls)", ours[0], ours[1]], "deny": ["Bash(rm:*)"]}),
        ),
    ] {
        fs::write(&path, before.to_string()).unwrap();
        for _ in 0..2 {
            change_hook(&place, &["add-hook", "claude", &text, PROGRAM]);
            assert_eq!(read(&path)["permissions"], during);
        }
        change_hook(&place, &["remove-hook", &text]);
        assert_eq!(read(&path), before);
    }
}

#[test]
fn nothing_changes_when_hook_is_added_twice() {
    for agent in AGENTS {
        let place = Place::new();
        let text = place.text(r"new folder\settings.json");
        let add = || change_hook(&place, &["add-hook", agent, &text, PROGRAM]).output;
        assert!(add().starts_with("updated"));
        assert!(add().starts_with("already right"));
        assert_eq!(fs::read_dir(place.path("new folder")).unwrap().count(), 1);
    }
}

#[test]
fn old_hook_is_replaced_when_program_moves() {
    for (agent, expected) in [("claude", 3), ("codex", 2), ("gemini", 2)] {
        let place = Place::new();
        let text = place.text("settings.json");
        change_hook(
            &place,
            &["add-hook", agent, &text, r"D:\old\wingate-hook.exe"],
        );
        change_hook(&place, &["add-hook", agent, &text, PROGRAM]);
        let settings = fs::read_to_string(&text).unwrap();
        assert_eq!(settings.matches("wingate-hook.exe").count(), expected);
        assert!(!settings.contains("D:"));
    }
}

#[test]
fn neighbor_is_kept_when_it_shares_our_group() {
    let place = Place::new();
    let path = place.path("settings.json");
    let group = json!({"hooks": [{"command": PROGRAM}, {"command": "other.exe"}]});
    fs::write(&path, json!({"hooks": {"PreToolUse": [group]}}).to_string()).unwrap();
    change_hook(&place, &["remove-hook", &place.text("settings.json")]);
    let expected = json!({"hooks": {"PreToolUse": [{"hooks": [{"command": "other.exe"}]}]}});
    assert_eq!(read(&path), expected);
}

#[test]
fn file_is_untouched_when_there_is_nothing_to_remove() {
    let place = Place::new();
    let (path, text) = (place.path("settings.json"), place.text("settings.json"));
    assert_eq!(change_hook(&place, &["remove-hook", &text]).code, 0);
    assert!(!path.exists());
    for settings in ["{}", r#"{"hooks": {}}"#, r#"{"hooks": {"PreToolUse": []}}"#] {
        fs::write(&path, settings).unwrap();
        assert_eq!(change_hook(&place, &["remove-hook", &text]).code, 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), settings);
    }
}

#[test]
fn file_is_kept_when_it_cannot_be_understood() {
    let place = Place::new();
    let (path, text) = (place.path("settings.json"), place.text("settings.json"));
    for settings in ["{", "[]", "{\"a\": 1 // comment\n}", r#"{"hooks": 1}"#] {
        fs::write(&path, settings).unwrap();
        let result = change_hook(&place, &["add-hook", "claude", &text, PROGRAM]);
        assert_eq!(result.code, 1);
        assert!(result.output.contains("was not changed"), "{result:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), settings);
    }
    assert_eq!(change_hook(&place, &["wrong"]).code, 2);
}

/// The installer wrote every default to the file, so a new one must replace the old one.
#[test]
fn old_default_is_replaced_and_other_settings_stay() {
    let place = Place::new();
    let (path, text) = (place.path("config.json"), place.text("config.json"));
    let add = || change_hook(&place, &["add-settings", &text]).output;
    assert!(add().starts_with("updated"));
    assert_eq!(read(&path), Settings::default().to_json());
    for (before, after) in [
        (
            json!({"slots": 1, "kill_commit_mb": 512, "mine": null}),
            json!({"slots": 1, "kill_commit_mb": 128, "mine": null}),
        ),
        (
            json!({"kill_commit_mb": 700}),
            json!({"kill_commit_mb": 700}),
        ),
        (json!({}), json!({})),
    ] {
        fs::write(&path, before.to_string()).unwrap();
        add();
        assert_eq!(read(&path), after);
        assert!(add().starts_with("already right"));
    }
}

/// An installation that shares nothing with the user's own.
struct Installation {
    place: Place,
    name: String,
}

impl Installation {
    fn prepare() -> Self {
        let place = Place::new();
        let unique = place
            .path("")
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(' ', "-");
        let installation = Self {
            place,
            name: format!("WingateTest-{unique}"),
        };
        for folder in ["claude", "codex", r"gemini\.gemini", "one more"] {
            fs::create_dir_all(installation.place.path(folder)).unwrap();
        }
        let hooks = |event: &str| json!({"hooks": {event: [{"hooks": [{"command": "o.exe"}]}]}});
        fs::write(installation.claude(), hooks("PreToolUse").to_string()).unwrap();
        fs::write(installation.gemini(), hooks("BeforeTool").to_string()).unwrap();
        let path = r"%USERPROFILE%\other";
        installation.registry(&["add", "/v", "Path", "/t", "REG_EXPAND_SZ", "/d", path, "/f"]);
        installation
    }

    fn install(options: &[&str]) -> Self {
        let installation = Self::prepare();
        let hooks = ["-NoGuard", "-ClaudeHook", "-CodexHook", "-GeminiHook"];
        installation.run_installer(if options.is_empty() { &hooks } else { options });
        installation
    }

    fn run_script(&self, script: &str, options: &[&str]) -> Finished {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join(script);
        self.command("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script)
            .args(["-TaskName", &self.name, "-EnvironmentKey"])
            .arg(format!(r"HKCU:\Software\{}", self.name))
            .args(options)
            .stdin(Stdio::null())
            .output()
            .unwrap()
            .into()
    }

    fn run_installer(&self, options: &[&str]) {
        let programs = Path::new(WINGATE).parent().unwrap().to_str().unwrap();
        let options = [&["-ProgramFolder", programs], options].concat();
        let result = self.run_script("install.ps1", &options);
        assert_eq!(result.code, 0, "{result:?}");
    }

    fn run_uninstaller(&self, options: &[&str]) {
        let result = self.run_script("uninstall.ps1", options);
        assert_eq!(result.code, 0, "{result:?}");
    }

    fn command(&self, program: &str) -> Command {
        let mut command = self.place.command(program);
        command
            .env("LOCALAPPDATA", self.place.path("local"))
            .env("CLAUDE_CONFIG_DIR", self.place.path("claude"))
            .env("CODEX_HOME", self.place.path("codex"))
            .env("GEMINI_CLI_HOME", self.place.path("gemini"));
        command
    }

    fn registry(&self, arguments: &[&str]) -> String {
        let key = format!(r"HKCU\Software\{}", self.name);
        let mut command = Command::new("reg");
        let output = command
            .arg(arguments[0])
            .arg(key)
            .args(&arguments[1..])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn has_login_task(&self) -> bool {
        let query = Command::new("schtasks")
            .args(["/query", "/tn", &self.name])
            .output();
        query.unwrap().status.success()
    }

    fn programs(&self) -> PathBuf {
        self.place.path(r"local\wingate")
    }

    fn claude(&self) -> PathBuf {
        self.place.path(r"claude\settings.json")
    }

    fn codex(&self) -> PathBuf {
        self.place.path(r"codex\hooks.json")
    }

    fn gemini(&self) -> PathBuf {
        self.place.path(r"gemini\.gemini\settings.json")
    }

    fn count_hooks(&self) -> [usize; 3] {
        [self.claude(), self.codex(), self.gemini()].map(|path| {
            let text = fs::read_to_string(path).unwrap_or_default();
            text.matches("wingate-hook.exe").count()
        })
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        for action in [&["/end"][..], &["/delete", "/f"]] {
            let _ = Command::new("schtasks")
                .args(action)
                .args(["/tn", &self.name])
                .output();
        }
        self.registry(&["delete", "/f"]);
    }
}

#[test]
fn installed_programs_work_together() {
    let installation = Installation::install(&[]);
    let program = |name: &str| installation.programs().join("bin").join(name);
    let mut command = installation.command(program("wingate.exe").to_str().unwrap());
    let result: Finished = command
        .args(["cmd", "/c", "exit 7"])
        .output()
        .unwrap()
        .into();
    assert_eq!(result.code, 7);
    let log = read_lines(&installation.place.home().join("log.jsonl"));
    assert_eq!(log[0]["command"], "cmd /c exit 7");
    for file in fs::read_dir(program("")).unwrap() {
        assert_eq!(file.unwrap().path().extension().unwrap(), "exe");
    }
    assert!(program("wingate-hook.exe").exists() && Path::new(HOOK).exists());
    assert!(!installation.has_login_task());
}

#[test]
fn nothing_is_duplicated_when_installed_twice() {
    let installation = Installation::install(&[]);
    let read_everything = || {
        let texts = [
            installation.claude(),
            installation.codex(),
            installation.gemini(),
            installation.place.home().join("config.json"),
        ]
        .map(|path| fs::read_to_string(path).unwrap());
        let backups = list_backups(&installation.place.path("claude")).len();
        (texts, backups, installation.registry(&["query"]))
    };
    let before = read_everything();
    installation.run_installer(&["-NoGuard", "-ClaudeHook", "-CodexHook", "-GeminiHook"]);
    assert_eq!(read_everything(), before);
    assert_eq!(installation.count_hooks(), [3, 2, 2]);
}

#[test]
fn only_the_named_folder_gets_the_hook_when_no_agent_is_chosen() {
    let folder = Installation::prepare();
    let more = folder.place.text("one more");
    folder.run_installer(&["-NoGuard", "-ClaudeConfigDir", &more]);
    assert_eq!(folder.count_hooks(), [0, 0, 0]);
    let text = fs::read_to_string(folder.place.path(r"one more\settings.json")).unwrap();
    assert!(text.contains("wingate-hook.exe"));
}

/// Otherwise the guard would log what it stops in a folder where `wingate` never looks.
#[test]
fn chosen_state_folder_is_kept_until_purged() {
    let installation = Installation::install(&["-NoGuard"]);
    let home = installation.place.home().to_str().unwrap().to_owned();
    assert!(
        installation
            .registry(&["query", "/v", "WINGATE_HOME"])
            .contains(&home)
    );
    installation.run_uninstaller(&["-Purge"]);
    assert!(!installation.registry(&["query"]).contains("WINGATE_HOME"));
}

#[test]
fn python_version_and_user_settings_are_handled_when_updating() {
    let installation = Installation::prepare();
    let old = installation.programs().join(r"venv\Scripts");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("python.exe"), "").unwrap();
    installation.place.write_settings(&json!({"slots": 1}));

    let refusal = installation.run_script("uninstall.ps1", &[]);
    assert_eq!(refusal.code, 1);
    assert!(old.exists());

    installation.run_installer(&["-NoGuard"]);
    assert!(!old.exists());
    assert_eq!(
        read(&installation.place.home().join("config.json")),
        json!({"slots": 1})
    );
}

#[test]
fn only_our_changes_go_when_uninstalled() {
    let installation = Installation::install(&[]);
    installation.run_uninstaller(&[]);
    let other = json!([{"hooks": [{"command": "o.exe"}]}]);
    assert_eq!(
        read(&installation.claude()),
        json!({"hooks": {"PreToolUse": other}})
    );
    assert_eq!(
        read(&installation.gemini()),
        json!({"hooks": {"BeforeTool": other}})
    );
    let path = installation.registry(&["query", "/v", "Path"]);
    assert!(
        path.trim_end()
            .ends_with(r"REG_EXPAND_SZ    %USERPROFILE%\other"),
        "{path}"
    );
    assert!(!installation.programs().exists());
    assert!(installation.place.home().join("config.json").exists());
}

#[test]
fn only_other_files_stay_when_uninstalled_with_purge() {
    let installation = Installation::install(&[]);
    let mine = installation.place.home().join("mine.txt");
    fs::write(&mine, "").unwrap();
    installation.run_uninstaller(&["-Purge"]);
    let left = fs::read_dir(installation.place.home()).unwrap();
    assert_eq!(
        left.map(|file| file.unwrap().path()).collect::<Vec<_>>(),
        [mine]
    );
}

#[test]
fn guard_runs_until_installed_again_without_it() {
    let installation = Installation::prepare();
    // This guard sees the real processes of the PC, so it must not stop any.
    installation
        .place
        .write_settings(&json!({"guard_dry_run": true, "guard_poll_s": 0.1}));
    installation.run_installer(&[]);
    assert!(installation.has_login_task());
    // While it runs, a second guard ends at once.
    let guard = installation.programs().join(r"bin\wingate-guard.exe");
    wait_until(|| {
        let mut second = installation
            .command(guard.to_str().unwrap())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let has_ended = second
            .try_wait()
            .unwrap()
            .is_some_and(|status| status.success());
        let _ = second.kill();
        second.wait().unwrap();
        has_ended
    });
    installation.run_installer(&["-NoGuard"]);
    assert!(!installation.has_login_task());
}
