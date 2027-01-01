//! `quiet.exe`: starts `quiet_md.exe --cli` beside it, which inherits this
//! console's input and output, and passes its exit code on. packaging copies
//! this as quiet.exe (scripts/package-windows.ps1).

use std::io::{self, IsTerminal, Write};
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let Some(app) = std::env::current_exe().ok().and_then(|me| Some(me.parent()?.join(if cfg!(windows) { "quiet_md.exe" } else { "quiet_md" }))) else { return ExitCode::from(1) };
    let mut cmd = Command::new(&app);
    cmd.arg("--cli").args(std::env::args_os().skip(1));
    match run(&mut cmd, io::stdout().is_terminal(), io::stderr().is_terminal(), io::stdout(), io::stderr()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => { eprintln!("quiet: {}: {e}", app.display()); ExitCode::from(1) }
    }
}

// The GUI child cannot write directly to a Windows console. Relay only
// console streams, leaving redirected handles (including MCP pipes) alone.
fn run(cmd: &mut Command, out: bool, err: bool, mut stdout: impl Write, mut stderr: impl Write + Send) -> io::Result<u8> {
    if out { cmd.stdout(Stdio::piped()); }
    if err { cmd.stderr(Stdio::piped()); }
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    tie(&child);
    let copied = std::thread::scope(|scope| {
        let errors = child.stderr.take().map(|mut pipe| scope.spawn(move || io::copy(&mut pipe, &mut stderr)));
        let output = child.stdout.take().map(|mut pipe| io::copy(&mut pipe, &mut stdout)).transpose();
        if let Some(thread) = errors { thread.join().map_err(|_| io::Error::other("stderr relay failed"))??; }
        output?;
        stdout.flush()
    });
    let status = child.wait()?;
    copied?;
    Ok(status.code().unwrap_or(1) as u8)
}

#[test]
fn console_output_and_errors_reach_the_caller_with_exit_code() {
    #[cfg(windows)]
    let cmd = &mut Command::new("cmd");
    #[cfg(windows)]
    cmd.args(["/d", "/c", "echo version & echo error 1>&2 & exit /b 7"]);
    #[cfg(not(windows))]
    let cmd = &mut Command::new("sh");
    #[cfg(not(windows))]
    cmd.args(["-c", "echo version; echo error >&2; exit 7"]);
    let (mut out, mut err) = (vec![], vec![]);
    assert_eq!(run(cmd, true, true, &mut out, &mut err).unwrap(), 7);
    assert_eq!(String::from_utf8(out).unwrap().trim(), "version");
    assert_eq!(String::from_utf8(err).unwrap().trim(), "error");
}

/// A GUI program isn't on the console, so Ctrl+C or closing the window ends only
/// this one: a job that kills what it holds when its last handle closes (this
/// process's, at exit) takes the app's copy along.
#[cfg(windows)]
fn tie(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() { return }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
        // `job` stays open until this process exits.
    }
}
