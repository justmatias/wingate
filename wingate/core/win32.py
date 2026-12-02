import contextlib
import ctypes
import msvcrt
import os
import subprocess
from collections.abc import Generator, Iterator, Mapping, Sequence
from ctypes import wintypes
from dataclasses import dataclass
from pathlib import Path
from typing import IO, Any

_kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
_advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
_ntdll = ctypes.WinDLL("ntdll")

_PROCESS_TERMINATE = 0x0001
_PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
_THREAD_SUSPEND_RESUME = 0x0002
_TOKEN_QUERY = 0x0008
_JOB_OBJECT_QUERY = 0x0004
_JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000
_JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION = 1
_JOB_OBJECT_EXTENDED_LIMIT_INFORMATION = 9
_PROCESS_COMMAND_LINE_INFORMATION = 60
_TOKEN_USER = 1
_CREATE_SUSPENDED = 0x0004
_SNAP_PROCESS = 0x0002
_SNAP_THREAD = 0x0004
_LOCK_EXCLUSIVE_FAIL_IMMEDIATELY = 0x0003
_INVALID_HANDLE = ctypes.c_void_p(-1).value
_LONGEST_TEXT = 32_768
_MEBIBYTE = 2**20


class _MemoryStatus(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("memory_load", wintypes.DWORD),
        ("total_physical", ctypes.c_ulonglong),
        ("available_physical", ctypes.c_ulonglong),
        ("total_commit", ctypes.c_ulonglong),
        ("available_commit", ctypes.c_ulonglong),
        ("total_virtual", ctypes.c_ulonglong),
        ("available_virtual", ctypes.c_ulonglong),
        ("available_extended_virtual", ctypes.c_ulonglong),
    ]


class _Overlapped(ctypes.Structure):
    _fields_ = [
        ("internal", ctypes.c_void_p),
        ("internal_high", ctypes.c_void_p),
        ("offset_low", wintypes.DWORD),
        ("offset_high", wintypes.DWORD),
        ("event", wintypes.HANDLE),
    ]


class _BasicLimits(ctypes.Structure):
    _fields_ = [
        ("process_time", ctypes.c_longlong),
        ("job_time", ctypes.c_longlong),
        ("limit_flags", wintypes.DWORD),
        ("minimum_working_set", ctypes.c_size_t),
        ("maximum_working_set", ctypes.c_size_t),
        ("active_process_limit", wintypes.DWORD),
        ("affinity", ctypes.c_size_t),
        ("priority_class", wintypes.DWORD),
        ("scheduling_class", wintypes.DWORD),
    ]


class _ExtendedLimits(ctypes.Structure):
    _fields_ = [
        ("basic", _BasicLimits),
        ("io_counters", ctypes.c_ulonglong * 6),
        ("process_memory", ctypes.c_size_t),
        ("job_memory", ctypes.c_size_t),
        ("peak_process_memory", ctypes.c_size_t),
        ("peak_job_memory", ctypes.c_size_t),
    ]


class _JobAccounting(ctypes.Structure):
    _fields_ = [
        ("times", ctypes.c_longlong * 4),
        ("page_faults", wintypes.DWORD),
        ("total_processes", wintypes.DWORD),
        ("active_processes", wintypes.DWORD),
        ("terminated_processes", wintypes.DWORD),
    ]


class _ProcessEntry(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("usage", wintypes.DWORD),
        ("process_id", wintypes.DWORD),
        ("heap_id", ctypes.c_size_t),
        ("module_id", wintypes.DWORD),
        ("threads", wintypes.DWORD),
        ("parent_process_id", wintypes.DWORD),
        ("priority", wintypes.LONG),
        ("flags", wintypes.DWORD),
        ("executable", wintypes.WCHAR * 260),
    ]


class _ThreadEntry(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("usage", wintypes.DWORD),
        ("thread_id", wintypes.DWORD),
        ("owner_process_id", wintypes.DWORD),
        ("base_priority", wintypes.LONG),
        ("delta_priority", wintypes.LONG),
        ("flags", wintypes.DWORD),
    ]


class _ProcessMemory(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("page_faults", wintypes.DWORD),
        ("working_sets_and_pools", ctypes.c_size_t * 6),
        ("page_file", ctypes.c_size_t),
        ("peak_page_file", ctypes.c_size_t),
        ("private_usage", ctypes.c_size_t),
    ]


class _UnicodeString(ctypes.Structure):
    _fields_ = [
        ("length", wintypes.USHORT),
        ("maximum_length", wintypes.USHORT),
        ("buffer", ctypes.c_void_p),
    ]


def _declare_signatures() -> None:
    handle, dword, boolean = wintypes.HANDLE, wintypes.DWORD, wintypes.BOOL
    pointer = ctypes.c_void_p
    signatures: dict[str, tuple[Any, list[Any]]] = {
        "CloseHandle": (boolean, [handle]),
        "GlobalMemoryStatusEx": (boolean, [pointer]),
        "LockFileEx": (boolean, [handle, dword, dword, dword, dword, pointer]),
        "CreateJobObjectW": (handle, [pointer, wintypes.LPCWSTR]),
        "OpenJobObjectW": (handle, [dword, boolean, wintypes.LPCWSTR]),
        "SetInformationJobObject": (boolean, [handle, ctypes.c_int, pointer, dword]),
        "QueryInformationJobObject": (
            boolean,
            [handle, ctypes.c_int, pointer, dword, pointer],
        ),
        "AssignProcessToJobObject": (boolean, [handle, handle]),
        "TerminateJobObject": (boolean, [handle, wintypes.UINT]),
        "IsProcessInJob": (boolean, [handle, handle, pointer]),
        "OpenProcess": (handle, [dword, boolean, dword]),
        "TerminateProcess": (boolean, [handle, wintypes.UINT]),
        "GetCurrentProcess": (handle, []),
        "GetProcessTimes": (boolean, [handle, pointer, pointer, pointer, pointer]),
        "K32GetProcessMemoryInfo": (boolean, [handle, pointer, dword]),
        "QueryFullProcessImageNameW": (
            boolean,
            [handle, dword, wintypes.LPWSTR, pointer],
        ),
        "OpenThread": (handle, [dword, boolean, dword]),
        "ResumeThread": (dword, [handle]),
        "CreateToolhelp32Snapshot": (handle, [dword, dword]),
        "Process32FirstW": (boolean, [handle, pointer]),
        "Process32NextW": (boolean, [handle, pointer]),
        "Thread32First": (boolean, [handle, pointer]),
        "Thread32Next": (boolean, [handle, pointer]),
    }
    for name, (result, arguments) in signatures.items():
        function = getattr(_kernel32, name)
        function.restype = result
        function.argtypes = arguments
    _advapi32.OpenProcessToken.argtypes = [handle, dword, pointer]
    _advapi32.GetTokenInformation.argtypes = [
        handle,
        ctypes.c_int,
        pointer,
        dword,
        pointer,
    ]
    _advapi32.EqualSid.argtypes = [pointer, pointer]
    _ntdll.NtQueryInformationProcess.argtypes = [
        handle,
        ctypes.c_int,
        pointer,
        wintypes.ULONG,
        pointer,
    ]


_declare_signatures()


def _check(succeeded: object) -> None:
    if not succeeded:
        raise ctypes.WinError(ctypes.get_last_error())


@dataclass(frozen=True)
class Memory:
    free_percent: int
    free_commit_mb: int


def read_memory() -> Memory:
    status = _MemoryStatus(size=ctypes.sizeof(_MemoryStatus))
    _check(_kernel32.GlobalMemoryStatusEx(ctypes.byref(status)))
    return Memory(
        free_percent=100 * status.available_physical // status.total_physical,
        free_commit_mb=status.available_commit // _MEBIBYTE,
    )


def lock_bytes(file: IO[bytes], offset: int, length: int = 1) -> bool:
    """Try to lock a range of `file`, which may lie past the end of the file.

    A file open only for reading can be locked too, so this works in a sandbox
    that forbids writing. Windows drops the lock when the file is closed or the
    process dies.
    """
    overlapped = _Overlapped(offset_low=offset & 0xFFFF_FFFF, offset_high=offset >> 32)
    return bool(
        _kernel32.LockFileEx(
            msvcrt.get_osfhandle(file.fileno()),
            _LOCK_EXCLUSIVE_FAIL_IMMEDIATELY,
            0,
            length & 0xFFFF_FFFF,
            length >> 32,
            ctypes.byref(overlapped),
        )
    )


def _build_job_path(name: str) -> str:
    return f"Local\\{name}"


class Job:
    """A named Job Object that stops its processes when it is closed."""

    def __init__(self, name: str) -> None:
        self._handle = _kernel32.CreateJobObjectW(None, _build_job_path(name))
        _check(self._handle)
        limits = _ExtendedLimits()
        limits.basic.limit_flags = _JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        _check(
            _kernel32.SetInformationJobObject(
                self._handle,
                _JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                ctypes.byref(limits),
                ctypes.sizeof(limits),
            )
        )

    def add(self, process: subprocess.Popen[bytes]) -> None:
        process_handle = int(process._handle)  # type: ignore[attr-defined]  # pylint: disable=protected-access
        _check(_kernel32.AssignProcessToJobObject(self._handle, process_handle))

    def stop_processes(self, exit_code: int) -> None:
        _check(_kernel32.TerminateJobObject(self._handle, exit_code))

    def count_processes(self) -> int:
        accounting = _JobAccounting()
        _check(
            _kernel32.QueryInformationJobObject(
                self._handle,
                _JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION,
                ctypes.byref(accounting),
                ctypes.sizeof(accounting),
                None,
            )
        )
        return int(accounting.active_processes)

    def close(self) -> None:
        _kernel32.CloseHandle(self._handle)
        self._handle = None


def start_in_job(
    command_line: str | Sequence[str],
    job: Job,
    environment: Mapping[str, str],
    executable: str | None = None,
) -> subprocess.Popen[bytes]:
    """Start a command paused, add it to `job`, then let it run."""
    process = subprocess.Popen(  # pylint: disable=consider-using-with
        command_line,
        executable=executable,
        env=environment,
        creationflags=_CREATE_SUSPENDED,
    )
    try:
        job.add(process)
        _resume_threads(process.pid)
    except BaseException:
        process.kill()
        process.wait()
        raise
    return process


def _resume_threads(process_id: int) -> None:
    for entry in _walk_snapshot(
        _SNAP_THREAD,
        _ThreadEntry,
        _kernel32.Thread32First,
        _kernel32.Thread32Next,
    ):
        if entry.owner_process_id != process_id:
            continue
        thread = _kernel32.OpenThread(_THREAD_SUSPEND_RESUME, False, entry.thread_id)
        _check(thread)
        previous_count = _kernel32.ResumeThread(thread)
        _kernel32.CloseHandle(thread)
        _check(previous_count != 0xFFFF_FFFF)


def _walk_snapshot(
    flags: int, entry_type: Any, read_first: Any, read_next: Any
) -> Iterator[Any]:
    snapshot = _kernel32.CreateToolhelp32Snapshot(flags, 0)
    _check(snapshot != _INVALID_HANDLE)
    try:
        entry = entry_type(size=ctypes.sizeof(entry_type))
        found = read_first(snapshot, ctypes.byref(entry))
        while found:
            yield entry
            found = read_next(snapshot, ctypes.byref(entry))
    finally:
        _kernel32.CloseHandle(snapshot)


@dataclass(frozen=True)
class ProcessEntry:
    process_id: int
    parent_process_id: int
    name: str


def list_processes() -> list[ProcessEntry]:
    return [
        ProcessEntry(entry.process_id, entry.parent_process_id, entry.executable)
        for entry in _walk_snapshot(
            _SNAP_PROCESS,
            _ProcessEntry,
            _kernel32.Process32FirstW,
            _kernel32.Process32NextW,
        )
    ]


class OpenedProcess:
    """A handle to one process. An ID reused by another process does not change it."""

    def __init__(self, handle: int) -> None:
        self._handle = handle

    def read_creation_time(self) -> int:
        times = [wintypes.FILETIME() for _ in range(4)]
        _check(
            _kernel32.GetProcessTimes(
                self._handle, *(ctypes.byref(time) for time in times)
            )
        )
        created = times[0]
        return (created.dwHighDateTime << 32) | created.dwLowDateTime

    def read_commit_mb(self) -> int:
        memory = _ProcessMemory(size=ctypes.sizeof(_ProcessMemory))
        _check(
            _kernel32.K32GetProcessMemoryInfo(
                self._handle, ctypes.byref(memory), ctypes.sizeof(memory)
            )
        )
        return int(memory.private_usage // _MEBIBYTE)

    def read_command_line(self) -> str:
        buffer = ctypes.create_string_buffer(
            ctypes.sizeof(_UnicodeString) + 2 * _LONGEST_TEXT
        )
        status = _ntdll.NtQueryInformationProcess(
            self._handle,
            _PROCESS_COMMAND_LINE_INFORMATION,
            buffer,
            len(buffer),
            None,
        )
        if status != 0:
            raise OSError(f"cannot read a command line: {status & 0xFFFF_FFFF:#x}")
        text = _UnicodeString.from_buffer(buffer)
        return ctypes.wstring_at(text.buffer, text.length // 2) if text.length else ""

    def read_path(self) -> Path:
        buffer = ctypes.create_unicode_buffer(_LONGEST_TEXT)
        size = wintypes.DWORD(len(buffer))
        _check(
            _kernel32.QueryFullProcessImageNameW(
                self._handle, 0, buffer, ctypes.byref(size)
            )
        )
        return Path(buffer.value)

    def has_current_user(self) -> bool:
        with (
            _read_user(self._handle) as user,
            _read_user(_kernel32.GetCurrentProcess()) as current_user,
        ):
            return bool(_advapi32.EqualSid(user, current_user))

    def is_in_job(self, name: str) -> bool:
        job = _kernel32.OpenJobObjectW(_JOB_OBJECT_QUERY, False, _build_job_path(name))
        if not job:
            return False
        in_job = wintypes.BOOL()
        try:
            _check(_kernel32.IsProcessInJob(self._handle, job, ctypes.byref(in_job)))
        finally:
            _kernel32.CloseHandle(job)
        return bool(in_job)

    def stop(self, exit_code: int) -> None:
        _check(_kernel32.TerminateProcess(self._handle, exit_code))


@contextlib.contextmanager
def _read_user(process_handle: int) -> Generator[int | None, None, None]:
    token = wintypes.HANDLE()
    _check(
        _advapi32.OpenProcessToken(process_handle, _TOKEN_QUERY, ctypes.byref(token))
    )
    try:
        buffer = ctypes.create_string_buffer(256)
        size = wintypes.DWORD()
        _check(
            _advapi32.GetTokenInformation(
                token, _TOKEN_USER, buffer, len(buffer), ctypes.byref(size)
            )
        )
        # The buffer starts with a pointer to the user's ID, stored further on.
        yield ctypes.c_void_p.from_buffer(buffer).value
    finally:
        _kernel32.CloseHandle(token)


@contextlib.contextmanager
def open_process(
    process_id: int, *, for_stopping: bool = False
) -> Generator[OpenedProcess, None, None]:
    access = _PROCESS_QUERY_LIMITED_INFORMATION
    if for_stopping:
        access |= _PROCESS_TERMINATE
    handle = _kernel32.OpenProcess(access, False, process_id)
    _check(handle)
    try:
        yield OpenedProcess(handle)
    finally:
        _kernel32.CloseHandle(handle)


def list_ancestor_paths() -> list[Path]:
    """The programs that led to this process, nearest first."""
    parents = {entry.process_id: entry.parent_process_id for entry in list_processes()}
    paths: list[Path] = []
    seen = {0}
    process_id = os.getppid()
    while process_id in parents and process_id not in seen:
        seen.add(process_id)
        with contextlib.suppress(OSError), open_process(process_id) as process:
            paths.append(process.read_path())
        process_id = parents[process_id]
    return paths
