use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

// ── System RAM (from /proc/meminfo) ────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct SysMemInfo {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub buffers: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    pub shmem: u64,
    pub slab: u64,
    pub s_reclaimable: u64,
    pub dirty: u64,
}

impl SysMemInfo {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn read_meminfo() -> Result<SysMemInfo> {
    let content = fs::read_to_string("/proc/meminfo").context("reading /proc/meminfo")?;
    let mut map: HashMap<String, u64> = HashMap::new();

    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let key = parts[0].trim_end_matches(':').to_string();
            if let Ok(val) = parts[1].parse::<u64>() {
                // Values in /proc/meminfo are in kB
                map.insert(key, val * 1024);
            }
        }
    }

    let get = |k: &str| -> u64 { map.get(k).copied().unwrap_or(0) };

    Ok(SysMemInfo {
        total: get("MemTotal"),
        free: get("MemFree"),
        available: get("MemAvailable"),
        buffers: get("Buffers"),
        cached: get("Cached"),
        swap_total: get("SwapTotal"),
        swap_free: get("SwapFree"),
        shmem: get("Shmem"),
        slab: get("Slab"),
        s_reclaimable: get("SReclaimable"),
        dirty: get("Dirty"),
    })
}

// ── GPU Memory (from sysfs amdgpu) ────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct GpuMemInfo {
    pub vram_total: u64,
    pub vram_used: u64,
    pub gtt_total: u64,
    pub gtt_used: u64,
    pub vis_vram_total: u64,
    pub vis_vram_used: u64,
}

impl GpuMemInfo {
    pub fn vram_free(&self) -> u64 {
        self.vram_total.saturating_sub(self.vram_used)
    }
    pub fn gtt_free(&self) -> u64 {
        self.gtt_total.saturating_sub(self.gtt_used)
    }
    pub fn working_set_total(&self) -> u64 {
        self.vram_total + self.gtt_total
    }
    pub fn working_set_used(&self) -> u64 {
        self.vram_used + self.gtt_used
    }
    pub fn working_set_free(&self) -> u64 {
        self.working_set_total()
            .saturating_sub(self.working_set_used())
    }
}

fn read_sysfs_u64(path: &Path) -> Result<u64> {
    let content =
        fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    content
        .trim()
        .parse::<u64>()
        .with_context(|| format!("parsing {} as u64", path.display()))
}

pub fn find_amdgpu_card() -> Option<String> {
    // Look for amdgpu cards in /sys/class/drm/
    for entry in fs::read_dir("/sys/class/drm/").ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let driver_path = entry.path().join("device/driver");
        if let Ok(target) = fs::read_link(&driver_path) {
            if target.to_string_lossy().contains("amdgpu") {
                return Some(name);
            }
        }
    }
    None
}

pub fn read_gpu_mem() -> Result<GpuMemInfo> {
    let card = find_amdgpu_card().unwrap_or_else(|| "card1".to_string());
    let base = Path::new("/sys/class/drm").join(&card).join("device");

    Ok(GpuMemInfo {
        vram_total: read_sysfs_u64(&base.join("mem_info_vram_total")).unwrap_or(0),
        vram_used: read_sysfs_u64(&base.join("mem_info_vram_used")).unwrap_or(0),
        gtt_total: read_sysfs_u64(&base.join("mem_info_gtt_total")).unwrap_or(0),
        gtt_used: read_sysfs_u64(&base.join("mem_info_gtt_used")).unwrap_or(0),
        vis_vram_total: read_sysfs_u64(&base.join("mem_info_vis_vram_total")).unwrap_or(0),
        vis_vram_used: read_sysfs_u64(&base.join("mem_info_vis_vram_used")).unwrap_or(0),
    })
}

// ── ZRAM stats (from /sys/block/zram0/mm_stat) ───────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ZramInfo {
    pub orig_data_size: u64,
    pub compr_data_size: u64,
    pub mem_used_total: u64,
    pub mem_limit: u64,
    pub max_used_total: u64,
    pub same_pages: u64,
    pub pages_compacted: u64,
    pub huge_pages: u64,
    pub huge_pages_since: u64,
    pub disksize: u64,
}

impl ZramInfo {
    pub fn compression_ratio(&self) -> f64 {
        if self.compr_data_size == 0 {
            return 0.0;
        }
        self.orig_data_size as f64 / self.compr_data_size as f64
    }

    pub fn savings(&self) -> u64 {
        self.orig_data_size.saturating_sub(self.compr_data_size)
    }
}

pub fn read_zram() -> Result<ZramInfo> {
    // Try zram0 first
    let mm_stat = fs::read_to_string("/sys/block/zram0/mm_stat")
        .context("reading /sys/block/zram0/mm_stat")?;
    let fields: Vec<u64> = mm_stat
        .split_whitespace()
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();

    let get = |i: usize| -> u64 { fields.get(i).copied().unwrap_or(0) };

    let disksize = fs::read_to_string("/sys/block/zram0/disksize")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);

    Ok(ZramInfo {
        orig_data_size: get(0),
        compr_data_size: get(1),
        mem_used_total: get(2),
        mem_limit: get(3),
        max_used_total: get(4),
        same_pages: get(5),
        pages_compacted: get(6),
        huge_pages: get(7),
        huge_pages_since: get(8),
        disksize,
    })
}

// ── Per-process GPU memory (from /proc/*/fdinfo) ──────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ProcessGpuMem {
    pub pid: u32,
    pub name: String,
    pub vram_bytes: u64,
    pub gtt_bytes: u64,
}

impl ProcessGpuMem {
    pub fn total(&self) -> u64 {
        self.vram_bytes + self.gtt_bytes
    }
}

fn parse_kib_field(value: &str) -> u64 {
    // "12 KiB" or "2048 KiB" or "0"
    let value = value.trim();
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.is_empty() {
        return 0;
    }
    let num: u64 = parts[0].parse().unwrap_or(0);
    if parts.len() > 1 {
        match parts[1] {
            "KiB" => num * 1024,
            "MiB" => num * 1024 * 1024,
            "GiB" => num * 1024 * 1024 * 1024,
            _ => num,
        }
    } else {
        num
    }
}

fn parse_mib_field(value: &str) -> u64 {
    // "2 MiB" format from drm-total-* fields
    let value = value.trim();
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.is_empty() {
        return 0;
    }
    let num: u64 = parts[0].parse().unwrap_or(0);
    if parts.len() > 1 {
        match parts[1] {
            "KiB" => num * 1024,
            "MiB" => num * 1024 * 1024,
            "GiB" => num * 1024 * 1024 * 1024,
            _ => num,
        }
    } else {
        num
    }
}

pub fn read_process_gpu_mem() -> Vec<ProcessGpuMem> {
    let mut per_pid: HashMap<u32, (String, u64, u64)> = HashMap::new();

    let proc_dir = match fs::read_dir("/proc") {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };

    for entry in proc_dir.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let pid: u32 = match name_str.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };

        let fdinfo_dir = format!("/proc/{}/fdinfo", pid);
        let fd_entries = match fs::read_dir(&fdinfo_dir) {
            Ok(d) => d,
            Err(_) => continue,
        };

        for fd_entry in fd_entries.flatten() {
            let fd_path = fd_entry.path();
            let content = match fs::read_to_string(&fd_path) {
                Ok(c) => c,
                Err(_) => continue,
            };

            if !content.contains("drm-driver:\tamdgpu") {
                continue;
            }

            let mut vram: u64 = 0;
            let mut gtt: u64 = 0;

            for line in content.lines() {
                if let Some(val) = line.strip_prefix("drm-memory-vram:") {
                    vram = parse_kib_field(val);
                } else if let Some(val) = line.strip_prefix("drm-memory-gtt:") {
                    gtt = parse_kib_field(val);
                } else if let Some(val) = line.strip_prefix("drm-total-vram:") {
                    // Fallback to drm-total-* if drm-memory-* not present
                    if vram == 0 {
                        vram = parse_mib_field(val);
                    }
                } else if let Some(val) = line.strip_prefix("drm-total-gtt:") {
                    if gtt == 0 {
                        gtt = parse_mib_field(val);
                    }
                }
            }

            if vram > 0 || gtt > 0 {
                let comm = fs::read_to_string(format!("/proc/{}/comm", pid))
                    .unwrap_or_else(|_| "?".to_string())
                    .trim()
                    .to_string();
                let entry = per_pid.entry(pid).or_insert_with(|| (comm, 0, 0));
                // Take max across all fd entries for this pid (they can overlap)
                entry.1 = entry.1.max(vram);
                entry.2 = entry.2.max(gtt);
            }
        }
    }

    let mut result: Vec<ProcessGpuMem> = per_pid
        .into_iter()
        .map(|(pid, (name, vram, gtt))| ProcessGpuMem {
            pid,
            name,
            vram_bytes: vram,
            gtt_bytes: gtt,
        })
        .collect();

    result.sort_by_key(|p| std::cmp::Reverse(p.total()));
    result
}

// ── Per-process system memory (from /proc/*/status) ───────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ProcessSysMem {
    pub pid: u32,
    pub name: String,
    pub rss_bytes: u64,
    pub vms_bytes: u64,
    pub shared_bytes: u64,
    pub state: char,
}

pub fn read_top_processes(count: usize) -> Vec<ProcessSysMem> {
    let mut procs = Vec::new();

    let proc_dir = match fs::read_dir("/proc") {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };

    for entry in proc_dir.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let pid: u32 = match name_str.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };

        let status_path = format!("/proc/{}/status", pid);
        let content = match fs::read_to_string(&status_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let mut comm = String::new();
        let mut rss: u64 = 0;
        let mut vms: u64 = 0;
        let mut shared: u64 = 0;
        let mut state = '?';

        for line in content.lines() {
            if let Some(val) = line.strip_prefix("Name:\t") {
                comm = val.trim().to_string();
            } else if let Some(val) = line.strip_prefix("VmRSS:\t") {
                rss = val
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 1024;
            } else if let Some(val) = line.strip_prefix("VmSize:\t") {
                vms = val
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 1024;
            } else if let Some(val) = line.strip_prefix("RssFile:\t") {
                shared = val
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 1024;
            } else if let Some(val) = line.strip_prefix("State:\t") {
                state = val.chars().next().unwrap_or('?');
            }
        }

        if rss > 0 {
            procs.push(ProcessSysMem {
                pid,
                name: comm,
                rss_bytes: rss,
                vms_bytes: vms,
                shared_bytes: shared,
                state,
            });
        }
    }

    procs.sort_by_key(|p| std::cmp::Reverse(p.rss_bytes));
    procs.truncate(count);
    procs
}

// ── Zombie/orphan detection ───────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ZombieProcess {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

pub fn find_zombies() -> Vec<ZombieProcess> {
    let mut zombies = Vec::new();

    let proc_dir = match fs::read_dir("/proc") {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };

    for entry in proc_dir.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let pid: u32 = match name_str.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };

        let status_path = format!("/proc/{}/status", pid);
        let content = match fs::read_to_string(&status_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let mut comm = String::new();
        let mut state = ' ';
        let mut ppid: u32 = 0;

        for line in content.lines() {
            if let Some(val) = line.strip_prefix("Name:\t") {
                comm = val.trim().to_string();
            } else if let Some(val) = line.strip_prefix("State:\t") {
                state = val.chars().next().unwrap_or(' ');
            } else if let Some(val) = line.strip_prefix("PPid:\t") {
                ppid = val.trim().parse().unwrap_or(0);
            }
        }

        if state == 'Z' {
            zombies.push(ZombieProcess {
                pid,
                ppid,
                name: comm,
            });
        }
    }

    zombies
}

// ── Sysctl tuning values ─────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct SysctlTuning {
    pub swappiness: u64,
    pub vfs_cache_pressure: u64,
    pub dirty_ratio: u64,
    pub dirty_background_ratio: u64,
}

pub fn read_sysctl() -> SysctlTuning {
    let read_val = |path: &str| -> u64 {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    };

    SysctlTuning {
        swappiness: read_val("/proc/sys/vm/swappiness"),
        vfs_cache_pressure: read_val("/proc/sys/vm/vfs_cache_pressure"),
        dirty_ratio: read_val("/proc/sys/vm/dirty_ratio"),
        dirty_background_ratio: read_val("/proc/sys/vm/dirty_background_ratio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sys_mem_used_and_swap_saturate() {
        let m = SysMemInfo {
            total: 1000,
            free: 100,
            available: 400,
            buffers: 0,
            cached: 0,
            swap_total: 200,
            swap_free: 50,
            shmem: 0,
            slab: 0,
            s_reclaimable: 0,
            dirty: 0,
        };
        assert_eq!(m.used(), 600);
        assert_eq!(m.swap_used(), 150);

        // available > total must not underflow
        let m2 = SysMemInfo {
            available: 2000,
            ..m
        };
        assert_eq!(m2.used(), 0);
    }

    #[test]
    fn gpu_working_set_math() {
        let g = GpuMemInfo {
            vram_total: 8000,
            vram_used: 3000,
            gtt_total: 12000,
            gtt_used: 2000,
            vis_vram_total: 8000,
            vis_vram_used: 3000,
        };
        assert_eq!(g.vram_free(), 5000);
        assert_eq!(g.gtt_free(), 10000);
        assert_eq!(g.working_set_total(), 20000);
        assert_eq!(g.working_set_used(), 5000);
        assert_eq!(g.working_set_free(), 15000);
    }

    #[test]
    fn gpu_free_saturates_when_used_exceeds_total() {
        // Defensive: a stale used value larger than total must not underflow.
        let g = GpuMemInfo {
            vram_total: 100,
            vram_used: 200,
            gtt_total: 100,
            gtt_used: 200,
            vis_vram_total: 0,
            vis_vram_used: 0,
        };
        assert_eq!(g.vram_free(), 0);
        assert_eq!(g.gtt_free(), 0);
        assert_eq!(g.working_set_free(), 0);
    }

    #[test]
    fn zram_ratio_and_savings() {
        let z = ZramInfo {
            orig_data_size: 3000,
            compr_data_size: 1000,
            mem_used_total: 0,
            mem_limit: 0,
            max_used_total: 0,
            same_pages: 0,
            pages_compacted: 0,
            huge_pages: 0,
            huge_pages_since: 0,
            disksize: 0,
        };
        assert!((z.compression_ratio() - 3.0).abs() < 1e-9);
        assert_eq!(z.savings(), 2000);
    }

    #[test]
    fn zram_ratio_zero_when_no_compressed_data() {
        let z = ZramInfo {
            orig_data_size: 0,
            compr_data_size: 0,
            mem_used_total: 0,
            mem_limit: 0,
            max_used_total: 0,
            same_pages: 0,
            pages_compacted: 0,
            huge_pages: 0,
            huge_pages_since: 0,
            disksize: 0,
        };
        assert_eq!(z.compression_ratio(), 0.0);
        assert_eq!(z.savings(), 0);
    }

    #[test]
    fn parse_kib_field_units() {
        assert_eq!(parse_kib_field("0"), 0);
        assert_eq!(parse_kib_field("12 KiB"), 12 * 1024);
        assert_eq!(parse_kib_field("2 MiB"), 2 * 1024 * 1024);
        assert_eq!(parse_kib_field("1 GiB"), 1024 * 1024 * 1024);
        // unknown / missing unit falls back to the raw number
        assert_eq!(parse_kib_field("42 pages"), 42);
        assert_eq!(parse_kib_field("  7  "), 7);
        // empty / garbage must not panic
        assert_eq!(parse_kib_field(""), 0);
        assert_eq!(parse_kib_field("abc"), 0);
    }

    #[test]
    fn parse_mib_field_matches_kib_units() {
        // Both parsers honour the explicit unit suffix identically.
        assert_eq!(parse_mib_field("2 MiB"), 2 * 1024 * 1024);
        assert_eq!(parse_mib_field("512 KiB"), 512 * 1024);
        assert_eq!(parse_mib_field("3 GiB"), 3 * 1024 * 1024 * 1024);
    }

    #[test]
    fn process_gpu_total_sums_vram_and_gtt() {
        let p = ProcessGpuMem {
            pid: 1,
            name: "x".into(),
            vram_bytes: 100,
            gtt_bytes: 250,
        };
        assert_eq!(p.total(), 350);
    }
}
