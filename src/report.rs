use crate::analysis::*;
use anyhow::Result;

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

fn pct(used: u64, total: u64) -> String {
    if total == 0 {
        return "0%".into();
    }
    format!("{:.1}%", (used as f64 / total as f64) * 100.0)
}

pub fn print_report(json: bool) -> Result<()> {
    let report = full_report()?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    // ANSI phosphor green
    let g = "\x1b[38;2;0;255;136m";
    let d = "\x1b[38;2;0;140;70m";
    let y = "\x1b[33m";
    let r = "\x1b[31m";
    let b = "\x1b[1m";
    let rst = "\x1b[0m";

    println!();
    println!("{g}{b}  MEM-DIET{rst}{d}  UMA Memory Report — GPD Pocket 4{rst}");
    println!("{d}  ═══════════════════════════════════════════════{rst}");

    // System RAM
    let mem = &report.sys_mem;
    let ram_used = mem.used();
    println!();
    println!("{g}{b}  System RAM{rst}");
    println!("{d}  Total:     {g}{}{rst}", fmt_bytes(mem.total));
    println!(
        "{d}  Used:      {g}{}{d}  ({}){rst}",
        fmt_bytes(ram_used),
        pct(ram_used, mem.total)
    );
    println!(
        "{d}  Available: {g}{}{d}  ({}){rst}",
        fmt_bytes(mem.available),
        pct(mem.available, mem.total)
    );
    println!("{d}  Buffers:   {g}{}{rst}", fmt_bytes(mem.buffers));
    println!("{d}  Cached:    {g}{}{rst}", fmt_bytes(mem.cached));
    println!("{d}  Shmem:     {g}{}{rst}", fmt_bytes(mem.shmem));
    println!(
        "{d}  Slab:      {g}{}{d}  (reclaimable: {}){rst}",
        fmt_bytes(mem.slab),
        fmt_bytes(mem.s_reclaimable)
    );
    println!("{d}  Dirty:     {g}{}{rst}", fmt_bytes(mem.dirty));

    // Pressure
    let sp_color = match report.sys_pressure.level.as_str() {
        "ok" => g,
        "moderate" => y,
        "high" | "critical" => r,
        _ => g,
    };
    println!(
        "{d}  Pressure:  {sp_color}{b}{}{rst}{d}  — {}{rst}",
        report.sys_pressure.level.to_uppercase(),
        report.sys_pressure.detail
    );

    // GPU
    let gpu = &report.gpu_mem;
    println!();
    println!("{g}{b}  GPU Memory (VRAM + GTT){rst}");
    println!(
        "{d}  VRAM:      {g}{}{d} / {}{d}  ({}){rst}",
        fmt_bytes(gpu.vram_used),
        fmt_bytes(gpu.vram_total),
        pct(gpu.vram_used, gpu.vram_total)
    );
    println!(
        "{d}  GTT:       {g}{}{d} / {}{d}  ({}){rst}",
        fmt_bytes(gpu.gtt_used),
        fmt_bytes(gpu.gtt_total),
        pct(gpu.gtt_used, gpu.gtt_total)
    );
    println!(
        "{d}  Work.Set:  {g}{}{d} / {}{d}  ({}){rst}",
        fmt_bytes(gpu.working_set_used()),
        fmt_bytes(gpu.working_set_total()),
        pct(gpu.working_set_used(), gpu.working_set_total())
    );
    println!(
        "{d}  Free W.S.: {g}{b}{}{rst}",
        fmt_bytes(gpu.working_set_free())
    );

    let gp_color = match report.gpu_pressure.level.as_str() {
        "ok" => g,
        "moderate" => y,
        "high" | "critical" => r,
        _ => g,
    };
    println!(
        "{d}  Pressure:  {gp_color}{b}{}{rst}{d}  — {}{rst}",
        report.gpu_pressure.level.to_uppercase(),
        report.gpu_pressure.detail
    );

    // ZRAM
    let zram = &report.zram;
    println!();
    println!("{g}{b}  ZRAM (zstd){rst}");
    println!("{d}  Disk Size: {g}{}{rst}", fmt_bytes(zram.disksize));
    println!("{d}  Original:  {g}{}{rst}", fmt_bytes(zram.orig_data_size));
    println!(
        "{d}  Compressed:{g}{}{rst}",
        fmt_bytes(zram.compr_data_size)
    );
    println!("{d}  Ratio:     {g}{:.1}x{rst}", zram.compression_ratio());
    println!("{d}  Savings:   {g}{}{rst}", fmt_bytes(zram.savings()));
    println!("{d}  Mem Used:  {g}{}{rst}", fmt_bytes(zram.mem_used_total));
    println!("{d}  {}{rst}", report.zram_efficiency);

    // Sysctl
    let sc = &report.sysctl;
    println!();
    println!("{g}{b}  Kernel Tuning{rst}");
    println!("{d}  vm.swappiness = {g}{}{rst}", sc.swappiness);
    println!(
        "{d}  vm.vfs_cache_pressure = {g}{}{rst}",
        sc.vfs_cache_pressure
    );
    println!("{d}  vm.dirty_ratio = {g}{}{rst}", sc.dirty_ratio);
    println!(
        "{d}  vm.dirty_background_ratio = {g}{}{rst}",
        sc.dirty_background_ratio
    );

    // Model fit
    println!();
    println!(
        "{g}{b}  Model Headroom{rst}{d}  (free working set: {}){rst}",
        fmt_bytes(gpu.working_set_free())
    );
    for m in &report.model_fits {
        let icon = if m.fits_vram_only {
            format!("{g}VRAM+WS{rst}")
        } else if m.fits {
            format!("{y}WS only{rst}")
        } else {
            format!("{r}NO FIT {rst}")
        };
        println!(
            "{d}  [{icon}{d}]  {:<28}  {}{rst}",
            m.name,
            fmt_bytes(m.size_bytes)
        );
    }

    // Top processes
    println!();
    println!("{g}{b}  Top System Processes (RSS){rst}");
    println!(
        "{d}  {:>7}  {:<18}  {:>10}  {:>10}  St{rst}",
        "PID", "Name", "RSS", "VMS"
    );
    for p in &report.top_sys_procs {
        let color = if p.state == 'Z' { r } else { d };
        println!(
            "{color}  {:>7}  {:<18}  {:>10}  {:>10}  {}{rst}",
            p.pid,
            truncate(&p.name, 18),
            fmt_bytes(p.rss_bytes),
            fmt_bytes(p.vms_bytes),
            p.state
        );
    }

    // GPU processes
    if !report.top_gpu_procs.is_empty() {
        println!();
        println!("{g}{b}  GPU Processes (VRAM+GTT){rst}");
        println!(
            "{d}  {:>7}  {:<18}  {:>10}  {:>10}{rst}",
            "PID", "Name", "VRAM", "GTT"
        );
        for p in &report.top_gpu_procs {
            println!(
                "{d}  {:>7}  {:<18}  {:>10}  {:>10}{rst}",
                p.pid,
                truncate(&p.name, 18),
                fmt_bytes(p.vram_bytes),
                fmt_bytes(p.gtt_bytes)
            );
        }
    }

    // Zombies
    if !report.zombies.is_empty() {
        println!();
        println!("{r}{b}  Zombie Processes{rst}");
        for z in &report.zombies {
            println!(
                "{r}  PID {} ({}) — parent PID {}{rst}",
                z.pid, z.name, z.ppid
            );
        }
    }

    // Recommendations
    println!();
    println!("{g}{b}  Recommendations{rst}");
    for (i, rec) in report.recommendations.iter().enumerate() {
        println!("{d}  {}. {}{rst}", i + 1, rec);
    }

    println!();
    Ok(())
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        // Find a valid UTF-8 char boundary at or before max - 1
        let mut end = max - 1;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}~", &s[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_bytes_units() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(1024), "1 KiB");
        assert_eq!(fmt_bytes(1024 * 1024), "1 MiB");
        assert_eq!(fmt_bytes(3 * 1024 * 1024 * 1024 / 2), "1.5 GiB");
    }

    #[test]
    fn pct_formats_and_guards_zero() {
        assert_eq!(pct(0, 0), "0%");
        assert_eq!(pct(50, 200), "25.0%");
        assert_eq!(pct(200, 200), "100.0%");
    }

    #[test]
    fn truncate_keeps_short_strings() {
        assert_eq!(truncate("short", 18), "short");
        assert_eq!(truncate("exactly_eighteen!!", 18), "exactly_eighteen!!");
    }

    #[test]
    fn truncate_adds_marker_when_too_long() {
        let out = truncate("this-name-is-way-too-long", 10);
        assert!(out.ends_with('~'));
        assert!(out.len() <= 10);
    }

    #[test]
    fn truncate_respects_utf8_boundaries() {
        // Multibyte chars must not be split mid-codepoint (would otherwise panic).
        let s = "ααααααααααα"; // each 'α' is 2 bytes
        let out = truncate(s, 7);
        assert!(out.ends_with('~'));
        // Must be valid UTF-8 (constructing the String already proves this).
        assert!(out.is_char_boundary(out.len()));
    }
}
