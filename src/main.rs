mod analysis;
mod collectors;
mod optimize;
mod report;
mod tui;

use clap::Parser;

#[derive(Parser)]
#[command(
    name = "mem-diet",
    about = "UMA memory optimizer for GPD Pocket 4 (AMD Ryzen AI 9 HX 370)",
    version,
    long_about = "Real-time monitoring, analysis, and optimization of system RAM, GPU VRAM/GTT,\n\
                  and ZRAM on Unified Memory Architecture APUs.\n\n\
                  Default mode: interactive TUI dashboard.\n\
                  Use --report for one-shot analysis, --optimize to reclaim memory."
)]
struct Cli {
    /// One-shot memory analysis report (no TUI)
    #[arg(short, long)]
    report: bool,

    /// Output report as JSON (implies --report)
    #[arg(short, long)]
    json: bool,

    /// Run memory optimizations (drop caches, sysctl tuning)
    #[arg(short, long)]
    optimize: bool,

    /// Dry run — show what would be done without making changes (use with --optimize)
    #[arg(short, long)]
    dry_run: bool,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    if cli.optimize {
        optimize::run_optimize(cli.dry_run)?;
    } else if cli.report || cli.json {
        report::print_report(cli.json)?;
    } else {
        tui::run_tui()?;
    }

    Ok(())
}
