#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-ps — inspector and editor for the JSON-backed process-table
//! model (spawn, states, nice, CPU accounting, and zombie reaping).
//!
//! usage: sigmaos-ps <command>
//!   ps                      list processes
//!   spawn [--parent PID] [--nice N] [--policy NAME]
//!   kill <pid>              terminate (state -> Zombie)
//!   stop <pid>              suspend (-> Stopped)
//!   cont <pid>              resume (-> Ready)
//!   nice <pid> <value>      set nice -20..19
//!   reap <ppid>             collect zombie children
//!   zombies                 list zombies
//!   charge <pid> <user_ms> <sys_ms>
//!
//! Table store: $SIGMAOS_PROC_TABLE, else
//! $XDG_STATE_HOME/sigmaos/proctable.json, else
//! ~/.local/state/sigmaos/proctable.json.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::ExitCode;

use sigmaos_process::{ProcessDescriptor, ProcessState, ProcessTable, SchedPolicy};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-ps: {msg}");
    ExitCode::FAILURE
}

fn usage() -> ! {
    eprintln!(
        "usage: sigmaos-ps <command>\n\
         \n\
         commands:\n\
         \x20 ps\n\
         \x20 spawn [--parent PID] [--nice N] [--policy NAME]\n\
         \x20 kill <pid>\n\
         \x20 stop <pid>\n\
         \x20 cont <pid>\n\
         \x20 nice <pid> <value>\n\
         \x20 reap <ppid>\n\
         \x20 zombies\n\
         \x20 charge <pid> <user_ms> <sys_ms>"
    );
    std::process::exit(2);
}

fn store_path() -> PathBuf {
    if let Ok(p) = env::var("SIGMAOS_PROC_TABLE") {
        return PathBuf::from(p);
    }
    if let Ok(xdg) = env::var("XDG_STATE_HOME") {
        return PathBuf::from(xdg).join("sigmaos/proctable.json");
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".local/state/sigmaos/proctable.json");
    }
    PathBuf::from("/tmp/sigmaos-proctable.json")
}

fn load() -> Result<ProcessTable, String> {
    let path = store_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => ProcessTable::from_json(&text)
            .map_err(|e| format!("corrupt table {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ProcessTable::new()),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

fn save(t: &ProcessTable) -> Result<(), String> {
    let path = store_path();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    if path.file_name().is_none() {
        return Err(format!("invalid table path {}", path.display()));
    }
    fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;

    let serialized = t.to_json().map_err(|e| e.to_string())?;
    let mut temp_path = PathBuf::new();
    let mut temp_file = None;
    for attempt in 0..32u32 {
        temp_path = parent.join(format!(
            ".sigmaos-proctable.{}.{}.tmp",
            std::process::id(),
            attempt
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp_path)
        {
            Ok(file) => {
                temp_file = Some(file);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!("create {}: {error}", temp_path.display()));
            }
        }
    }
    let mut temp_file = temp_file.ok_or_else(|| {
        format!(
            "could not allocate temporary table file beside {}",
            path.display()
        )
    })?;

    let write_result = (|| {
        temp_file
            .write_all(serialized.as_bytes())
            .map_err(|e| format!("write {}: {e}", temp_path.display()))?;
        temp_file
            .sync_all()
            .map_err(|e| format!("sync {}: {e}", temp_path.display()))?;
        drop(temp_file);
        fs::rename(&temp_path, &path).map_err(|e| format!("replace {}: {e}", path.display()))?;
        OpenOptions::new()
            .read(true)
            .open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|e| format!("sync directory {}: {e}", parent.display()))
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

fn state_name(s: ProcessState) -> &'static str {
    match s {
        ProcessState::Ready => "Ready",
        ProcessState::Running => "Running",
        ProcessState::Blocked => "Blocked",
        ProcessState::Stopped => "Stopped",
        ProcessState::Zombie => "Zombie",
        ProcessState::Dead => "Dead",
    }
}

fn policy_name(p: SchedPolicy) -> &'static str {
    match p {
        SchedPolicy::Other => "other",
        SchedPolicy::Fifo => "fifo",
        SchedPolicy::RoundRobin => "rr",
        SchedPolicy::Batch => "batch",
        SchedPolicy::Idle => "idle",
        SchedPolicy::Deadline => "deadline",
    }
}

fn parse_policy(s: &str) -> Result<SchedPolicy, String> {
    match s.to_ascii_lowercase().as_str() {
        "other" | "normal" => Ok(SchedPolicy::Other),
        "fifo" => Ok(SchedPolicy::Fifo),
        "rr" | "roundrobin" => Ok(SchedPolicy::RoundRobin),
        "batch" => Ok(SchedPolicy::Batch),
        "idle" => Ok(SchedPolicy::Idle),
        "deadline" => Ok(SchedPolicy::Deadline),
        other => Err(format!("unknown policy: {other}")),
    }
}

fn opt_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn print_proc(p: &ProcessDescriptor) {
    println!(
        "{:>5} {:>5} {:<8} {:>4} {:>6} {:<9} {:>10} {:>10}",
        p.pid,
        p.ppid,
        state_name(p.state),
        p.nice,
        policy_name(p.policy),
        format!("{}ms", p.utime_ms),
        format!("{}ms", p.stime_ms),
        format!("{}ms", p.total_cpu_ms())
    );
}

fn header() {
    println!(
        "{:>5} {:>5} {:<8} {:>4} {:>6} {:<9} {:>10} {:>10}",
        "PID", "PPID", "STAT", "NICE", "POLICY", "UTIME", "STIME", "TOTAL"
    );
}

/// Drive a process to Zombie via the legal transition graph.
fn terminate(t: &mut ProcessTable, pid: u32) -> Result<(), String> {
    let p = t.get(pid).ok_or_else(|| format!("no such pid: {pid}"))?;
    if p.pid == 1 {
        return Err("init cannot exit".into());
    }
    match p.state {
        ProcessState::Zombie | ProcessState::Dead => return Ok(()),
        ProcessState::Ready => {
            t.transition(pid, ProcessState::Running)
                .map_err(|e| format!("{e}"))?;
        }
        _ => {}
    }
    t.transition(pid, ProcessState::Zombie)
        .map_err(|e| format!("{e}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    let result = run(&args);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args[0].as_str() {
        "ps" => {
            let t = load()?;
            header();
            for p in t.iter() {
                print_proc(p);
            }
            Ok(())
        }
        "spawn" => {
            let rest = &args[1..];
            let parent: u32 = opt_value(rest, "--parent")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let nice: i32 = opt_value(rest, "--nice")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let policy = match opt_value(rest, "--policy") {
                Some(p) => parse_policy(&p)?,
                None => SchedPolicy::Other,
            };
            let mut t = load()?;
            let pid = t.spawn(parent, policy, nice).map_err(|e| format!("{e}"))?;
            save(&t)?;
            println!("spawned pid {pid} (parent {parent}, nice {nice})");
            Ok(())
        }
        "kill" => {
            let pid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("kill requires <pid>")?;
            let mut t = load()?;
            terminate(&mut t, pid)?;
            save(&t)?;
            println!("pid {pid} terminated (zombie until reaped)");
            Ok(())
        }
        "stop" => {
            let pid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("stop requires <pid>")?;
            let mut t = load()?;
            t.transition(pid, ProcessState::Stopped)
                .map_err(|e| format!("{e}"))?;
            save(&t)?;
            println!("pid {pid} stopped");
            Ok(())
        }
        "cont" => {
            let pid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("cont requires <pid>")?;
            let mut t = load()?;
            t.transition(pid, ProcessState::Ready)
                .map_err(|e| format!("{e}"))?;
            save(&t)?;
            println!("pid {pid} continued");
            Ok(())
        }
        "nice" => {
            let pid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("nice requires <pid>")?;
            let val: i32 = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .ok_or("nice requires <value>")?;
            let mut t = load()?;
            t.set_nice(pid, val).map_err(|e| format!("{e}"))?;
            save(&t)?;
            println!("pid {pid} nice={val}");
            Ok(())
        }
        "reap" => {
            let ppid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("reap requires <ppid>")?;
            let mut t = load()?;
            let reaped = t.reap(ppid);
            save(&t)?;
            if reaped.is_empty() {
                println!("no zombies reaped for ppid {ppid}");
            } else {
                println!(
                    "reaped: {}",
                    reaped
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            Ok(())
        }
        "zombies" => {
            let t = load()?;
            let z = t.zombies();
            if z.is_empty() {
                println!("no zombies");
            } else {
                println!(
                    "{}",
                    z.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")
                );
            }
            Ok(())
        }
        "charge" => {
            let pid: u32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("charge requires <pid>")?;
            let user: u64 = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .ok_or("charge requires <user_ms>")?;
            let sys: u64 = args
                .get(3)
                .and_then(|s| s.parse().ok())
                .ok_or("charge requires <sys_ms>")?;
            let mut t = load()?;
            if t.get(pid).is_none() {
                return Err(format!("no such pid: {pid}"));
            }
            t.charge_cpu(pid, user, sys);
            save(&t)?;
            println!("charged pid {pid}: +{user}ms user +{sys}ms sys");
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    }
}
