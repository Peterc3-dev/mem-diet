use crate::collectors::*;
use serde::Serialize;

/// Known quantization sizes for common models (approximate, in bytes)
const MODEL_SIZES: &[(&str, u64)] = &[
    ("Qwen3-0.6B Q4", 400 * 1024 * 1024),
    ("Qwen3-1.7B Q4", 1_100 * 1024 * 1024),
    ("Qwen3-4B Q4", 2_600 * 1024 * 1024),
    ("Phi-4-mini Q4 (3.8B)", 2_400 * 1024 * 1024),
    ("Llama-3.2-3B Q4", 2_000 * 1024 * 1024),
    ("Mistral-7B Q4", 4_400 * 1024 * 1024),
    ("Qwen3-8B Q4", 5_000 * 1024 * 1024),
    ("Llama-3.1-8B Q4", 5_000 * 1024 * 1024),
    ("Qwen3-14B Q4", 8_700 * 1024 * 1024),
    ("Qwen3-30B-A3B Q4 (MoE)", 18_000_u64 * 1024 * 1024),
    ("Llama-3.1-70B Q4", 40_000_u64 * 1024 * 1024),
];

#[derive(Debug, Clone, Serialize)]
pub struct PressureLevel {
    pub level: String, // "ok", "moderate", "high", "critical"
    pub color_idx: u8, // for TUI coloring
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelFit {
    pub name: String,
    pub size_bytes: u64,
    pub fits: bool,
    pub fits_vram_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalysisReport {
    pub sys_mem: SysMemInfo,
    pub gpu_mem: GpuMemInfo,
    pub zram: ZramInfo,
    pub sysctl: SysctlTuning,
    pub sys_pressure: PressureLevel,
    pub gpu_pressure: PressureLevel,
    pub zram_efficiency: String,
    pub model_fits: Vec<ModelFit>,
    pub top_sys_procs: Vec<ProcessSysMem>,
    pub top_gpu_procs: Vec<ProcessGpuMem>,
    pub zombies: Vec<ZombieProcess>,
    pub recommendations: Vec<String>,
}

pub fn assess_sys_pressure(mem: &SysMemInfo) -> PressureLevel {
    let avail_pct = if mem.total > 0 {
        (mem.available as f64 / mem.total as f64) * 100.0
    } else {
        0.0
    };

    if avail_pct > 40.0 {
        PressureLevel {
            level: "ok".into(),
            color_idx: 0,
            detail: format!("{:.0}% available — plenty of headroom", avail_pct),
        }
    } else if avail_pct > 20.0 {
        PressureLevel {
            level: "moderate".into(),
            color_idx: 1,
            detail: format!("{:.0}% available — watch large allocations", avail_pct),
        }
    } else if avail_pct > 10.0 {
        PressureLevel {
            level: "high".into(),
            color_idx: 2,
            detail: format!("{:.0}% available — under pressure, ZRAM active", avail_pct),
        }
    } else {
        PressureLevel {
            level: "critical".into(),
            color_idx: 3,
            detail: format!("{:.0}% available — OOM risk, shed load now", avail_pct),
        }
    }
}

pub fn assess_gpu_pressure(gpu: &GpuMemInfo) -> PressureLevel {
    let total = gpu.working_set_total();
    let used = gpu.working_set_used();
    let used_pct = if total > 0 {
        (used as f64 / total as f64) * 100.0
    } else {
        0.0
    };

    if used_pct < 50.0 {
        PressureLevel {
            level: "ok".into(),
            color_idx: 0,
            detail: format!("{:.0}% GPU working set used", used_pct),
        }
    } else if used_pct < 75.0 {
        PressureLevel {
            level: "moderate".into(),
            color_idx: 1,
            detail: format!("{:.0}% GPU working set used", used_pct),
        }
    } else if used_pct < 90.0 {
        PressureLevel {
            level: "high".into(),
            color_idx: 2,
            detail: format!("{:.0}% GPU working set used — near capacity", used_pct),
        }
    } else {
        PressureLevel {
            level: "critical".into(),
            color_idx: 3,
            detail: format!("{:.0}% GPU working set used — eviction likely", used_pct),
        }
    }
}

pub fn assess_zram(zram: &ZramInfo) -> String {
    let ratio = zram.compression_ratio();
    if zram.orig_data_size == 0 {
        return "ZRAM idle — no compressed pages".into();
    }
    let savings_mb = zram.savings() / (1024 * 1024);
    if ratio > 3.0 {
        format!(
            "Excellent {:.1}x compression — saving {} MiB",
            ratio, savings_mb
        )
    } else if ratio > 2.0 {
        format!("Good {:.1}x compression — saving {} MiB", ratio, savings_mb)
    } else if ratio > 1.5 {
        format!(
            "Fair {:.1}x compression — saving {} MiB (incompressible data?)",
            ratio, savings_mb
        )
    } else {
        format!(
            "Poor {:.1}x compression — saving {} MiB (mostly incompressible)",
            ratio, savings_mb
        )
    }
}

pub fn check_model_fits(gpu: &GpuMemInfo) -> Vec<ModelFit> {
    let ws_free = gpu.working_set_free();
    let vram_free = gpu.vram_free();

    MODEL_SIZES
        .iter()
        .map(|(name, size)| ModelFit {
            name: name.to_string(),
            size_bytes: *size,
            fits: *size <= ws_free,
            fits_vram_only: *size <= vram_free,
        })
        .collect()
}

pub fn generate_recommendations(
    mem: &SysMemInfo,
    gpu: &GpuMemInfo,
    zram: &ZramInfo,
    sysctl: &SysctlTuning,
    zombies: &[ZombieProcess],
) -> Vec<String> {
    let mut recs = Vec::new();

    // Cache pressure
    let cache_pct = if mem.total > 0 {
        (mem.cached as f64 / mem.total as f64) * 100.0
    } else {
        0.0
    };
    if cache_pct > 40.0 {
        recs.push(format!(
            "Page cache is {:.0}% of RAM ({} MiB). Consider: sudo sh -c 'echo 1 > /proc/sys/vm/drop_caches'",
            cache_pct,
            mem.cached / (1024 * 1024)
        ));
    }

    // Swappiness tuning
    if sysctl.swappiness > 60 {
        recs.push(format!(
            "vm.swappiness={} is high for UMA. With ZRAM, 100-180 is actually fine, but for GPU-heavy work try: sudo sysctl vm.swappiness=100",
            sysctl.swappiness
        ));
    } else if sysctl.swappiness < 60 {
        recs.push(format!(
            "vm.swappiness={} is low. With ZRAM swap, higher values (100-180) let the kernel compress idle pages more aggressively, freeing RAM for GPU/VRAM spill.",
            sysctl.swappiness
        ));
    }

    // VFS cache pressure
    if sysctl.vfs_cache_pressure < 100 {
        recs.push(format!(
            "vm.vfs_cache_pressure={} (default 100). Raise to 150-200 to reclaim dentry/inode caches faster on memory-constrained UMA.",
            sysctl.vfs_cache_pressure
        ));
    }

    // Dirty ratio
    if sysctl.dirty_ratio > 20 {
        recs.push(format!(
            "vm.dirty_ratio={} — large dirty page backlog. Consider lowering to 10-15 to reduce write stalls.",
            sysctl.dirty_ratio
        ));
    }

    // ZRAM efficiency
    if zram.orig_data_size > 0 && zram.compression_ratio() < 1.5 {
        recs.push(
            "ZRAM compression ratio is poor (<1.5x). Mostly incompressible data in swap — check for large mmap'd binaries.".into()
        );
    }

    // GPU memory pressure
    let ws_free = gpu.working_set_free();
    if ws_free < 2 * 1024 * 1024 * 1024 {
        recs.push(format!(
            "GPU working set has only {} MiB free. Close GPU-using apps or reduce model size.",
            ws_free / (1024 * 1024)
        ));
    }

    // Available RAM
    let avail_pct = if mem.total > 0 {
        (mem.available as f64 / mem.total as f64) * 100.0
    } else {
        0.0
    };
    if avail_pct < 15.0 {
        recs.push(format!(
            "Only {:.0}% RAM available. UMA shares RAM with GPU — system stability at risk. Shed processes.",
            avail_pct
        ));
    }

    // Zombies
    if !zombies.is_empty() {
        recs.push(format!(
            "{} zombie process(es) found. Parent processes should be notified (or kill the parent).",
            zombies.len()
        ));
    }

    // Dirty pages
    if mem.dirty > 100 * 1024 * 1024 {
        recs.push(format!(
            "{} MiB dirty pages pending write-back. Run sync if stable state desired.",
            mem.dirty / (1024 * 1024)
        ));
    }

    if recs.is_empty() {
        recs.push("System looks healthy. No immediate optimizations needed.".into());
    }

    recs
}

pub fn full_report() -> anyhow::Result<AnalysisReport> {
    let sys_mem = read_meminfo()?;
    let gpu_mem = read_gpu_mem()?;
    let zram = read_zram()?;
    let sysctl = read_sysctl();
    let top_sys_procs = read_top_processes(15);
    let top_gpu_procs = read_process_gpu_mem();
    let zombies = find_zombies();

    let sys_pressure = assess_sys_pressure(&sys_mem);
    let gpu_pressure = assess_gpu_pressure(&gpu_mem);
    let zram_efficiency = assess_zram(&zram);
    let model_fits = check_model_fits(&gpu_mem);
    let recommendations = generate_recommendations(&sys_mem, &gpu_mem, &zram, &sysctl, &zombies);

    Ok(AnalysisReport {
        sys_mem,
        gpu_mem,
        zram,
        sysctl,
        sys_pressure,
        gpu_pressure,
        zram_efficiency,
        model_fits,
        top_sys_procs,
        top_gpu_procs,
        zombies,
        recommendations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem(total: u64, available: u64) -> SysMemInfo {
        SysMemInfo {
            total,
            free: 0,
            available,
            buffers: 0,
            cached: 0,
            swap_total: 0,
            swap_free: 0,
            shmem: 0,
            slab: 0,
            s_reclaimable: 0,
            dirty: 0,
        }
    }

    fn gpu(total: u64, used: u64) -> GpuMemInfo {
        // Put everything in VRAM; GTT empty so working_set == VRAM.
        GpuMemInfo {
            vram_total: total,
            vram_used: used,
            gtt_total: 0,
            gtt_used: 0,
            vis_vram_total: total,
            vis_vram_used: used,
        }
    }

    #[test]
    fn sys_pressure_thresholds() {
        // >40% available -> ok
        assert_eq!(assess_sys_pressure(&mem(100, 50)).level, "ok");
        // 20–40% -> moderate
        assert_eq!(assess_sys_pressure(&mem(100, 30)).level, "moderate");
        // 10–20% -> high
        assert_eq!(assess_sys_pressure(&mem(100, 15)).level, "high");
        // <=10% -> critical
        assert_eq!(assess_sys_pressure(&mem(100, 5)).level, "critical");
    }

    #[test]
    fn sys_pressure_zero_total_is_critical() {
        // Division guard: total == 0 yields 0% available -> critical.
        let p = assess_sys_pressure(&mem(0, 0));
        assert_eq!(p.level, "critical");
    }

    #[test]
    fn gpu_pressure_thresholds() {
        // <50% used -> ok
        assert_eq!(assess_gpu_pressure(&gpu(100, 10)).level, "ok");
        // 50–75% -> moderate
        assert_eq!(assess_gpu_pressure(&gpu(100, 60)).level, "moderate");
        // 75–90% -> high
        assert_eq!(assess_gpu_pressure(&gpu(100, 80)).level, "high");
        // >=90% -> critical
        assert_eq!(assess_gpu_pressure(&gpu(100, 95)).level, "critical");
    }

    #[test]
    fn pressure_color_idx_matches_level() {
        assert_eq!(assess_sys_pressure(&mem(100, 50)).color_idx, 0);
        assert_eq!(assess_sys_pressure(&mem(100, 30)).color_idx, 1);
        assert_eq!(assess_sys_pressure(&mem(100, 15)).color_idx, 2);
        assert_eq!(assess_sys_pressure(&mem(100, 5)).color_idx, 3);
    }

    fn zram(orig: u64, compr: u64) -> ZramInfo {
        ZramInfo {
            orig_data_size: orig,
            compr_data_size: compr,
            mem_used_total: 0,
            mem_limit: 0,
            max_used_total: 0,
            same_pages: 0,
            pages_compacted: 0,
            huge_pages: 0,
            huge_pages_since: 0,
            disksize: 0,
        }
    }

    #[test]
    fn zram_assessment_buckets() {
        assert!(assess_zram(&zram(0, 0)).contains("idle"));
        assert!(assess_zram(&zram(4000, 1000)).starts_with("Excellent")); // 4.0x
        assert!(assess_zram(&zram(2500, 1000)).starts_with("Good")); // 2.5x
        assert!(assess_zram(&zram(1600, 1000)).starts_with("Fair")); // 1.6x
        assert!(assess_zram(&zram(1200, 1000)).starts_with("Poor")); // 1.2x
    }

    #[test]
    fn model_fits_classifies_against_free_working_set() {
        // ~3 GiB free working set, no GTT.
        let g = gpu(3_000 * 1024 * 1024, 0);
        let fits = check_model_fits(&g);
        // Every known model is represented.
        assert_eq!(fits.len(), MODEL_SIZES.len());
        // The smallest model (Qwen3-0.6B Q4, 400 MiB) must fit.
        let small = fits.iter().find(|m| m.name.contains("0.6B")).unwrap();
        assert!(small.fits);
        assert!(small.fits_vram_only);
        // The 70B model (40 GiB) cannot fit in 3 GiB.
        let big = fits.iter().find(|m| m.name.contains("70B")).unwrap();
        assert!(!big.fits);
        assert!(!big.fits_vram_only);
    }

    #[test]
    fn recommendations_never_empty() {
        // A perfectly healthy snapshot still returns the "looks healthy" note.
        let m = mem(100_000, 90_000);
        let g = gpu(8_000 * 1024 * 1024, 0);
        let z = zram(0, 0);
        let sc = SysctlTuning {
            swappiness: 60,
            vfs_cache_pressure: 100,
            dirty_ratio: 10,
            dirty_background_ratio: 5,
        };
        let recs = generate_recommendations(&m, &g, &z, &sc, &[]);
        assert!(!recs.is_empty());
        assert!(recs[0].contains("healthy"));
    }

    #[test]
    fn recommendations_flag_high_swappiness() {
        let m = mem(100_000, 90_000);
        let g = gpu(8_000 * 1024 * 1024, 0);
        let z = zram(0, 0);
        let sc = SysctlTuning {
            swappiness: 120,
            vfs_cache_pressure: 100,
            dirty_ratio: 10,
            dirty_background_ratio: 5,
        };
        let recs = generate_recommendations(&m, &g, &z, &sc, &[]);
        assert!(recs.iter().any(|r| r.contains("swappiness=120")));
    }
}
