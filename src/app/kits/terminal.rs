//! Terminal line retention, full-log persistence, and log-file launching.

use super::*;

pub(in crate::app) const TERMINAL_VISIBLE_LINE_LIMIT: usize = 20_000;
pub(in crate::app) const TERMINAL_VISIBLE_LINE_TRIM_TARGET: usize = 18_000;

impl Baboon {
    /// Applies `WorkerMessage::TerminalLine`: a line from background work
    /// that is not a terminal run goes to the focused kit's terminal.
    pub(in crate::app) fn handle_terminal_line(&mut self, line: String) {
        self.terminal_mut().push_line(line);
    }

    /// Applies `WorkerMessage::TerminalRunLine`: a line from the running
    /// command is shown, one from a run that has since been stopped is not,
    /// so a killed process still flushing its output cannot write into the
    /// next command's. It goes to the terminal of the kit that started the
    /// run, whichever kit is focused. Its full log keeps every line either
    /// way.
    pub(in crate::app) fn handle_terminal_run_line(&mut self, run_id: u64, line: String) {
        let Some(terminal) = self.terminal_running(run_id) else {
            return;
        };
        terminal.push_line(line);
    }

    /// Applies `WorkerMessage::TerminalLogError` without changing receive-loop ordering.
    pub(in crate::app) fn handle_terminal_log_error(&mut self, error: String) {
        self.model.error(error);
    }

    /// Applies `WorkerMessage::TerminalDone`; a stale run ID is dropped.
    pub(in crate::app) fn handle_terminal_done(&mut self, run_id: u64) {
        if !self.finish_terminal_run(run_id) {
            return;
        }
        self.finish_tool_string_reload(run_id);
    }

    /// The focused kit's terminal.
    pub(in crate::app) fn terminal(&self) -> &KitTerminal {
        &self.views[self.model.active_kit_id()].terminal
    }

    /// The focused kit's terminal, to change.
    pub(in crate::app) fn terminal_mut(&mut self) -> &mut KitTerminal {
        let kit = self.model.active_kit_id();
        &mut self.views[kit].terminal
    }

    /// The terminal of the kit whose running command is `run_id`, if any:
    /// run ids are unique across kits, so a run's output finds the kit it
    /// started in.
    fn terminal_running(&mut self, run_id: u64) -> Option<&mut KitTerminal> {
        self.views
            .all_mut()
            .map(|view| &mut view.terminal)
            .find(|terminal| terminal.running_id == Some(run_id))
    }

    /// Add lines to `kit`'s terminal, or the focused kit's when `kit` has
    /// closed since the work that wrote them began.
    pub(in crate::app) fn push_terminal_lines_in(&mut self, kit: KitId, lines: impl IntoIterator<Item = String>) {
        let kit = if self.model.kit_index(kit).is_some() { kit } else { self.model.active_kit_id() };
        self.views[kit].terminal.push_lines(lines);
    }

    /// Mark `run_id` finished in the kit running it. `false` when no kit is
    /// running it any more (it was stopped, or its kit closed).
    pub(in crate::app) fn finish_terminal_run(&mut self, run_id: u64) -> bool {
        match self.terminal_running(run_id) {
            Some(terminal) => {
                terminal.finish_run();
                true
            }
            None => false,
        }
    }
}

pub(in crate::app) enum TerminalStopResult {
    Stopped,
    AlreadyExited,
}

pub(in crate::app) fn stop_terminal_process(
    process: &TerminalProcess,
) -> Result<TerminalStopResult, String> {
    #[cfg(target_os = "windows")]
    {
        stop_terminal_process_windows(process)
    }
    #[cfg(not(target_os = "windows"))]
    {
        stop_terminal_process_unix(process)
    }
}

#[cfg(target_os = "windows")]
fn stop_terminal_process_windows(process: &TerminalProcess) -> Result<TerminalStopResult, String> {
    let pid = {
        let mut slot = process
            .child
            .lock()
            .map_err(|_| "terminal process lock was poisoned".to_owned())?;
        let Some(child) = slot.as_mut() else {
            return Ok(TerminalStopResult::AlreadyExited);
        };
        match child
            .try_wait()
            .map_err(|error| format!("could not query terminal process: {error}"))?
        {
            Some(_) => {
                *slot = None;
                return Ok(TerminalStopResult::AlreadyExited);
            }
            None => child.id(),
        }
    };
    let output = background_command("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .output()
        .map_err(|error| format!("could not launch taskkill: {error}"))?;
    if output.status.success() {
        return Ok(TerminalStopResult::Stopped);
    }
    if terminal_process_already_exited(process)? {
        return Ok(TerminalStopResult::AlreadyExited);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("taskkill exited with {}", output.status)
    };
    Err(detail)
}

#[cfg(not(target_os = "windows"))]
fn stop_terminal_process_unix(process: &TerminalProcess) -> Result<TerminalStopResult, String> {
    let mut slot = process
        .child
        .lock()
        .map_err(|_| "terminal process lock was poisoned".to_owned())?;
    let Some(child) = slot.as_mut() else {
        return Ok(TerminalStopResult::AlreadyExited);
    };
    match child
        .try_wait()
        .map_err(|error| format!("could not query terminal process: {error}"))?
    {
        Some(_) => {
            *slot = None;
            Ok(TerminalStopResult::AlreadyExited)
        }
        None => {
            let pid = i32::try_from(child.id())
                .map_err(|_| format!("terminal process id {} is out of range", child.id()))?;
            let process_group = -pid;
            // The shell was spawned with `process_group(0)`, so its children
            // inherit the same process group. A negative pid targets the group.
            let result = unsafe { libc::kill(process_group, libc::SIGKILL) };
            if result == 0 {
                return Ok(TerminalStopResult::Stopped);
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                if child.try_wait().ok().flatten().is_some() {
                    *slot = None;
                }
                return Ok(TerminalStopResult::AlreadyExited);
            }
            Err(format!(
                "could not kill terminal process group {pid}: {error}"
            ))
        }
    }
}

#[cfg(target_os = "windows")]
fn terminal_process_already_exited(process: &TerminalProcess) -> Result<bool, String> {
    let mut slot = process
        .child
        .lock()
        .map_err(|_| "terminal process lock was poisoned".to_owned())?;
    let Some(child) = slot.as_mut() else {
        return Ok(true);
    };
    match child
        .try_wait()
        .map_err(|error| format!("could not query terminal process: {error}"))?
    {
        Some(_) => {
            *slot = None;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The `cmd /S /C "<command> 2>&1"` line a terminal command runs as on
/// Windows. It is passed raw: `Command::arg` would escape the command's own
/// quotes as `\"`, which cmd doesn't read but the tool's C runtime does, so a
/// quoted path with a space (`-tags_dir "D:\tags resolved"`) reached the tool
/// split in two with a literal `"` on each half. `/S` strips just the outer
/// pair of quotes and leaves the command as typed.
#[cfg(any(target_os = "windows", test))]
fn windows_shell_command_line(command: &str) -> String {
    format!("/S /C \"{command} 2>&1\"")
}

/// `cmd` running `command` as typed, with no console window; see
/// [`windows_shell_command_line`].
#[cfg(target_os = "windows")]
pub(in crate::app) fn windows_shell_command(command: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = background_command("cmd");
    c.raw_arg(windows_shell_command_line(command));
    c
}

/// The shell a terminal command runs in, in `work_dir`, its output piped
/// and its input closed.
///
/// On Windows that is `cmd` with the command line passed raw (see
/// [`windows_shell_command_line`]). Elsewhere it is `sh -c` in a new process
/// group, so stopping the command kills whatever it started as well. Both
/// fold the tool's errors into its output, which is the only stream the panel
/// and the full log read.
pub(in crate::app) fn terminal_shell_command(command: &str, work_dir: &Path) -> std::process::Command {
    #[cfg(target_os = "windows")]
    let mut cmd = windows_shell_command(command);
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        #[cfg(unix)]
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new("sh");
        c.args(["-c", &unix_shell_script(command)]);
        #[cfg(unix)]
        c.process_group(0);
        c
    };
    cmd.current_dir(work_dir)
        .stdout(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null());
    cmd
}

/// The `sh -c` script a terminal command runs as elsewhere than Windows. The
/// leading `exec 2>&1` sends the shell's stderr into its piped stdout for
/// every command that follows, so a `a && b` line has both halves' errors
/// shown, which a trailing `2>&1` would only do for `b`.
#[cfg(not(target_os = "windows"))]
fn unix_shell_script(command: &str) -> String {
    format!("exec 2>&1; {command}")
}

/// What the worker running one terminal command takes from the UI thread:
/// the run's id, its full-log file, and the process slot Stop reaches it by.
pub(in crate::app) struct TerminalRun {
    pub(in crate::app) run_id: u64,
    pub(in crate::app) log_file: Option<std::fs::File>,
    pub(in crate::app) process: TerminalProcess,
}

/// Where a running command's output goes: the full log, and the terminal
/// panel as lines stamped with the run's id, so a line arriving after its run
/// was stopped is not shown under the next one.
pub(in crate::app) struct TerminalSink<'a> {
    run_id: u64,
    tx: &'a Sender<WorkerMessage>,
    ctx: &'a egui::Context,
    log_file: Option<std::fs::File>,
    log_error_reported: bool,
}

impl<'a> TerminalSink<'a> {
    pub(in crate::app) fn new(
        run_id: u64,
        tx: &'a Sender<WorkerMessage>,
        ctx: &'a egui::Context,
        log_file: Option<std::fs::File>,
    ) -> Self {
        Self { run_id, tx, ctx, log_file, log_error_reported: false }
    }

    pub(in crate::app) fn line(&mut self, line: String) {
        write_terminal_log_line(&mut self.log_file, self.tx, &line, &mut self.log_error_reported);
        let _ = self.tx.send(WorkerMessage::TerminalRunLine { run_id: self.run_id, line });
        self.ctx.request_repaint();
    }
}

/// Runs `command` to the end on the calling (worker) thread, streaming its
/// output to `sink` and keeping the child in `process` for Stop to reach.
/// Prints `[exit N]` unless the run was stopped. Returns the exit status, or
/// `None` when Stop reaped the process first.
pub(in crate::app) fn run_terminal_child(
    command: &str,
    work_dir: &Path,
    sink: &mut TerminalSink<'_>,
    process: &TerminalProcess,
) -> Result<Option<std::process::ExitStatus>, String> {
    let mut child = terminal_shell_command(command, work_dir).spawn().map_err(|error| {
        let message = format!("[error] {error}");
        sink.line(message.clone());
        message
    })?;
    let stdout = child.stdout.take();
    match process.child.lock() {
        Ok(mut slot) => *slot = Some(child),
        Err(_) => {
            // With no slot Stop could not reach the process, so it is not
            // left running unseen.
            let _ = child.kill();
            let _ = child.wait();
            let message = "[error] terminal process lock was poisoned".to_owned();
            sink.line(message.clone());
            return Err(message);
        }
    }
    let mut read_error = None;
    if let Some(stdout) = stdout
        && let Err(error) = stream_terminal_output(stdout, sink)
    {
        let message = format!("Could not read tool output: {error}");
        sink.line(format!("[error] {message}"));
        read_error = Some(message);
    }
    let exit = wait_for_terminal_child(&process.child).inspect_err(|error| {
        sink.line(format!("[error] {error}"));
    })?;
    if let Some(code) = exit.and_then(|status| status.code())
        && !process.stop_requested.load(Ordering::SeqCst)
    {
        sink.line(format!("[exit {code}]"));
    }
    match read_error {
        Some(error) => Err(error),
        None => Ok(exit),
    }
}

/// Waits for the child in `slot` to exit without holding the lock while it
/// runs, so Stop can still take the lock and kill a process whose output
/// ended before it did. `None` when the slot is empty: Stop reaped it.
fn wait_for_terminal_child(
    slot: &Mutex<Option<std::process::Child>>,
) -> Result<Option<std::process::ExitStatus>, String> {
    loop {
        {
            let mut slot = slot
                .lock()
                .map_err(|_| "terminal process lock was poisoned".to_owned())?;
            let Some(child) = slot.as_mut() else {
                return Ok(None);
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    *slot = None;
                    return Ok(Some(status));
                }
                Ok(None) => {}
                Err(error) => {
                    *slot = None;
                    return Err(format!("Could not wait for tool: {error}"));
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Runs a bitmap reimport's tool command as a terminal run: the same shell,
/// output and Stop as a typed command. `Ok` only when the tool succeeded.
pub(in crate::app) fn run_terminal_command_for_reimport(
    command: &str,
    work_dir: &Path,
    tx: &Sender<WorkerMessage>,
    ctx: &egui::Context,
    run: TerminalRun,
) -> Result<(), String> {
    let mut sink = TerminalSink::new(run.run_id, tx, ctx, run.log_file);
    let exit = run_terminal_child(command, work_dir, &mut sink, &run.process)?;
    if run.process.stop_requested.load(Ordering::SeqCst) {
        return Err("the tool was stopped".to_owned());
    }
    match exit {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(status
            .code()
            .map(|code| format!("tool exited with code {code}"))
            .unwrap_or_else(|| "tool exited without a status code".to_owned())),
        None => Err("the tool was stopped".to_owned()),
    }
}

pub(in crate::app) fn stream_terminal_output<R: std::io::Read>(
    mut reader: R,
    sink: &mut TerminalSink<'_>,
) -> std::io::Result<()> {
    let mut buffer = [0_u8; 4096];
    let mut line = Vec::new();
    let mut pending_cr = false;

    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        for &byte in &buffer[..read] {
            if pending_cr {
                if byte == b'\n' {
                    emit_terminal_output_line(&line, sink);
                    line.clear();
                    pending_cr = false;
                    continue;
                }
                emit_terminal_output_line(&line, sink);
                line.clear();
                pending_cr = false;
            }
            match byte {
                b'\r' => pending_cr = true,
                b'\n' => {
                    emit_terminal_output_line(&line, sink);
                    line.clear();
                }
                _ => line.push(byte),
            }
        }
    }
    if pending_cr {
        emit_terminal_output_line(&line, sink);
        line.clear();
    }
    if !line.is_empty() {
        emit_terminal_output_line(&line, sink);
    }
    Ok(())
}

fn emit_terminal_output_line(line: &[u8], sink: &mut TerminalSink<'_>) {
    sink.line(String::from_utf8_lossy(line).into_owned());
}

pub(in crate::app) fn trim_terminal_lines(lines: &mut Vec<TerminalLineEntry>) {
    if lines.len() > TERMINAL_VISIBLE_LINE_LIMIT {
        let remove = lines.len() - TERMINAL_VISIBLE_LINE_TRIM_TARGET;
        lines.drain(..remove);
    }
}

/// How many full logs are kept: each new run's log removes the oldest past
/// this many, so the data folder does not grow with every command.
const TERMINAL_LOGS_KEPT: usize = 50;

pub(in crate::app) fn create_terminal_log_file(
    run_id: u64,
    command: &str,
) -> Result<(PathBuf, std::fs::File), String> {
    use std::io::Write as _;

    let dir = terminal_logs_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    // One slot is left for the log about to be written.
    prune_terminal_logs(&dir, TERMINAL_LOGS_KEPT - 1);
    let path = dir.join(format!(
        "terminal-run-{}-{run_id}.log",
        terminal_log_timestamp()
    ));
    let mut file = std::fs::File::create(&path)
        .map_err(|error| format!("could not create {}: {error}", path.display()))?;
    writeln!(file, "> {command}")
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok((path, file))
}

/// Deletes all but the newest `keep` `terminal-run-*.log` files in `dir`.
/// Their names start with a fixed-width timestamp, so name order is age
/// order. A log that cannot be listed or removed is left; the next run tries
/// again.
fn prune_terminal_logs(dir: &Path, keep: usize) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("terminal-run-") && name.ends_with(".log"))
        })
        .collect();
    if logs.len() <= keep {
        return;
    }
    logs.sort();
    let excess = logs.len() - keep;
    for path in &logs[..excess] {
        let _ = std::fs::remove_file(path);
    }
}

pub(in crate::app) fn write_terminal_log_line(
    log_file: &mut Option<std::fs::File>,
    tx: &Sender<WorkerMessage>,
    line: &str,
    log_error_reported: &mut bool,
) {
    use std::io::Write as _;

    let Some(file) = log_file.as_mut() else {
        return;
    };
    if let Err(error) = writeln!(file, "{line}") {
        *log_file = None;
        if !*log_error_reported {
            *log_error_reported = true;
            let _ = tx.send(WorkerMessage::TerminalLogError(format!(
                "Terminal full log disabled: {error}"
            )));
        }
    }
}

pub(in crate::app) fn append_terminal_log_path(path: &Path, line: &str) -> Result<(), String> {
    use std::io::Write as _;

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(|error| format!("Could not open terminal log {}: {error}", path.display()))?;
    writeln!(file, "{line}")
        .map_err(|error| format!("Could not write terminal log {}: {error}", path.display()))
}

pub(in crate::app) fn terminal_log_timestamp() -> String {
    let seconds = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_secs(),
        Err(_) => 0,
    };
    let days = (seconds / 86_400) as i64;
    let day_seconds = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

fn civil_from_days(days_since_unix_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

/// Opens a full log in the platform's default app. It goes through the file
/// manager's own opener with no shell between: `cmd /C start` read `&`, `^`
/// or `%NAME%` in a data-folder path as cmd syntax, since std quotes a `cmd`
/// argument only when it holds a space.
pub(in crate::app) fn open_terminal_log(path: &Path) -> Result<(), String> {
    crate::app::shell::worker::spawn_detached(&mut crate::app::browser::actions::folder_opener(path))
        .map(|_| ())
        .map_err(|error| format!("Could not open terminal log {}: {error}", path.display()))
}

/// Why a terminal command cannot start in `model`'s focused kit, given
/// whether a command is running and whether the kit has a folder to run in.
/// The one rule the terminal refuses by and the Tool Commands window
/// disables Run by.
pub(in crate::app) fn terminal_run_refusal(model: &Model, running: bool, has_work_dir: bool) -> Option<&'static str> {
    if model.editing_kit_is_read_only(model.active) {
        Some(super::tools::READ_ONLY_KIT_MESSAGE)
    } else if running {
        Some("A command is already running")
    } else if !has_work_dir {
        Some("Run requires a loaded editing-kit folder")
    } else {
        None
    }
}

impl Baboon {
    pub(in crate::app) fn begin_terminal_command(&mut self, ctx: &egui::Context) {
        let command = self.terminal().input.trim().to_owned();
        if command.is_empty() {
            return;
        }
        self.submit_terminal_command(&command, ctx);
    }

    pub(in crate::app) fn submit_terminal_command(&mut self, command: &str, ctx: &egui::Context) {
        // A command that cannot start leaves the typed line and the history
        // as they were, so the user can fix what stopped it and press Enter.
        if let Err(reason) = self.terminal_command_blocker() {
            self.model.warning(reason);
            return;
        }
        let terminal = self.terminal_mut();
        if terminal.history.last().map(String::as_str) != Some(command) {
            terminal.history.push(command.to_owned());
        }
        terminal.history_cursor = None;
        terminal.input.clear();
        terminal.refocus_input = true;
        self.spawn_terminal_command(command, ctx);
    }

    /// Why a terminal command cannot start in the focused kit right now:
    /// the kit is read-only, a command is already running, or there is no
    /// kit folder to run it in. `Ok` with the folder when it can.
    /// [`Self::spawn_terminal_command`] refuses on exactly these, and the
    /// Tool Commands window disables Run on them.
    pub(in crate::app) fn terminal_command_blocker(&self) -> Result<PathBuf, String> {
        let terminal = self.terminal();
        let work_dir = terminal.work_dir.as_ref();
        if let Some(reason) = terminal_run_refusal(&self.model, terminal.running, work_dir.is_some()) {
            return Err(reason.to_owned());
        }
        work_dir
            .cloned()
            .ok_or_else(|| "Run requires a loaded editing-kit folder".to_owned())
    }

    /// Run `command` in the editing-kit root, streaming output to the terminal
    /// panel. Shared by the terminal input and the geometry Import button.
    /// Starts the configured command without blocking frame rendering.
    /// Output and completion return through ordered worker messages for the active run id.
    pub(in crate::app) fn spawn_terminal_command(&mut self, command: &str, ctx: &egui::Context) {
        let work_dir = match self.terminal_command_blocker() {
            Ok(work_dir) => work_dir,
            Err(reason) => {
                self.model.warning(reason);
                return;
            }
        };
        // Rewritten before it is echoed, so the terminal shows what really ran.
        let command = with_tool_folder_options(command, &self.model.active_kit_tool_folder_options());
        let run = self.begin_terminal_run(&command);
        let run_id = run.run_id;
        let tx = self.tx.clone();
        // The run settles with `TerminalDone` however it ends, a panic
        // included, so the terminal never stays "running".
        let (worker_tx, worker_ctx) = (tx.clone(), ctx.clone());
        spawn_worker(&tx, ctx, move || {
            let mut sink = TerminalSink::new(run_id, &worker_tx, &worker_ctx, run.log_file);
            let _ = run_terminal_child(&command, &work_dir, &mut sink, &run.process);
            WorkerMessage::TerminalDone { run_id }
        }, move |_| WorkerMessage::TerminalDone { run_id });
    }

    /// Marks the terminal as running `command` (already rewritten with the
    /// kit's folder options): opens the panel, echoes the line, takes a run
    /// id, opens the full log and makes the process slot Stop reaches it by.
    /// Every terminal run starts here, typed or a bitmap reimport.
    pub(in crate::app) fn begin_terminal_run(&mut self, command: &str) -> TerminalRun {
        let run_id = self.kit_tools.next_terminal_run_id;
        self.kit_tools.next_terminal_run_id = run_id.wrapping_add(1).max(1);
        let log = create_terminal_log_file(run_id, command);
        let terminal = self.terminal_mut();
        terminal.open = true;
        terminal.push_line(format!("> {command}"));
        terminal.refocus_input = true;
        terminal.running = true;
        terminal.running_id = Some(run_id);
        terminal.running_command = Some(command.to_owned());
        let log_file = match log {
            Ok((path, file)) => {
                terminal.last_log_path = Some(path);
                Some(file)
            }
            Err(error) => {
                terminal.last_log_path = None;
                self.model.error(format!("Terminal full log unavailable: {error}"));
                None
            }
        };
        let child: Arc<Mutex<Option<std::process::Child>>> = Arc::new(Mutex::new(None));
        let stop_requested = Arc::new(AtomicBool::new(false));
        self.terminal_mut().process = Some(TerminalProcess {
            child: Arc::clone(&child),
            stop_requested: Arc::clone(&stop_requested),
        });
        TerminalRun { run_id, log_file, process: TerminalProcess { child, stop_requested } }
    }

    /// Stop the focused kit's running command; another kit's run goes on.
    pub(in crate::app) fn stop_terminal_command(&mut self) {
        let terminal = self.terminal();
        if !terminal.running {
            self.model.warning("No terminal command is running");
            return;
        }
        let Some(process) = terminal.process.as_ref() else {
            self.model.warning("No tracked terminal process to stop");
            return;
        };

        process.stop_requested.store(true, Ordering::SeqCst);
        let command = terminal
            .running_command
            .clone()
            .unwrap_or_else(|| "command".to_owned());
        let stopped = stop_terminal_process(process);
        match stopped {
            Ok(TerminalStopResult::Stopped) => {
                let line = format!("[stopped] {command} stopped by user");
                let mut log_status = None;
                if let Some(path) = self.terminal().last_log_path.as_ref()
                    && let Err(error) = append_terminal_log_path(path, &line)
                {
                    log_status = Some(error);
                }
                self.terminal_mut().push_line(line);
                self.finish_stopped_terminal_command();
                self.model.set_status(log_status.map_or(Status::info("Terminal command stopped"), Status::error));
            }
            Ok(TerminalStopResult::AlreadyExited) => {
                self.finish_stopped_terminal_command();
                self.model.warning("Terminal command had already exited");
            }
            Err(error) => {
                let line = format!("[error] could not stop terminal command: {error}");
                let mut log_status = None;
                if let Some(path) = self.terminal().last_log_path.as_ref()
                    && let Err(log_error) = append_terminal_log_path(path, &line)
                {
                    log_status = Some(log_error);
                }
                self.terminal_mut().push_line(line);
                self.model.error(log_status
                    .unwrap_or_else(|| format!("Could not stop terminal command: {error}")));
            }
        }
    }

    pub(in crate::app) fn finish_stopped_terminal_command(&mut self) {
        self.terminal_mut().finish_run();
    }

    /// Record the current terminal-open state against the loaded game so it
    /// is restored next time that editing kit is opened.
    pub(in crate::app) fn remember_terminal_open_for_game(&mut self) {
        let Some(game) = self.model.source().and_then(|s| s.game) else {
            return;
        };
        if self.terminal().open {
            self.model.prefs.terminal_open_games.insert(game);
        } else {
            self.model.prefs.terminal_open_games.remove(&game);
        }
    }
}

/// This kit's terminal: whether its panel is open, the folder its commands
/// run in, and its own output, input, history and running command. Each kit
/// has one, so a command started in one kit streams into that kit's panel
/// only, Stop and Clear act on the kit they are pressed in, and another kit
/// can run a command of its own meanwhile.
#[derive(Default)]
pub(in crate::app) struct KitTerminal {
    pub(in crate::app) open: bool,
    /// Working directory for terminal commands (game kit root, parent of tags/).
    pub(in crate::app) work_dir: Option<PathBuf>,
    pub(in crate::app) input: String,
    pub(in crate::app) lines: Vec<TerminalLineEntry>,
    pub(in crate::app) history: Vec<String>,
    pub(in crate::app) history_cursor: Option<usize>,
    pub(in crate::app) refocus_input: bool,
    pub(in crate::app) running: bool,
    /// The running command's id, unique across kits (see
    /// `KitsFeature::next_terminal_run_id`).
    pub(in crate::app) running_id: Option<u64>,
    pub(in crate::app) running_command: Option<String>,
    pub(in crate::app) last_log_path: Option<PathBuf>,
    pub(in crate::app) process: Option<TerminalProcess>,
    pub(in crate::app) scroll_to_bottom: bool,
}

impl KitTerminal {
    /// Add lines to the output, trimmed to its limit, scrolled to the end.
    pub(in crate::app) fn push_lines(&mut self, lines: impl IntoIterator<Item = String>) {
        self.lines.extend(lines.into_iter().map(TerminalLineEntry::new));
        trim_terminal_lines(&mut self.lines);
        self.scroll_to_bottom = true;
    }

    /// Add one line to the output ([`Self::push_lines`]).
    pub(in crate::app) fn push_line(&mut self, line: String) {
        self.push_lines([line]);
    }

    /// The terminal is idle again after a run ended, was stopped, or a
    /// bitmap reimport finished.
    pub(in crate::app) fn finish_run(&mut self) {
        self.running = false;
        self.running_id = None;
        self.running_command = None;
        self.process = None;
        self.scroll_to_bottom = true;
        self.refocus_input = true;
    }

    /// Step the input through the command history: `delta` back (-1) or
    /// forward (1), past the newest back to an empty line.
    pub(in crate::app) fn recall_history(&mut self, delta: i32) {
        let len = self.history.len();
        if len == 0 {
            return;
        }

        let next = match self.history_cursor {
            Some(index) => index as i32 + delta,
            None if delta < 0 => len as i32 - 1,
            None => return,
        };

        if next < 0 {
            self.history_cursor = Some(0);
            self.input = self.history[0].clone();
        } else if next >= len as i32 {
            self.history_cursor = None;
            self.input.clear();
        } else {
            let next = next as usize;
            self.history_cursor = Some(next);
            self.input = self.history[next].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a tool's argv is after cmd runs `line`: `/S /C` drops the first
    /// and last quote, then the C runtime splits the rest (`\"` is a literal
    /// quote, `"` toggles quoting, backslashes elsewhere are literal).
    fn tool_argv(line: &str) -> Vec<String> {
        let body = line.strip_prefix("/S /C ").unwrap();
        let body = body.strip_prefix('"').unwrap();
        let body = &body[..body.rfind('"').unwrap()];
        let body = body.strip_suffix(" 2>&1").unwrap();
        let (mut args, mut current, mut quoted) = (Vec::new(), String::new(), false);
        let mut chars = body.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&'"') => current.push(chars.next().unwrap()),
                '"' => quoted = !quoted,
                ' ' if !quoted => {
                    if !current.is_empty() {
                        args.push(std::mem::take(&mut current));
                    }
                }
                _ => current.push(c),
            }
        }
        if !current.is_empty() {
            args.push(current);
        }
        args
    }

    #[test]
    fn quoted_folders_with_spaces_reach_the_tool_whole() {
        let command = r#"tool -tags_dir "D:\Chelan_1\tags resolved" -data_dir "D:\Chelan_1\data vanilla" bitmaps "characters\x""#;
        assert_eq!(
            tool_argv(&windows_shell_command_line(command)),
            [
                "tool",
                "-tags_dir",
                r"D:\Chelan_1\tags resolved",
                "-data_dir",
                r"D:\Chelan_1\data vanilla",
                "bitmaps",
                r"characters\x",
            ]
        );
        // The line `Command::arg` built, quoting the argument and escaping the
        // command's quotes, is what split the folders in the reported failure.
        let escaped = format!("/S /C \"{} 2>&1\"", command.replace('"', "\\\""));
        let argv = tool_argv(&escaped);
        assert_eq!(argv[3], "resolved\"");
        assert_eq!(argv[6], "vanilla\"");
    }

    /// What a terminal command is launched as: program, arguments and folder.
    #[test]
    fn a_terminal_command_runs_in_the_platform_shell_in_its_folder() {
        let folder = std::env::temp_dir();
        let command = terminal_shell_command(r#"tool -tags_dir "D:\a b" x"#, &folder);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(command.get_current_dir(), Some(folder.as_path()));
        #[cfg(windows)]
        {
            assert_eq!(command.get_program(), "cmd");
            assert_eq!(args, [r#"/S /C "tool -tags_dir "D:\a b" x 2>&1""#]);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(command.get_program(), "sh");
            assert_eq!(args, ["-c", r#"exec 2>&1; tool -tags_dir "D:\a b" x"#]);
        }
    }

    /// A tool's errors reach the panel and the full log, which read only its
    /// stdout: the shell folds stderr in, for every command on the line.
    #[cfg(not(windows))]
    #[test]
    fn a_terminal_command_s_errors_arrive_with_its_output() {
        let command = "echo first 1>&2 && echo second 1>&2";
        let output = terminal_shell_command(command, &std::env::temp_dir())
            .output()
            .expect("run the command");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("first"), "stdout was {text:?}");
        assert!(text.contains("second"), "stdout was {text:?}");
    }

    /// Waiting for the command does not hold its process slot: Stop can
    /// still reach and kill a process whose output ended before it did, and
    /// says it stopped it rather than that it had already exited.
    #[test]
    fn stop_reaches_a_command_the_worker_is_waiting_on() {
        #[cfg(windows)]
        let command = "ping -n 30 127.0.0.1";
        #[cfg(not(windows))]
        let command = "sleep 30";
        let child = terminal_shell_command(command, &std::env::temp_dir())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("start the command");
        let process = TerminalProcess {
            child: Arc::new(Mutex::new(Some(child))),
            stop_requested: Arc::new(AtomicBool::new(false)),
        };
        let slot = Arc::clone(&process.child);
        let waiter = std::thread::Builder::new()
            .spawn(move || wait_for_terminal_child(&slot))
            .expect("start the waiter");
        // Give the waiter time to be inside its wait.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(matches!(
            stop_terminal_process(&process),
            Ok(TerminalStopResult::Stopped)
        ));
        assert!(waiter.join().expect("the waiter returns").is_ok());
    }

    /// A line from a run that is no longer the running one (it was stopped,
    /// and perhaps another started) is not shown; the running one's is.
    #[test]
    fn a_stopped_run_s_late_output_is_not_shown_under_the_next_run() {
        let mut app = crate::app::loose_fixture::app();
        app.terminal_mut().running = true;
        app.terminal_mut().running_id = Some(2);
        app.handle_terminal_run_line(1, "stale".to_owned());
        app.handle_terminal_run_line(2, "current".to_owned());
        let shown: Vec<&str> = app.terminal_mut().lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(shown, ["current"]);
    }

    /// Each kit has its own terminal: a command running in kit A streams into
    /// A's output after B is focused, B's stays empty and B can run its own,
    /// and the run's end frees A's terminal, not B's. They shared one, so A's
    /// output appeared in B's panel and B could run nothing until A ended.
    #[test]
    fn a_kits_command_streams_into_its_own_terminal_only() {
        let mut app = Baboon::for_test();
        let a = app.model.active_kit_id();
        app.terminal_mut().running = true;
        app.terminal_mut().running_id = Some(7);
        let b = app.add_kit();
        app.focus_kit(app.model.kit_index(b).expect("kit B"));
        assert!(!app.terminal().running, "B's terminal is free");
        app.handle_terminal_run_line(7, "from A".to_owned());
        let lines = |app: &Baboon, kit: KitId| -> Vec<String> {
            app.views[kit].terminal.lines.iter().map(|line| line.text.clone()).collect()
        };
        assert_eq!(lines(&app, a), ["from A"]);
        assert!(lines(&app, b).is_empty());
        app.terminal_mut().running_id = Some(8);
        app.terminal_mut().running = true;
        app.handle_terminal_done(7);
        assert!(!app.views[a].terminal.running);
        assert_eq!(app.views[b].terminal.running_id, Some(8), "B's run goes on");
        // A finished run's end again is stale: B's run is untouched.
        app.handle_terminal_done(7);
        assert_eq!(app.views[b].terminal.running_id, Some(8), "a finished run is stale");
        assert!(app.views[b].terminal.running, "a finished run is stale");
    }

    /// A command that cannot start (here: no kit folder to run in) leaves
    /// the typed line and the history alone, so it can be fixed and rerun.
    #[test]
    fn a_refused_terminal_command_keeps_the_typed_line_and_history() {
        let mut app = crate::app::loose_fixture::app();
        let active = app.model.kits[app.model.active].id;
        app.views[active].terminal.work_dir = None;
        app.terminal_mut().input = "tool help".to_owned();
        app.begin_terminal_command(&crate::app::loose_fixture::ctx());
        assert_eq!(app.terminal_mut().input, "tool help");
        assert!(app.terminal_mut().history.is_empty());
        assert!(!app.terminal_mut().running);
        assert_eq!(app.model.status, "Run requires a loaded editing-kit folder");
    }

    /// Full logs are capped: the oldest past the limit go, newer ones and
    /// files that are not terminal logs stay.
    #[test]
    fn only_the_newest_terminal_logs_are_kept() {
        let dir = std::env::temp_dir().join(format!(
            "baboon-terminal-prune-{}-{}",
            std::process::id(),
            terminal_log_timestamp()
        ));
        std::fs::create_dir_all(&dir).expect("make the folder");
        let names = [
            "terminal-run-20260101-000000-1.log",
            "terminal-run-20260102-000000-2.log",
            "terminal-run-20260103-000000-3.log",
            "terminal-run-20260104-000000-4.log",
            "notes.txt",
        ];
        for name in names {
            std::fs::write(dir.join(name), "x").expect("write a file");
        }
        prune_terminal_logs(&dir, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .expect("list the folder")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            left,
            [
                "notes.txt",
                "terminal-run-20260103-000000-3.log",
                "terminal-run-20260104-000000-4.log",
            ]
        );
    }

    /// Stop kills a running command (and on Windows its process tree) and
    /// says so; the process is gone within seconds, and a second stop finds
    /// nothing left to stop.
    #[test]
    fn stopping_a_terminal_command_ends_it() {
        #[cfg(windows)]
        let command = "ping -n 30 127.0.0.1";
        #[cfg(not(windows))]
        let command = "sleep 30";
        let child = terminal_shell_command(command, &std::env::temp_dir())
            .spawn()
            .expect("start the command");
        let process = TerminalProcess {
            child: Arc::new(Mutex::new(Some(child))),
            stop_requested: Arc::new(AtomicBool::new(false)),
        };
        // Still running before the stop: the stop is what ends it.
        assert!(
            process
                .child
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            stop_terminal_process(&process),
            Ok(TerminalStopResult::Stopped)
        ));
        let started = std::time::Instant::now();
        loop {
            let exited = process
                .child
                .lock()
                .unwrap()
                .as_mut()
                .map(|child| child.try_wait().unwrap().is_some())
                .unwrap_or(true);
            if exited {
                break;
            }
            // A liveness bound, not a timing budget: a killed process is
            // gone in milliseconds, and a minute only catches one Stop
            // never ended, however loaded the machine running the suite.
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "the command was still running a minute after Stop"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(matches!(
            stop_terminal_process(&process),
            Ok(TerminalStopResult::AlreadyExited)
        ));
    }

    const ARGV_CHILD: &str = "BABOON_ARGV_ECHO_CHILD";

    /// The real thing behind `tool_argv`: `cmd` runs a command line naming
    /// this test binary, which reports the argv its C runtime split out.
    /// Quoted folders with spaces must arrive whole; the line `Command::arg`
    /// would have built must not.
    #[cfg(windows)]
    #[test]
    fn cmd_hands_a_program_its_quoted_arguments_whole() {
        let exe = std::env::current_exe().expect("test binary");
        // libtest reads every positional argument as a filter; with `--exact`
        // none of these match a test, so only the echo runs.
        // The echo's name as libtest filters it, from this module's own path: a
        // name written out by hand went stale when the module moved, and then
        // the child ran no test and echoed nothing.
        let module = module_path!().split_once("::").map_or(module_path!(), |(_, rest)| rest);
        let command = format!(
            r#""{}" {module}::argv_echo_child --exact --nocapture --test-threads=1 tags_dir "D:\Chelan 1\tags resolved" bitmaps "characters\x""#,
            exe.display()
        );
        let echoed = |mut command: std::process::Command| -> Option<Vec<String>> {
            let output = command.env(ARGV_CHILD, "1").output().expect("run cmd");
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            let json = text.lines().find_map(|line| line.split_once("ARGV ").map(|(_, json)| json.to_owned()))?;
            let argv: Vec<String> = serde_json::from_str(json.trim()).ok()?;
            Some(argv[argv.len().saturating_sub(4)..].to_vec())
        };
        let expected = vec![
            "tags_dir".to_owned(),
            r"D:\Chelan 1\tags resolved".to_owned(),
            "bitmaps".to_owned(),
            r"characters\x".to_owned(),
        ];
        assert_eq!(echoed(windows_shell_command(&command)), Some(expected.clone()));

        let mut escaped = background_command("cmd");
        escaped.args(["/S", "/C", &format!("{command} 2>&1")]);
        assert_ne!(echoed(escaped), Some(expected), "escaped quotes split the folders");
    }

    /// The echoing half: a no-op in a normal run.
    #[test]
    fn argv_echo_child() {
        if std::env::var_os(ARGV_CHILD).is_none() {
            return;
        }
        let argv: Vec<String> = std::env::args().collect();
        println!("ARGV {}", serde_json::to_string(&argv).unwrap());
    }

    fn collect_terminal_output(input: &[u8]) -> Vec<(&'static str, String)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = egui::Context::default();
        let mut sink = TerminalSink::new(1, &tx, &ctx, None);
        let result = stream_terminal_output(std::io::Cursor::new(input), &mut sink);
        assert!(result.is_ok());
        drop(sink);
        drop(tx);

        rx.try_iter()
            .filter_map(|message| match message {
                WorkerMessage::TerminalRunLine { line, .. } => Some(("line", line)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn terminal_output_appends_carriage_return_progress() {
        let output = collect_terminal_output(
            b"building bsp3d children... 10%\rbuilding bsp3d children... 70%\rbuilding bsp3d children... 100%\nnext\n",
        );

        assert_eq!(
            output,
            vec![
                ("line", "building bsp3d children... 10%".to_owned()),
                ("line", "building bsp3d children... 70%".to_owned()),
                ("line", "building bsp3d children... 100%".to_owned()),
                ("line", "next".to_owned()),
            ]
        );
    }

    #[test]
    fn terminal_output_treats_crlf_as_newline() {
        let output = collect_terminal_output(b"done\r\nnext");

        assert_eq!(
            output,
            vec![("line", "done".to_owned()), ("line", "next".to_owned()),]
        );
    }

    #[test]
    fn terminal_output_full_log_keeps_carriage_return_progress() {
        let path = std::env::temp_dir().join(format!(
            "baboon-terminal-test-{}.log",
            terminal_log_timestamp()
        ));
        let file = std::fs::File::create(&path);
        assert!(file.is_ok());

        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = egui::Context::default();
        let mut sink = TerminalSink::new(1, &tx, &ctx, file.ok());
        let result = stream_terminal_output(
            std::io::Cursor::new(b"building... 10%\rbuilding... 60%\rbuilding... 100%\n"),
            &mut sink,
        );
        assert!(result.is_ok());
        drop(sink);
        drop(tx);

        let output: Vec<_> = rx
            .try_iter()
            .filter_map(|message| match message {
                WorkerMessage::TerminalRunLine { line, .. } => Some(("line", line)),
                _ => None,
            })
            .collect();
        assert_eq!(
            output,
            vec![
                ("line", "building... 10%".to_owned()),
                ("line", "building... 60%".to_owned()),
                ("line", "building... 100%".to_owned()),
            ]
        );

        let text = std::fs::read_to_string(&path);
        assert!(text.is_ok());
        if let Ok(text) = text {
            assert!(text.contains("building... 10%\n"));
            assert!(text.contains("building... 60%\n"));
            assert!(text.contains("building... 100%\n"));
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn terminal_output_handles_heavy_carriage_return_progress() {
        let mut input = Vec::new();
        for index in 0..25_000 {
            input.extend_from_slice(format!("building bsp3d children... {index}%\r").as_bytes());
        }
        input.extend_from_slice(b"done\n");

        let output = collect_terminal_output(&input);

        assert_eq!(output.len(), 25_001);
        assert_eq!(
            output.first(),
            Some(&("line", "building bsp3d children... 0%".to_owned()))
        );
        assert_eq!(output.last(), Some(&("line", "done".to_owned())));
    }

    #[test]
    fn terminal_line_severity_classifies_tool_markers() {
        assert!(matches!(
            TerminalLineEntry::new("-ERROR- bad connection".to_owned()).severity,
            TerminalLineSeverity::Error
        ));
        assert!(matches!(
            TerminalLineEntry::new("WARNING overlapping surfaces".to_owned()).severity,
            TerminalLineSeverity::Warning
        ));
        assert!(matches!(
            TerminalLineEntry::new("[exit 0]".to_owned()).severity,
            TerminalLineSeverity::Success
        ));
        assert!(matches!(
            TerminalLineEntry::new("[exit 2]".to_owned()).severity,
            TerminalLineSeverity::Error
        ));
        assert!(matches!(
            TerminalLineEntry::new("=== summary".to_owned()).severity,
            TerminalLineSeverity::Summary
        ));
    }

    #[test]
    fn terminal_visible_lines_are_trimmed_to_limit() {
        let mut lines = Vec::new();
        for index in 0..(TERMINAL_VISIBLE_LINE_LIMIT + 10) {
            lines.push(TerminalLineEntry::new(format!("line {index}")));
        }

        trim_terminal_lines(&mut lines);

        assert_eq!(lines.len(), TERMINAL_VISIBLE_LINE_TRIM_TARGET);
        assert_eq!(
            lines.first().map(|line| line.text.as_str()),
            Some("line 2010")
        );
    }
}
