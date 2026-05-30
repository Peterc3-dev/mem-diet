use crate::collectors::*;
use anyhow::{bail, Result};
use std::io::{self, BufRead, Write};
use std::process::Command;

/// Ask for y/n confirmation on a real terminal. Aborts if stdin is not a TTY.
fn confirm_sudo(actions: &[&str]) -> Result<bool> {
    if !atty::is(atty::Stream::Stdin) {
        bail!("--optimize requires an interactive terminal for confirmation (stdin is not a TTY)");
    }

    let g = "\x1b[38;2;0;255;136m";
    let y = "\x1b[33m";
    let rst = "\x1b[0m";

    println!();
    println!("{y}  The following privileged operations will run:{rst}");
    for action in actions {
        println!("{y}    - {action}{rst}");
    }
    print!("{g}  Proceed? [y/N]: {rst}");
    io::stdout().flush()?;

    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().eq_ignore_ascii_case("y"))
}

pub fn run_optimize(dry_run: bool) -> Result<()> {
    let g = "\x1b[38;2;0;255;136m";
    let d = "\x1b[38;2;0;140;70m";
    let y = "\x1b[33m";
    let r = "\x1b[31m";
    let b = "\x1b[1m";
    let rst = "\x1b[0m";

    println!();
    println!(
        "{g}{b}  MEM-DIET{rst}{d}  Optimize{}{rst}",
        if dry_run { " (DRY RUN)" } else { "" }
    );
    println!("{d}  ═══════════════════════════════════════════════{rst}");

    // Snapshot before
    let mem_before = read_meminfo()?;
    let gpu_before = read_gpu_mem()?;

    println!();
    println!(
        "{d}  Before: available={g}{}{d}, VRAM free={g}{}{d}, GTT free={g}{}{rst}",
        fmt_bytes(mem_before.available),
        fmt_bytes(gpu_before.vram_free()),
        fmt_bytes(gpu_before.gtt_free())
    );

    // Build the list of sudo actions we plan to take (for confirmation prompt)
    if !dry_run {
        let sysctl = read_sysctl();
        let mut planned: Vec<&str> = Vec::new();

        planned.push("sudo sh -c 'sync; echo 1 > /proc/sys/vm/drop_caches'");
        if sysctl.swappiness < 100 {
            planned.push("sudo sysctl -w vm.swappiness=150");
        }
        if sysctl.vfs_cache_pressure < 150 {
            planned.push("sudo sysctl -w vm.vfs_cache_pressure=150");
        }
        if sysctl.dirty_ratio > 15 {
            planned.push("sudo sysctl -w vm.dirty_ratio=10");
        }
        if sysctl.dirty_background_ratio > 5 {
            planned.push("sudo sysctl -w vm.dirty_background_ratio=5");
        }

        if !confirm_sudo(&planned)? {
            println!("{d}  Aborted.{rst}");
            println!();
            return Ok(());
        }
    }

    // 1. Drop page caches
    let cache_mb = mem_before.cached / (1024 * 1024);
    println!();
    println!(
        "{g}{b}  [1] Drop page caches{rst}{d}  ({} MiB cached){rst}",
        cache_mb
    );

    if dry_run {
        println!("{y}  [DRY RUN] Would run: sudo sh -c 'echo 1 > /proc/sys/vm/drop_caches'{rst}");
    } else {
        println!("{d}  Running: sudo sh -c 'sync; echo 1 > /proc/sys/vm/drop_caches'{rst}");
        // sync first to flush dirty pages
        let _ = Command::new("sync").status();
        let status = Command::new("sudo")
            .args(["sh", "-c", "echo 1 > /proc/sys/vm/drop_caches"])
            .status();
        match status {
            Ok(s) if s.success() => println!("{g}  Done.{rst}"),
            Ok(s) => println!(
                "{r}  Failed (exit {}). Need sudo privileges.{rst}",
                s.code().unwrap_or(-1)
            ),
            Err(e) => println!("{r}  Error: {}{rst}", e),
        }
    }

    // 2. Sysctl tuning suggestions
    let sysctl = read_sysctl();
    println!();
    println!("{g}{b}  [2] Kernel tuning suggestions{rst}");

    let mut suggestions: Vec<(String, String, String)> = Vec::new();

    if sysctl.swappiness < 100 {
        suggestions.push((
            "vm.swappiness".into(),
            sysctl.swappiness.to_string(),
            "150".into(),
        ));
    }

    if sysctl.vfs_cache_pressure < 150 {
        suggestions.push((
            "vm.vfs_cache_pressure".into(),
            sysctl.vfs_cache_pressure.to_string(),
            "150".into(),
        ));
    }

    if sysctl.dirty_ratio > 15 {
        suggestions.push((
            "vm.dirty_ratio".into(),
            sysctl.dirty_ratio.to_string(),
            "10".into(),
        ));
    }

    if sysctl.dirty_background_ratio > 5 {
        suggestions.push((
            "vm.dirty_background_ratio".into(),
            sysctl.dirty_background_ratio.to_string(),
            "5".into(),
        ));
    }

    if suggestions.is_empty() {
        println!("{d}  Kernel tuning looks good — no changes suggested.{rst}");
    } else {
        for (param, current, recommended) in &suggestions {
            println!("{d}  {param}: {y}{current}{d} -> {g}{recommended}{rst}");
            if !dry_run {
                let val = format!("{}={}", param, recommended);
                let status = Command::new("sudo").args(["sysctl", "-w", &val]).status();
                match status {
                    Ok(s) if s.success() => println!("{g}    Applied.{rst}"),
                    Ok(_) => println!("{r}    Failed — need sudo.{rst}"),
                    Err(e) => println!("{r}    Error: {}{rst}", e),
                }
            } else {
                println!("{y}    [DRY RUN] Would run: sudo sysctl -w {param}={recommended}{rst}");
            }
        }
    }

    // 3. Zombie processes
    let zombies = find_zombies();
    println!();
    println!("{g}{b}  [3] Zombie processes{rst}");

    if zombies.is_empty() {
        println!("{d}  None found.{rst}");
    } else {
        println!("{r}  Found {} zombie(s):{rst}", zombies.len());
        for z in &zombies {
            println!(
                "{r}  PID {} ({}) — parent PID {}{rst}",
                z.pid, z.name, z.ppid
            );
            println!(
                "{d}    To clean: kill -SIGCHLD {} (notify parent to reap){rst}",
                z.ppid
            );
        }
    }

    // 4. Snapshot after
    if !dry_run {
        let mem_after = read_meminfo()?;
        let gpu_after = read_gpu_mem()?;
        println!();
        println!(
            "{d}  After:  available={g}{}{d}, VRAM free={g}{}{d}, GTT free={g}{}{rst}",
            fmt_bytes(mem_after.available),
            fmt_bytes(gpu_after.vram_free()),
            fmt_bytes(gpu_after.gtt_free())
        );

        let freed = mem_after.available.saturating_sub(mem_before.available);
        if freed > 0 {
            println!("{g}{b}  Freed ~{} of available RAM.{rst}", fmt_bytes(freed));
        } else {
            println!("{d}  No significant change in available RAM.{rst}");
        }
    }

    println!();
    Ok(())
}

fn fmt_bytes(b: u64) -> String {
    if b >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", b as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024 * 1024 {
        format!("{:.0} MiB", b as f64 / (1024.0 * 1024.0))
    } else if b >= 1024 {
        format!("{:.0} KiB", b as f64 / 1024.0)
    } else {
        format!("{} B", b)
    }
}
