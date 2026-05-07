# mem-diet

UMA memory optimizer for AMD APUs -- interactive TUI dashboard, one-shot reports, and automated memory reclamation.

## Features

- **TUI mode** (default): live dashboard with RAM, swap, ZRAM, GPU VRAM/GTT gauges and pressure indicators
- **Report mode**: one-shot memory analysis printed to stdout, with optional JSON output
- **Optimize mode**: drops caches, tunes sysctl parameters, with dry-run and interactive sudo confirmation
- Reads directly from /proc/meminfo, sysfs, and ZRAM stats
- Memory pressure classification (ok / moderate / high / critical)
- Phosphor-green terminal palette

## Install

```
cargo build --release
```

## Usage

```
mem-diet                 # interactive TUI dashboard
mem-diet --report        # one-shot text report
mem-diet --report --json # one-shot JSON report
mem-diet --optimize      # run memory reclamation (prompts for sudo)
mem-diet --optimize --dry-run  # show what would be done without changes
```

## Keybindings (TUI mode)

| Key   | Action |
|-------|--------|
| `q`   | Quit   |
| `Esc` | Quit   |

---

Built with Rust + ratatui.
