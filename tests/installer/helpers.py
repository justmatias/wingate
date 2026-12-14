import subprocess
import winreg
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class Installation:
    """An installation that shares nothing with the user's own."""

    folder: Path
    task: str
    environment_key: str

    @property
    def program(self) -> Path:
        return self.folder / "local" / "wingate"

    @property
    def launcher(self) -> Path:
        return self.program / "bin" / "wingate.exe"

    @property
    def state(self) -> Path:
        return self.folder / "wingate state"

    @property
    def claude(self) -> Path:
        return self.folder / "claude" / "settings.json"

    @property
    def codex(self) -> Path:
        return self.folder / "codex" / "hooks.json"

    @property
    def gemini(self) -> Path:
        return self.folder / "gemini" / ".gemini" / "settings.json"

    @property
    def environment(self) -> dict[str, str]:
        return {
            "LOCALAPPDATA": str(self.folder / "local"),
            "WINGATE_HOME": str(self.state),
            "CLAUDE_CONFIG_DIR": str(self.claude.parent),
            "CODEX_HOME": str(self.codex.parent),
            "GEMINI_CLI_HOME": str(self.gemini.parent.parent),
        }

    def read_path(self) -> str:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.environment_key) as key:
            return str(winreg.QueryValueEx(key, "Path")[0])

    def read_everything(self) -> dict[str, str]:
        files = (self.claude, self.codex, self.gemini, self.state / "config.json")
        texts = {
            f"{path.parent.name}/{path.name}": path.read_text("utf-8") for path in files
        }
        backups = len(list(self.folder.rglob("*.bak-wingate-*")))
        return {**texts, "path": self.read_path(), "backups": str(backups)}

    def has_login_task(self) -> bool:
        query = ["schtasks", "/query", "/tn", self.task]
        return subprocess.run(query, capture_output=True, check=False).returncode == 0

    def remove_login_task(self) -> None:
        for action in (["/end"], ["/delete", "/f"]):
            command = ["schtasks", *action, "/tn", self.task]
            subprocess.run(command, capture_output=True, check=False)
