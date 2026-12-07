# Native system diagnostics

A host → process → thread workbench on `feat/native-easter-eggs`. The Fcitx Space/Enter repair is already part of this branch; [its regression](../native-ime-regression.md) remains included.

## Visual direction

The overview uses compact instrument cards, cyan CPU and purple memory area charts, a logical-core heat map, and an evidence panel. Tables keep the same spacing and theme roles as the Code Modern workbench. Charts are native egui/wgpu geometry: no browser, chart runtime or new dependency. History gaps remain gaps, hovering reveals actual sample values and relative times, and the main CPU/memory plots use a fixed 0–100% scale.

The hierarchy is inspired by [btop's resource panels and selected-process view](https://github.com/aristocratos/btop), and [Netdata's process drill-down](https://learn.netdata.cloud/docs/live-view/processes). The native widgets and drawing code are original; no third-party UI assets or source are copied.

![Dark overview](system-overview-dark.png)

![Selected process and threads](system-threads-dark.png)

![Light overview](system-overview-light.png)

## Use

Open **系统诊断** from the activity bar's CPU icon, the monitoring panel's CPU button, or the command palette. An active shared SSH session selects that host; the host selector can return to the local machine. Independent SFTP connections are excluded because they cannot execute host probes.

- CPU and memory trends, load, available memory, cache, swap, PSI, process states and thread counts appear together.
- Sort by CPU, RSS or thread count; filter by name/PID/PPID or the CPU, memory, blocked and zombie presets. `Ctrl+F` searches and Enter opens the first matching process. Clicking a row opens the same detail.
- The selected process adds its CPU/RSS history, anonymous/file-backed memory, swap, disk I/O rate, descriptor count/soft limit, and threads sorted by interval CPU with state and wait channel. Thread RSS is not summed: threads share process memory.
- A process or thread can become an existing **read-only continuous monitor**. Its CPU also uses interval counters on Linux; the monitor panel offers separate CPU/RSS/thread metric graphs.
- Pause freezes sampling and keeps previous history; resume establishes a new CPU baseline. Intervals are 2, 5 or 10 seconds. Copy exports a timestamped host-scoped snapshot, evidence, suggestions, top CPU processes and selected hot threads. Process names and PIDs are included only on explicit copy.

## Evidence, not automatic remediation

Each clue includes measurements and an inspection action. Rules currently cover:

| Clue | Evidence | Inspect |
| --- | --- | --- |
| Sustained CPU load | Last 3 host samples ≥85% | CPU-ranked processes, then threads |
| Single-core hotspot | A core ≥90%, total host CPU <60% | CPU ranking and hot TIDs |
| I/O waits | CPU I/O wait ≥10% or I/O `some avg10` PSI ≥5% | D-state processes and wait channels |
| Low available memory | Available memory ≤10%; urgency considers swap-out or memory PSI | RSS-ranked processes and anonymous memory |
| Zombies | Z-state processes | Process/parent PID and child reaping |
| High thread count | A process has at least 512 threads | Thread-ranked processes and pool growth |
| Descriptor limit | Selected process uses at least 80% of its soft limit | Files/connections and workload peak |
| Growing RSS | Selected process's last 8 samples rise monotonically by ≥64 MiB and >20% | Anonymous memory and a subsequent heap/profile investigation |

Existing swap use or file cache alone is not a memory-leak signal. Sleeping/futex-waiting threads alone are not a deadlock signal. I/O wait does not identify a faulty disk by itself. The panel provides evidence and a next inspection step; it does not kill a process, alter a host, or assert an application-level root cause.

The metric definitions follow the Linux kernel's [proc documentation](https://docs.kernel.org/filesystems/proc.html) and [PSI documentation](https://docs.kernel.org/accounting/psi.html). CPU 100% means one logical core for processes/threads; host CPU is normalized across all cores. `MemAvailable` drives used-memory calculations. Unreadable optional data is unavailable, and the first interval sample is unknown rather than a fabricated zero.

## Collection and overhead

One background worker services the open window. Closing or pausing parks it; host changes invalidate in-flight publication so an old host cannot populate the new host's view. The UI clones an `Arc` snapshot and paints without holding its mutex. Ordinary frames request pending monitor IDs without copying full histories, and the persistent monitor view caches its series snapshot for 500 ms.

Linux probes use shell builtins for each `/proc/PID/stat` rather than launching a program per PID. CPU rates use cumulative counters, the host's uptime and actual `CLK_TCK`; SSH latency does not become part of the denominator. `(PID, start ticks)` identifies processes and threads, and selected-process identities are checked before/after reading details. No software is installed on an SSH host.

The response is capped at 2 MiB, processes at 5000, visible logical-core counters at 512, selected-process threads at 1024, descriptor enumeration at 16,385 (then shown as a lower bound), and each trend at 60 points. Histories track at most the top 32 CPU processes plus the selection. Truncation is explicit. Data is limited to the current account's permissions. Linux provides full diagnostics; local Windows/macOS and POSIX hosts without `/proc` retain the basic process list with an explicit capability note. Remote collection failures keep the last successful snapshot and mark it stale.

## Validation

Parser/rate tests cover real Linux `/proc`, names with spaces/parentheses, CPU interval math and guest accounting, counter reset/PID reuse, core hotplug, thread identity, missing/hostile data, bounded histories, cache/swap false positives and evidence targeting. Chart tests cover gaps, signed fields and extreme numeric values. Copy/locate tests preserve host and selected thread identity.

`test-system-monitor.py` opens the real native window in an isolated Xvfb/Openbox desktop with a bounded test process and three waiting threads. It exercises search, process/thread details, clipboard export, pause/resume, dark/light themes and minimum sizing. Review screenshots filter to the test process; unfiltered first frames stay local. It never connects to a real asset. The existing Fcitx fixture verifies that the terminal input repair remains effective.

```bash
python3 omniterm-native/scripts/test-system-monitor.py \
  --binary /path/to/omniterm-app --xvfb /path/to/Xvfb \
  --wm /path/to/openbox --wm-config /path/to/openbox/rc.xml \
  --output /tmp/omniterm-monitor-check
```

Validated on Linux X11: 189 native tests passed (12 dedicated-service fixtures ignored), release build and all-targets clippy with warnings denied passed. The actual native GUI fixture and the private D-Bus/Fcitx 4 fixture both passed against the final build. Real remote assets and Windows/macOS GUI behavior were not exercised in this validation.
