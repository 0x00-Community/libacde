use crate::host::binding::{Error, ErrorKind};

#[cfg(unix)]
fn unknown_signal(signal: &str) -> Error {
    Error::new(ErrorKind::Type, format!("kill: unknown signal {signal:?}"))
}

#[cfg(windows)]
pub(super) fn kill_process(raw: f64, signal: &str) -> Result<bool, Error> {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
    let test = match signal {
        "0" => true,
        "" | "SIGTERM" | "SIGKILL" | "SIGINT" | "SIGQUIT" | "SIGHUP" => false,
        other => return Err(Error::new(ErrorKind::Type, format!("kill: {other:?} cannot be sent on Windows, which only ends processes"))),
    };
    let raw = raw as i64;
    let pid = u32::try_from(raw.unsigned_abs()).unwrap_or(0);
    let access = if test { PROCESS_QUERY_LIMITED_INFORMATION } else { PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE };
    let handle = if pid == 0 || raw == -1 { std::ptr::null_mut() } else { unsafe { OpenProcess(access, 0, pid) } };
    if handle.is_null() {
        return Ok(false);
    }
    let mut code = 0;
    let alive = unsafe { GetExitCodeProcess(handle, &mut code) } != 0 && code == STILL_ACTIVE as u32;
    let sent = alive && (test || unsafe { TerminateProcess(handle, 1) } != 0);
    unsafe { CloseHandle(handle) };
    Ok(sent)
}

#[cfg(unix)]
fn named_signal(signal: &str) -> Result<Option<rustix::process::Signal>, Error> {
    use rustix::process::Signal;
    const NAMES: [(&str, Signal); 29] = [
        ("SIGHUP", Signal::HUP),
        ("SIGINT", Signal::INT),
        ("SIGQUIT", Signal::QUIT),
        ("SIGILL", Signal::ILL),
        ("SIGTRAP", Signal::TRAP),
        ("SIGABRT", Signal::ABORT),
        ("SIGIOT", Signal::ABORT),
        ("SIGBUS", Signal::BUS),
        ("SIGFPE", Signal::FPE),
        ("SIGKILL", Signal::KILL),
        ("SIGUSR1", Signal::USR1),
        ("SIGSEGV", Signal::SEGV),
        ("SIGUSR2", Signal::USR2),
        ("SIGPIPE", Signal::PIPE),
        ("SIGALRM", Signal::ALARM),
        ("SIGTERM", Signal::TERM),
        ("SIGCHLD", Signal::CHILD),
        ("SIGCONT", Signal::CONT),
        ("SIGSTOP", Signal::STOP),
        ("SIGTSTP", Signal::TSTP),
        ("SIGTTIN", Signal::TTIN),
        ("SIGTTOU", Signal::TTOU),
        ("SIGURG", Signal::URG),
        ("SIGXCPU", Signal::XCPU),
        ("SIGXFSZ", Signal::XFSZ),
        ("SIGVTALRM", Signal::VTALARM),
        ("SIGPROF", Signal::PROF),
        ("SIGWINCH", Signal::WINCH),
        ("SIGSYS", Signal::SYS),
    ];
    match signal {
        "" => Ok(Some(Signal::TERM)),
        "0" => Ok(None),
        name if name.starts_with("SIG") => NAMES.iter().find(|(known, _)| *known == name).map(|(_, signal)| Some(*signal)).ok_or_else(|| unknown_signal(name)),
        number => number.parse().ok().and_then(Signal::from_named_raw).map(Some).ok_or_else(|| unknown_signal(number)),
    }
}

#[cfg(unix)]
pub(super) fn kill_process(raw: f64, signal: &str) -> Result<bool, Error> {
    use rustix::process::{Pid, kill_process, kill_process_group, test_kill_process, test_kill_process_group};
    let signal = named_signal(signal)?;
    let raw = raw as i32;
    let target = raw.checked_abs().and_then(Pid::from_raw).filter(|_| raw != -1);
    Ok(match (target, signal) {
        (None, _) => false,
        (Some(pid), Some(signal)) if raw > 0 => kill_process(pid, signal).is_ok(),
        (Some(pid), None) if raw > 0 => test_kill_process(pid).is_ok(),
        (Some(group), Some(signal)) => kill_process_group(group, signal).is_ok(),
        (Some(group), None) => test_kill_process_group(group).is_ok(),
    })
}

#[cfg(all(test, unix))]
mod kill_tests {
    use rustix::process::{Pid, Signal, WaitOptions, waitpid};

    use super::{kill_process, named_signal};

    #[test]
    fn signals_are_named_as_node_names_them_or_numbered() {
        assert_eq!(named_signal("").unwrap(), Some(Signal::TERM), "no signal is SIGTERM");
        assert_eq!(named_signal("0").unwrap(), None, "0 only tests");
        for (name, signal) in [("SIGSTOP", Signal::STOP), ("SIGCONT", Signal::CONT), ("SIGUSR1", Signal::USR1), ("SIGUSR2", Signal::USR2)] {
            assert_eq!(named_signal(name).unwrap(), Some(signal), "{name}");
        }
        assert_eq!(named_signal("SIGQUIT").unwrap(), Some(Signal::QUIT));
        assert_eq!(named_signal(&Signal::STOP.as_raw().to_string()).unwrap(), Some(Signal::STOP), "a number");
    }

    #[test]
    fn a_name_or_number_that_is_no_signal_is_an_error_and_not_sigterm() {
        for bad in ["SIGFOO", "STOP", "sigstop", "SIGSTOP ", "-1", "999", "1.5", "pause"] {
            let error = named_signal(bad).expect_err(bad);
            assert!(error.message.contains("unknown signal"), "{bad}: {}", error.message);
        }
    }

    #[test]
    fn a_stopped_process_stops_continues_and_an_unknown_signal_leaves_it_alone() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("sleep");
        let pid = f64::from(child.id());
        let raw = Pid::from_raw(i32::try_from(child.id()).unwrap());
        assert!(kill_process(pid, "SIGBOGUS").is_err());
        assert!(child.try_wait().unwrap().is_none(), "an unknown signal sent nothing");
        assert!(kill_process(pid, "SIGSTOP").unwrap());
        let (_, status) = waitpid(raw, WaitOptions::UNTRACED).unwrap().expect("a stop");
        assert_eq!(status.stopping_signal(), Some(Signal::STOP.as_raw()), "SIGSTOP stops, it does not end the process");
        assert!(kill_process(pid, "SIGCONT").unwrap());
        let (_, status) = waitpid(raw, WaitOptions::CONTINUED).unwrap().expect("a continue");
        assert!(status.continued());
        assert!(kill_process(pid, "0").unwrap(), "still alive");
        assert!(kill_process(pid, "SIGKILL").unwrap());
        assert!(!child.wait().unwrap().success());
    }
}
