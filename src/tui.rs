use crate::analysis::*;
use crate::collectors::*;
use anyhow::Result;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, Paragraph, Row, Table},
    Frame, Terminal,
};
use std::io::stdout;
use std::time::{Duration, Instant};

// Phosphor green palette
const GREEN_BRIGHT: Color = Color::Rgb(0, 255, 200);
const GREEN_MID: Color = Color::Rgb(0, 200, 156);
const GREEN_DIM: Color = Color::Rgb(0, 128, 100);
const GREEN_DARK: Color = Color::Rgb(0, 50, 40);
const BG: Color = Color::Rgb(8, 12, 8);
const YELLOW: Color = Color::Rgb(200, 200, 0);
const RED: Color = Color::Rgb(255, 60, 60);
const ORANGE: Color = Color::Rgb(255, 140, 0);

fn pressure_color(level: &str) -> Color {
    match level {
        "ok" => GREEN_BRIGHT,
        "moderate" => YELLOW,
        "high" => ORANGE,
        "critical" => RED,
        _ => GREEN_MID,
    }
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

fn pct(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 / total as f64
    }
}

fn ratio_label(used: u64, total: u64) -> String {
    format!("{} / {}", fmt_bytes(used), fmt_bytes(total))
}

struct AppState {
    sys_mem: SysMemInfo,
    gpu_mem: GpuMemInfo,
    zram: ZramInfo,
    sysctl: SysctlTuning,
    sys_pressure: PressureLevel,
    gpu_pressure: PressureLevel,
    zram_efficiency: String,
    model_fits: Vec<ModelFit>,
    top_sys: Vec<ProcessSysMem>,
    top_gpu: Vec<ProcessGpuMem>,
    zombies: Vec<ZombieProcess>,
    tick: u64,
}

impl AppState {
    fn refresh(&mut self) {
        if let Ok(m) = read_meminfo() {
            self.sys_pressure = assess_sys_pressure(&m);
            self.sys_mem = m;
        }
        if let Ok(g) = read_gpu_mem() {
            self.gpu_pressure = assess_gpu_pressure(&g);
            self.model_fits = check_model_fits(&g);
            self.gpu_mem = g;
        }
        if let Ok(z) = read_zram() {
            self.zram_efficiency = assess_zram(&z);
            self.zram = z;
        }
        self.sysctl = read_sysctl();
        // Only refresh process lists every 5 ticks (5 seconds) — they're expensive
        if self.tick.is_multiple_of(5) {
            self.top_sys = read_top_processes(10);
            self.top_gpu = read_process_gpu_mem();
            self.zombies = find_zombies();
        }
        self.tick += 1;
    }
}

pub fn run_tui() -> Result<()> {
    // Install panic hook BEFORE entering raw mode so a panic always restores the terminal
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        original_hook(info);
    }));

    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;

    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;

    let sys_mem = read_meminfo()?;
    let gpu_mem = read_gpu_mem()?;
    let zram = read_zram()?;
    let sysctl = read_sysctl();
    let sys_pressure = assess_sys_pressure(&sys_mem);
    let gpu_pressure = assess_gpu_pressure(&gpu_mem);
    let zram_efficiency = assess_zram(&zram);
    let model_fits = check_model_fits(&gpu_mem);
    let top_sys = read_top_processes(10);
    let top_gpu = read_process_gpu_mem();
    let zombies = find_zombies();

    let mut state = AppState {
        sys_mem,
        gpu_mem,
        zram,
        sysctl,
        sys_pressure,
        gpu_pressure,
        zram_efficiency,
        model_fits,
        top_sys,
        top_gpu,
        zombies,
        tick: 0,
    };

    let tick_rate = Duration::from_secs(1);
    let mut last_tick = Instant::now();

    loop {
        terminal.draw(|f| draw_dashboard(f, &state))?;

        let timeout = tick_rate.saturating_sub(last_tick.elapsed());
        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Char('r') => state.refresh(),
                        _ => {}
                    }
                }
            }
        }

        if last_tick.elapsed() >= tick_rate {
            state.refresh();
            last_tick = Instant::now();
        }
    }

    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;
    Ok(())
}

fn draw_dashboard(f: &mut Frame, state: &AppState) {
    let size = f.area();

    // Main vertical split: top overview + bottom details
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Title bar
            Constraint::Length(9), // Memory gauges
            Constraint::Length(8), // ZRAM + sysctl + model fit
            Constraint::Min(8),    // Process tables
            Constraint::Length(1), // Status bar
        ])
        .split(size);

    draw_title(f, main_chunks[0], state);
    draw_gauges(f, main_chunks[1], state);
    draw_middle(f, main_chunks[2], state);
    draw_processes(f, main_chunks[3], state);
    draw_status_bar(f, main_chunks[4], state);
}

fn draw_title(f: &mut Frame, area: Rect, state: &AppState) {
    let sys_color = pressure_color(&state.sys_pressure.level);
    let gpu_color = pressure_color(&state.gpu_pressure.level);
    let sys_label = state.sys_pressure.level.to_uppercase();
    let gpu_label = state.gpu_pressure.level.to_uppercase();

    let title = Line::from(vec![
        Span::styled(
            " MEM-DIET ",
            Style::default()
                .fg(GREEN_BRIGHT)
                .bg(GREEN_DARK)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(" UMA Memory Optimizer ", Style::default().fg(GREEN_DIM)),
        Span::raw("  "),
        Span::styled("SYS:", Style::default().fg(GREEN_DIM)),
        Span::styled(
            sys_label,
            Style::default().fg(sys_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled("GPU:", Style::default().fg(GREEN_DIM)),
        Span::styled(
            gpu_label,
            Style::default().fg(gpu_color).add_modifier(Modifier::BOLD),
        ),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    let p = Paragraph::new(title).block(block);
    f.render_widget(p, area);
}

fn draw_gauges(f: &mut Frame, area: Rect, state: &AppState) {
    let block = Block::default()
        .title(Span::styled(
            " Memory ",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let gauge_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // RAM
            Constraint::Length(1), // RAM detail
            Constraint::Length(1), // VRAM
            Constraint::Length(1), // GTT
            Constraint::Length(1), // Working set
            Constraint::Length(1), // Swap
            Constraint::Min(0),
        ])
        .split(inner);

    let mem = &state.sys_mem;
    let gpu = &state.gpu_mem;

    // System RAM gauge
    let ram_used = mem.used();
    let ram_ratio = pct(ram_used, mem.total);
    let ram_gauge = Gauge::default()
        .gauge_style(Style::default().fg(gauge_color(ram_ratio)).bg(GREEN_DARK))
        .ratio(ram_ratio.min(1.0))
        .label(format!(
            "RAM  {} ({:.0}%)",
            ratio_label(ram_used, mem.total),
            ram_ratio * 100.0
        ));
    f.render_widget(ram_gauge, gauge_layout[0]);

    // RAM detail line
    let detail = Line::from(vec![
        Span::styled("  buf:", Style::default().fg(GREEN_DIM)),
        Span::styled(fmt_bytes(mem.buffers), Style::default().fg(GREEN_MID)),
        Span::styled("  cache:", Style::default().fg(GREEN_DIM)),
        Span::styled(fmt_bytes(mem.cached), Style::default().fg(GREEN_MID)),
        Span::styled("  avail:", Style::default().fg(GREEN_DIM)),
        Span::styled(fmt_bytes(mem.available), Style::default().fg(GREEN_BRIGHT)),
        Span::styled("  shmem:", Style::default().fg(GREEN_DIM)),
        Span::styled(fmt_bytes(mem.shmem), Style::default().fg(GREEN_MID)),
        Span::styled("  slab:", Style::default().fg(GREEN_DIM)),
        Span::styled(fmt_bytes(mem.slab), Style::default().fg(GREEN_MID)),
    ]);
    f.render_widget(
        Paragraph::new(detail).style(Style::default().bg(BG)),
        gauge_layout[1],
    );

    // VRAM gauge
    let vram_ratio = pct(gpu.vram_used, gpu.vram_total);
    let vram_gauge = Gauge::default()
        .gauge_style(Style::default().fg(gauge_color(vram_ratio)).bg(GREEN_DARK))
        .ratio(vram_ratio.min(1.0))
        .label(format!(
            "VRAM {} ({:.0}%)",
            ratio_label(gpu.vram_used, gpu.vram_total),
            vram_ratio * 100.0
        ));
    f.render_widget(vram_gauge, gauge_layout[2]);

    // GTT gauge
    let gtt_ratio = pct(gpu.gtt_used, gpu.gtt_total);
    let gtt_gauge = Gauge::default()
        .gauge_style(Style::default().fg(gauge_color(gtt_ratio)).bg(GREEN_DARK))
        .ratio(gtt_ratio.min(1.0))
        .label(format!(
            "GTT  {} ({:.0}%)",
            ratio_label(gpu.gtt_used, gpu.gtt_total),
            gtt_ratio * 100.0
        ));
    f.render_widget(gtt_gauge, gauge_layout[3]);

    // Working set gauge
    let ws_ratio = pct(gpu.working_set_used(), gpu.working_set_total());
    let ws_gauge = Gauge::default()
        .gauge_style(Style::default().fg(gauge_color(ws_ratio)).bg(GREEN_DARK))
        .ratio(ws_ratio.min(1.0))
        .label(format!(
            "W.S. {} ({:.0}%)",
            ratio_label(gpu.working_set_used(), gpu.working_set_total()),
            ws_ratio * 100.0
        ));
    f.render_widget(ws_gauge, gauge_layout[4]);

    // Swap gauge
    let swap_ratio = pct(mem.swap_used(), mem.swap_total);
    let swap_gauge = Gauge::default()
        .gauge_style(Style::default().fg(gauge_color(swap_ratio)).bg(GREEN_DARK))
        .ratio(swap_ratio.min(1.0))
        .label(format!(
            "SWAP {} ({:.0}%)",
            ratio_label(mem.swap_used(), mem.swap_total),
            swap_ratio * 100.0
        ));
    f.render_widget(swap_gauge, gauge_layout[5]);
}

fn draw_middle(f: &mut Frame, area: Rect, state: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(40), // ZRAM + sysctl
            Constraint::Percentage(60), // Model fit table
        ])
        .split(area);

    // Left: ZRAM + sysctl
    let left_block = Block::default()
        .title(Span::styled(
            " ZRAM / Tuning ",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    let zram = &state.zram;
    let sysctl = &state.sysctl;
    let lines = vec![
        Line::from(vec![
            Span::styled(" ratio: ", Style::default().fg(GREEN_DIM)),
            Span::styled(
                format!("{:.1}x", zram.compression_ratio()),
                Style::default().fg(GREEN_BRIGHT),
            ),
            Span::styled(
                format!(
                    "  ({} -> {})",
                    fmt_bytes(zram.orig_data_size),
                    fmt_bytes(zram.compr_data_size)
                ),
                Style::default().fg(GREEN_DIM),
            ),
        ]),
        Line::from(vec![
            Span::styled(" disk:  ", Style::default().fg(GREEN_DIM)),
            Span::styled(fmt_bytes(zram.disksize), Style::default().fg(GREEN_MID)),
            Span::styled("  mem_used: ", Style::default().fg(GREEN_DIM)),
            Span::styled(
                fmt_bytes(zram.mem_used_total),
                Style::default().fg(GREEN_MID),
            ),
        ]),
        Line::from(vec![
            Span::styled(" ", Style::default().fg(GREEN_DIM)),
            Span::styled(&state.zram_efficiency, Style::default().fg(GREEN_MID)),
        ]),
        Line::from(Span::raw("")),
        Line::from(vec![
            Span::styled(" swappiness=", Style::default().fg(GREEN_DIM)),
            Span::styled(
                sysctl.swappiness.to_string(),
                Style::default().fg(GREEN_BRIGHT),
            ),
            Span::styled("  vfs_cache_pressure=", Style::default().fg(GREEN_DIM)),
            Span::styled(
                sysctl.vfs_cache_pressure.to_string(),
                Style::default().fg(GREEN_BRIGHT),
            ),
        ]),
        Line::from(vec![
            Span::styled(" dirty_ratio=", Style::default().fg(GREEN_DIM)),
            Span::styled(
                sysctl.dirty_ratio.to_string(),
                Style::default().fg(GREEN_MID),
            ),
            Span::styled("  dirty_bg=", Style::default().fg(GREEN_DIM)),
            Span::styled(
                sysctl.dirty_background_ratio.to_string(),
                Style::default().fg(GREEN_MID),
            ),
        ]),
    ];

    let p = Paragraph::new(lines).block(left_block);
    f.render_widget(p, chunks[0]);

    // Right: Model fit
    let right_block = Block::default()
        .title(Span::styled(
            " Model Headroom ",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    let header = Row::new(vec!["Model", "Size", "VRAM", "W.S."]).style(
        Style::default()
            .fg(GREEN_BRIGHT)
            .add_modifier(Modifier::BOLD),
    );

    let rows: Vec<Row> = state
        .model_fits
        .iter()
        .map(|m| {
            let vram_icon = if m.fits_vram_only { " Y " } else { " - " };
            let ws_icon = if m.fits { " Y " } else { " - " };
            let style = if m.fits {
                Style::default().fg(GREEN_MID)
            } else {
                Style::default().fg(GREEN_DARK)
            };
            Row::new(vec![
                m.name.clone(),
                fmt_bytes(m.size_bytes),
                vram_icon.to_string(),
                ws_icon.to_string(),
            ])
            .style(style)
        })
        .collect();

    let widths = [
        Constraint::Min(24),
        Constraint::Length(10),
        Constraint::Length(5),
        Constraint::Length(5),
    ];

    let table = Table::new(rows, widths).header(header).block(right_block);

    f.render_widget(table, chunks[1]);
}

fn draw_processes(f: &mut Frame, area: Rect, state: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    // Left: System process table
    let sys_block = Block::default()
        .title(Span::styled(
            " Top Processes (RSS) ",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    let sys_header = Row::new(vec!["PID", "Name", "RSS", "VMS", "St"]).style(
        Style::default()
            .fg(GREEN_BRIGHT)
            .add_modifier(Modifier::BOLD),
    );

    let sys_rows: Vec<Row> = state
        .top_sys
        .iter()
        .map(|p| {
            let color = if p.state == 'Z' { RED } else { GREEN_MID };
            Row::new(vec![
                p.pid.to_string(),
                truncate_str(&p.name, 18),
                fmt_bytes(p.rss_bytes),
                fmt_bytes(p.vms_bytes),
                p.state.to_string(),
            ])
            .style(Style::default().fg(color))
        })
        .collect();

    let sys_widths = [
        Constraint::Length(7),
        Constraint::Min(12),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(3),
    ];

    let sys_table = Table::new(sys_rows, sys_widths)
        .header(sys_header)
        .block(sys_block);

    f.render_widget(sys_table, chunks[0]);

    // Right: GPU process table
    let gpu_block = Block::default()
        .title(Span::styled(
            format!(
                " GPU Processes ({}) ",
                if state.top_gpu.is_empty() {
                    "none"
                } else {
                    "VRAM+GTT"
                }
            ),
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(GREEN_DARK))
        .style(Style::default().bg(BG));

    if state.top_gpu.is_empty() {
        let msg = Paragraph::new(Line::from(Span::styled(
            " No GPU-using processes detected",
            Style::default().fg(GREEN_DIM),
        )))
        .block(gpu_block);
        f.render_widget(msg, chunks[1]);
    } else {
        let gpu_header = Row::new(vec!["PID", "Name", "VRAM", "GTT"]).style(
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        );

        let gpu_rows: Vec<Row> = state
            .top_gpu
            .iter()
            .take(10)
            .map(|p| {
                Row::new(vec![
                    p.pid.to_string(),
                    truncate_str(&p.name, 16),
                    fmt_bytes(p.vram_bytes),
                    fmt_bytes(p.gtt_bytes),
                ])
                .style(Style::default().fg(GREEN_MID))
            })
            .collect();

        let gpu_widths = [
            Constraint::Length(7),
            Constraint::Min(10),
            Constraint::Length(10),
            Constraint::Length(10),
        ];

        let gpu_table = Table::new(gpu_rows, gpu_widths)
            .header(gpu_header)
            .block(gpu_block);

        f.render_widget(gpu_table, chunks[1]);
    }
}

fn draw_status_bar(f: &mut Frame, area: Rect, state: &AppState) {
    let zombie_msg = if state.zombies.is_empty() {
        String::new()
    } else {
        format!("  {} zombies!", state.zombies.len())
    };

    let line = Line::from(vec![
        Span::styled(
            " q",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("=quit ", Style::default().fg(GREEN_DIM)),
        Span::styled(
            "r",
            Style::default()
                .fg(GREEN_BRIGHT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("=refresh ", Style::default().fg(GREEN_DIM)),
        Span::styled(
            format!(" tick #{}", state.tick),
            Style::default().fg(GREEN_DARK),
        ),
        Span::styled(zombie_msg, Style::default().fg(RED)),
    ]);

    let p = Paragraph::new(line).style(Style::default().bg(BG));
    f.render_widget(p, area);
}

fn gauge_color(ratio: f64) -> Color {
    if ratio < 0.5 {
        GREEN_BRIGHT
    } else if ratio < 0.75 {
        YELLOW
    } else if ratio < 0.9 {
        ORANGE
    } else {
        RED
    }
}

fn truncate_str(s: &str, max: usize) -> String {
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
