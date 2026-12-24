//! Every call to Windows. The rest of the program needs no `unsafe` code.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::env;
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::mem;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process;
use std::ptr;
use std::slice;
use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_LOCK_VIOLATION, FILETIME, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, SYSTEMTIME, SetHandleInformation, UNICODE_STRING, WAIT_FAILED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
};
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, OpenJobObjectW,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW,
    STARTUPINFOEXW, STARTUPINFOW, SetEvent, TerminateProcess, UpdateProcThreadAttribute,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::core::BOOL;

const JOB_OBJECT_QUERY: u32 = 0x0004;
const LONGEST_TEXT: u32 = 32_768;
const MEBIBYTE: u64 = 1 << 20;

fn check(succeeded: BOOL) -> io::Result<()> {
    if succeeded == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Take a handle that Windows just returned, so that it is closed when dropped.
fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid, and each caller passes one that nobody else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The size of `T`, as Windows wants it in structures and calls.
fn size_of<T>() -> u32 {
    u32::try_from(mem::size_of::<T>()).expect("Windows structures are small")
}

/// Zeroed memory for at least `bytes`, aligned for any Windows structure.
fn allocate(bytes: usize) -> Vec<usize> {
    vec![0; bytes.div_ceil(mem::size_of::<usize>())]
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn read_wide(text: &[u16]) -> String {
    let length = text.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&text[..length.unwrap_or(text.len())])
}

#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub free_percent: u64,
    pub free_commit_mb: u64,
}

pub fn read_memory() -> io::Result<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>(),
        ..Default::default()
    };
    // SAFETY: the structure is writable and says its own size.
    check(unsafe { GlobalMemoryStatusEx(&mut status) })?;
    Ok(Memory {
        free_percent: 100 * status.ullAvailPhys / status.ullTotalPhys,
        free_commit_mb: status.ullAvailPageFile / MEBIBYTE,
    })
}

pub fn format_local_time() -> String {
    let mut now = SYSTEMTIME::default();
    // SAFETY: the structure is writable.
    unsafe { GetLocalTime(&mut now) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

/// Try to lock a range of `file`, which may lie past the end of the file. Returns
/// false when somebody else holds a part of it.
///
/// A file open only for reading can be locked too, so this works in a sandbox that
/// forbids writing. Windows drops the lock when the file is closed or the process
/// dies.
pub fn lock_bytes(file: &File, offset: u64, length: u64) -> io::Result<bool> {
    let mut overlapped = OVERLAPPED::default();
    overlapped.Anonymous.Anonymous.Offset = low_half(offset);
    overlapped.Anonymous.Anonymous.OffsetHigh = low_half(offset >> 32);
    // SAFETY: the file is open, and the call ends before `overlapped` goes away.
    let locked = check(unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            low_half(length),
            low_half(length >> 32),
            &mut overlapped,
        )
    });
    match locked {
        Ok(()) => Ok(true),
        Err(error) => match error.raw_os_error().map(i32::cast_unsigned) {
            Some(ERROR_LOCK_VIOLATION | ERROR_IO_PENDING) => Ok(false),
            _ => Err(error),
        },
    }
}

fn low_half(value: u64) -> u32 {
    u32::try_from(value & u64::from(u32::MAX)).expect("the mask leaves 32 bits")
}

fn build_job_path(name: &str) -> Vec<u16> {
    to_wide(&format!("Local\\{name}"))
}

/// A named Job Object.
pub struct Job(OwnedHandle);

impl Job {
    /// Create a job that only gives its processes a name to be found by.
    pub fn create_for_finding(name: &str) -> io::Result<Self> {
        let path = build_job_path(name);
        // SAFETY: the name ends with a zero.
        own(unsafe { CreateJobObjectW(ptr::null(), path.as_ptr()) }).map(Self)
    }

    /// Create a job that stops its processes when it is dropped.
    pub fn create(name: &str) -> io::Result<Self> {
        let Self(job) = Self::create_for_finding(name)?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the structure is the one that this kind of information needs.
        check(unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                ptr::from_ref(&limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(),
            )
        })?;
        Ok(Self(job))
    }

    /// Add a process, and with it every process that it starts from now on.
    pub fn add(&self, process: &OpenedProcess) -> io::Result<()> {
        // SAFETY: both handles are open.
        check(unsafe {
            AssignProcessToJobObject(self.0.as_raw_handle(), process.0.as_raw_handle())
        })
    }

    pub fn stop_processes(&self, exit_code: u32) -> io::Result<()> {
        // SAFETY: the job is open.
        check(unsafe { TerminateJobObject(self.0.as_raw_handle(), exit_code) })
    }

    pub fn count_processes(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the structure is the one that this kind of information needs.
        check(unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                ptr::from_mut(&mut accounting).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>(),
                ptr::null_mut(),
            )
        })?;
        Ok(accounting.ActiveProcesses)
    }
}

static CANCELLED: OnceLock<OwnedHandle> = OnceLock::new();

/// Tells when to give up: the user presses Ctrl+C, or a process ends.
pub struct Cancellation<'a>(BorrowedHandle<'a>);

impl Cancellation<'static> {
    /// Report Ctrl+C from now on, instead of ending the program at once.
    pub fn listen() -> io::Result<Self> {
        // SAFETY: an event needs neither attributes nor a name.
        let event = own(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })?;
        let event = CANCELLED.get_or_init(|| event);
        // SAFETY: the handler lives as long as the program.
        check(unsafe { SetConsoleCtrlHandler(Some(handle_console_event), 1) })?;
        Ok(Self(event.as_handle()))
    }
}

impl Cancellation<'_> {
    pub fn wait(&self) {
        // SAFETY: the handle is open while it is borrowed.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) };
    }

    /// Sleep. Returns true, at once, if it is time to give up.
    pub fn sleep(&self, duration: Duration) -> bool {
        let milliseconds = u32::try_from(duration.as_millis()).unwrap_or(INFINITE - 1);
        // SAFETY: the handle is open while it is borrowed.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), milliseconds) == WAIT_OBJECT_0 }
    }
}

unsafe extern "system" fn handle_console_event(kind: u32) -> BOOL {
    match CANCELLED.get() {
        Some(event) if matches!(kind, CTRL_C_EVENT | CTRL_BREAK_EVENT) => {
            // SAFETY: the event is never closed.
            unsafe { SetEvent(event.as_raw_handle()) }
        }
        _ => 0,
    }
}

/// Do not pass our input and output on to the processes we start. Otherwise, whoever
/// reads our output would wait for them to end too.
pub fn keep_own_streams() -> io::Result<()> {
    for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: the call takes no pointers.
        let handle = unsafe { GetStdHandle(kind) };
        if !handle.is_null() {
            // SAFETY: as above.
            check(unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) })?;
        }
    }
    Ok(())
}

/// Set a variable that the processes we start will see.
pub fn set_variable(name: &str, value: &str) {
    // SAFETY: Windows allows this even while other threads read the environment.
    unsafe { env::set_var(name, value) };
}

pub struct StartedProcess {
    handle: OwnedHandle,
    pub id: u32,
}

impl StartedProcess {
    /// Wait for the exit code. Returns `None` if the user cancels first.
    pub fn wait(&self, cancellation: &Cancellation) -> io::Result<Option<u32>> {
        let handles = [cancellation.0.as_raw_handle(), self.handle.as_raw_handle()];
        // SAFETY: both handles are open.
        let result = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        if result == WAIT_FAILED {
            return Err(io::Error::last_os_error());
        }
        if result == WAIT_OBJECT_0 {
            return Ok(None);
        }
        let mut exit_code = 0;
        // SAFETY: the process handle is open.
        check(unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut exit_code) })?;
        Ok(Some(exit_code))
    }
}

/// Start a command. With a job, it is in it from its first instruction on.
pub fn start_process(
    executable: &Path,
    command_line: &str,
    job: Option<&Job>,
) -> io::Result<StartedProcess> {
    let executable = to_wide(&executable.to_string_lossy());
    let mut command_line = to_wide(command_line);
    let job = job.map(|job| job.0.as_raw_handle());
    let mut options = job.as_ref().map(StartOptions::with_job).transpose()?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOW>();
    let mut flags = 0;
    if let Some(options) = &mut options {
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>();
        startup.lpAttributeList = options.0.as_mut_ptr().cast();
        flags = EXTENDED_STARTUPINFO_PRESENT;
    }
    let mut started = PROCESS_INFORMATION::default();
    // The new process inherits no handles, but Windows still gives it our input and
    // output.
    // SAFETY: the texts end with a zero, and everything outlives the call.
    check(unsafe {
        CreateProcessW(
            executable.as_ptr(),
            command_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            flags,
            ptr::null(),
            ptr::null(),
            &startup.StartupInfo,
            &mut started,
        )
    })?;
    drop(own(started.hThread)?);
    Ok(StartedProcess {
        handle: own(started.hProcess)?,
        id: started.dwProcessId,
    })
}

/// The memory where Windows keeps the extra options of a new process.
struct StartOptions(Vec<usize>);

impl StartOptions {
    /// `job` must stay in place until the process has started.
    fn with_job(job: &HANDLE) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: without a list, the call only says how much memory it needs.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size) };
        let mut memory = allocate(size);
        // SAFETY: the memory has the size that Windows asked for.
        check(unsafe {
            InitializeProcThreadAttributeList(memory.as_mut_ptr().cast(), 1, 0, &mut size)
        })?;
        let mut options = Self(memory);
        // SAFETY: the list is initialized, and `job` is as large as we say.
        check(unsafe {
            UpdateProcThreadAttribute(
                options.0.as_mut_ptr().cast(),
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                ptr::from_ref(job).cast(),
                mem::size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null(),
            )
        })?;
        Ok(options)
    }
}

impl Drop for StartOptions {
    fn drop(&mut self) {
        // SAFETY: `with_job` initialized the list.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

#[derive(Clone, Debug)]
pub struct ProcessEntry {
    pub process_id: u32,
    pub parent_process_id: u32,
    pub name: String,
}

pub fn list_processes() -> io::Result<Vec<ProcessEntry>> {
    // SAFETY: the call takes no pointers.
    let snapshot = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>(),
        ..Default::default()
    };
    let mut processes = Vec::new();
    // SAFETY: the snapshot is open, and the entry says its own size.
    let mut found = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        processes.push(ProcessEntry {
            process_id: entry.th32ProcessID,
            parent_process_id: entry.th32ParentProcessID,
            name: read_wide(&entry.szExeFile),
        });
        // SAFETY: as above.
        found = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(processes)
}

/// A handle to one process. An ID reused by another process does not change it.
pub struct OpenedProcess(OwnedHandle);

impl OpenedProcess {
    pub fn open(process_id: u32) -> io::Result<Self> {
        Self::open_with(PROCESS_QUERY_LIMITED_INFORMATION, process_id)
    }

    pub fn open_for_stopping(process_id: u32) -> io::Result<Self> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        Self::open_with(access, process_id)
    }

    /// Open a process to wait for its end, and to add it to a job.
    pub fn open_for_watching(process_id: u32) -> io::Result<Self> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION
            | PROCESS_SYNCHRONIZE
            | PROCESS_SET_QUOTA
            | PROCESS_TERMINATE;
        Self::open_with(access, process_id)
    }

    /// Needs a process from `open_for_watching`.
    pub fn when_ended(&self) -> Cancellation<'_> {
        Cancellation(self.0.as_handle())
    }

    fn open_with(access: u32, process_id: u32) -> io::Result<Self> {
        // SAFETY: the call takes no pointers.
        own(unsafe { OpenProcess(access, 0, process_id) }).map(Self)
    }

    pub fn read_creation_time(&self) -> io::Result<u64> {
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        let handle = self.0.as_raw_handle();
        // SAFETY: the four structures are writable.
        check(unsafe {
            GetProcessTimes(handle, &mut created, &mut ended, &mut kernel, &mut user)
        })?;
        Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
    }

    pub fn read_commit_bytes(&self) -> io::Result<u64> {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        // SAFETY: Windows accepts this longer structure, whose size we pass.
        check(unsafe {
            K32GetProcessMemoryInfo(
                self.0.as_raw_handle(),
                ptr::from_mut(&mut memory).cast(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>(),
            )
        })?;
        Ok(memory.PrivateUsage as u64)
    }

    pub fn read_command_line(&self) -> io::Result<String> {
        let size = size_of::<UNICODE_STRING>() + 2 * LONGEST_TEXT;
        let mut buffer = allocate(size as usize);
        // SAFETY: the buffer is writable and has at least the size we pass.
        let status = unsafe {
            NtQueryInformationProcess(
                self.0.as_raw_handle(),
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                size,
                ptr::null_mut(),
            )
        };
        if status != 0 {
            let message = format!("cannot read a command line: {status:#x}");
            return Err(io::Error::other(message));
        }
        // SAFETY: on success, the buffer starts with this structure.
        let text = unsafe { buffer.as_ptr().cast::<UNICODE_STRING>().read() };
        if text.Length == 0 {
            return Ok(String::new());
        }
        // SAFETY: the structure points to text further on in the same buffer.
        let units = unsafe { slice::from_raw_parts(text.Buffer, usize::from(text.Length) / 2) };
        Ok(String::from_utf16_lossy(units))
    }

    pub fn read_path(&self) -> io::Result<PathBuf> {
        let mut size = LONGEST_TEXT;
        let mut buffer = vec![0_u16; size as usize];
        // SAFETY: the buffer is writable and has the size we pass.
        check(unsafe {
            QueryFullProcessImageNameW(self.0.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut size)
        })?;
        Ok(PathBuf::from(read_wide(&buffer)))
    }

    pub fn has_current_user(&self) -> io::Result<bool> {
        let user = UserId::read(self.0.as_raw_handle())?;
        // SAFETY: the call cannot fail, and its result needs no closing.
        let current_user = UserId::read(unsafe { GetCurrentProcess() })?;
        // SAFETY: both IDs point into buffers that are still alive.
        Ok(unsafe { EqualSid(user.as_ptr(), current_user.as_ptr()) } != 0)
    }

    pub fn is_in_job(&self, name: &str) -> io::Result<bool> {
        let path = build_job_path(name);
        // SAFETY: the name ends with a zero.
        let Ok(job) = own(unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, path.as_ptr()) }) else {
            return Ok(false);
        };
        let mut is_in_job = 0;
        // SAFETY: both handles are open.
        check(unsafe {
            IsProcessInJob(self.0.as_raw_handle(), job.as_raw_handle(), &mut is_in_job)
        })?;
        Ok(is_in_job != 0)
    }

    pub fn stop(&self, exit_code: u32) -> io::Result<()> {
        // SAFETY: the handle is open.
        check(unsafe { TerminateProcess(self.0.as_raw_handle(), exit_code) })
    }
}

/// The user that a process runs as.
struct UserId(Vec<usize>);

impl UserId {
    fn read(process: HANDLE) -> io::Result<Self> {
        let mut token = ptr::null_mut();
        // SAFETY: the process handle is open.
        check(unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) })?;
        let token = own(token)?;
        let mut size = 256;
        let mut buffer = allocate(size as usize);
        // SAFETY: the buffer is writable and has the size we pass.
        check(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                size,
                &mut size,
            )
        })?;
        Ok(Self(buffer))
    }

    fn as_ptr(&self) -> *mut c_void {
        // SAFETY: `read` filled the buffer with this structure.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

/// The programs that led to this process, nearest first.
pub fn list_ancestors() -> io::Result<Vec<(u32, PathBuf)>> {
    let parents: HashMap<u32, u32> = list_processes()?
        .into_iter()
        .map(|entry| (entry.process_id, entry.parent_process_id))
        .collect();
    let mut ancestors = Vec::new();
    let mut seen = vec![0, process::id()];
    let mut process_id = process::id();
    while let Some(parent) = parents.get(&process_id)
        && !seen.contains(parent)
    {
        process_id = *parent;
        seen.push(process_id);
        if let Ok(path) = OpenedProcess::open(process_id).and_then(|opened| opened.read_path()) {
            ancestors.push((process_id, path));
        }
    }
    Ok(ancestors)
}
