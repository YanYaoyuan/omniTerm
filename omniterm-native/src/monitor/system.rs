// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! Bounded, read-only /proc snapshots and interval rates. No remote installation.
use std::collections::{HashMap, VecDeque};

pub const MAX_PROCESSES: usize = 5000;
pub const MAX_THREADS: usize = 1024;
pub const HISTORY: usize = 60;
pub const TRACKED: usize = 32;

/// This script travels inside a single-quoted `sh -c` argument; use no single quotes.
/// /proc reads use shell builtins, rather than spawning a command for every PID.
pub fn script(selected: Option<(u64, u64)>) -> String {
    let mut script = r#"export LC_ALL=C
if [ ! -r /proc/stat ]; then echo @@unsupported; uname -s; exit 0; fi
echo @@clock
getconf CLK_TCK
getconf PAGESIZE
echo @@uptime
cat /proc/uptime
echo @@cpu
cat /proc/stat
echo @@memory
cat /proc/meminfo
echo @@load
cat /proc/loadavg
echo @@vm
cat /proc/vmstat
for category in cpu memory io; do
 echo @@pressure_$category
 if [ -r /proc/pressure/$category ]; then cat /proc/pressure/$category; fi
done
echo @@processes
count=0
for dir in /proc/[0-9]*; do
 if IFS= read -r record < "$dir/stat" 2>/dev/null; then printf "%s\n" "$record"; count=$((count + 1)); fi
 if [ "$count" -ge 5000 ]; then echo @@truncated; break; fi
done
"#.to_string();
    if let Some((pid, start)) = selected.filter(|(pid, _)| *pid > 0) {
        // Both numbers are typed integers, never text from the host or a command field.
        script.push_str(&format!(
            r#"echo @@selected
printf "%s %s\n" {pid} {start}
echo @@selectedstat
if IFS= read -r record < /proc/{pid}/stat 2>/dev/null; then printf "%s\n" "$record"; fi
echo @@status
if [ -r /proc/{pid}/status ]; then cat /proc/{pid}/status; fi
echo @@io
if [ -r /proc/{pid}/io ]; then cat /proc/{pid}/io; fi
echo @@fds
if [ -r /proc/{pid}/fd ] && [ -x /proc/{pid}/fd ] && command -v find >/dev/null 2>&1; then
 count=$(find /proc/{pid}/fd -mindepth 1 -maxdepth 1 -print 2>/dev/null | head -n 16385 | wc -l)
 echo "$count"
 if [ "$count" -ge 16385 ]; then echo @@fdtruncated; fi
fi
echo @@limits
if [ -r /proc/{pid}/limits ]; then cat /proc/{pid}/limits; fi
echo @@threads
count=0
for task in /proc/{pid}/task/[0-9]*; do
 if IFS= read -r record < "$task/stat" 2>/dev/null; then
  printf "%s\n" "$record"
  wait_channel=""
  if [ -r "$task/wchan" ]; then IFS= read -r wait_channel < "$task/wchan" || :; fi
  printf "wait %s %s\n" "${{task##*/}}" "$wait_channel"
  count=$((count + 1))
 fi
 if [ "$count" -ge 1024 ]; then echo @@threadtruncated; break; fi
done
echo @@selectedendstat
if IFS= read -r record < /proc/{pid}/stat 2>/dev/null; then printf "%s\n" "$record"; fi
"#
        ));
    }
    script.push_str("echo @@complete\n");
    script
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Identity {
    pub pid: u64,
    pub start: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Task {
    pub id: Identity,
    pub parent: u64,
    pub name: String,
    pub state: char,
    pub ticks: u64,
    pub rss: u64,
    pub threads: u64,
    pub cpu: Option<f64>,
    pub wait: String,
}

fn finite(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}
fn counter(text: &str) -> Option<u64> {
    text.parse().ok()
}

/// The command may contain spaces and parentheses. Field numbers begin after its LAST `)`.
fn task(line: &str, page_size: u64) -> Option<Task> {
    let open = line.find('(')?;
    let close = line.rfind(") ")?;
    if close <= open {
        return None;
    }
    let pid = counter(line[..open].trim())?;
    let f: Vec<&str> = line[close + 2..].split_whitespace().collect();
    if f.len() < 22 {
        return None;
    }
    let ticks = counter(f[11])?.checked_add(counter(f[12])?)?;
    Some(Task {
        id: Identity {
            pid,
            start: counter(f[19])?,
        },
        parent: counter(f[1])?,
        name: line[open + 1..close]
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect(),
        state: f[0].chars().next()?,
        ticks,
        rss: counter(f[21])?.checked_mul(page_size)?,
        threads: counter(f[17])?,
        ..Default::default()
    })
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub index: u32,
    pub busy: u64,
    pub total: u64,
    pub wait: u64,
}
impl Cpu {
    fn parse(line: &str) -> Option<Self> {
        let values: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .take(8)
            .map(counter)
            .collect::<Option<_>>()?;
        if values.len() < 4 {
            return None;
        }
        let total = values.iter().try_fold(0u64, |sum, v| sum.checked_add(*v))?;
        let wait = values.get(4).copied().unwrap_or(0);
        Some(Self {
            index: line
                .split_whitespace()
                .next()?
                .strip_prefix("cpu")?
                .parse()
                .unwrap_or(u32::MAX),
            total,
            busy: total.checked_sub(values[3])?.checked_sub(wait)?,
            wait,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Detail {
    pub id: Identity,
    pub threads: Vec<Task>,
    pub threads_truncated: bool,
    pub anonymous: Option<u64>,
    pub file_backed: Option<u64>,
    pub swap: Option<u64>,
    pub fds: Option<u64>,
    pub fds_lower_bound: bool,
    pub fd_limit: Option<u64>,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
    pub read_rate: Option<f64>,
    pub write_rate: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub uptime: f64,
    pub clock: f64,
    pub total_memory: u64,
    pub available_memory: u64,
    pub cached_memory: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub swap_out: Option<u64>,
    pub swap_rate: Option<f64>,
    pub load: [f64; 3],
    pub pressure: [Option<f64>; 3],
    pub cpu: Option<f64>,
    pub io_wait: Option<f64>,
    pub per_core: Vec<(u32, Option<f64>)>,
    pub cpu_counters: Vec<Cpu>,
    pub tasks: Vec<Task>,
    pub truncated: bool,
    pub detail: Option<Detail>,
    pub interval: Option<f64>,
}

impl Sample {
    pub fn memory_percent(&self) -> f64 {
        if self.total_memory > 0 {
            100.0 * self.total_memory.saturating_sub(self.available_memory) as f64
                / self.total_memory as f64
        } else {
            0.0
        }
    }
}

pub fn parse(output: &str) -> Result<Sample, String> {
    if output.len() > 2 << 20 {
        return Err("采样输出超过 2 MiB，已拒绝。".into());
    }
    let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut section = "";
    for line in output.lines() {
        if let Some(marker) = line.strip_prefix("@@") {
            section = marker;
            sections.entry(marker).or_default();
        } else {
            sections.entry(section).or_default().push(line);
        }
    }
    if sections.contains_key("unsupported") {
        return Err("此诊断面板需要 Linux /proc；可使用现有进程监视和只读监控。".into());
    }
    if !sections.contains_key("complete") {
        return Err("采样未完成；保留上次成功数据。".into());
    }
    let lines = |name| sections.get(name).map(Vec::as_slice).unwrap_or(&[]);
    let clock = lines("clock");
    let hz = clock
        .first()
        .and_then(|v| finite(v))
        .filter(|v| *v > 0.0)
        .ok_or("无法读取 CPU 时钟频率。")?;
    let page = clock
        .get(1)
        .and_then(|v| counter(v))
        .filter(|v| *v > 0)
        .ok_or("无法读取页大小。")?;
    let uptime = lines("uptime")
        .first()
        .and_then(|v| v.split_whitespace().next())
        .and_then(finite)
        .ok_or("无法读取采样时间。")?;
    let mut sample = Sample {
        uptime,
        clock: hz,
        truncated: sections.contains_key("truncated"),
        ..Default::default()
    };
    for line in lines("cpu") {
        let name = line.split_whitespace().next().unwrap_or_default();
        if name == "cpu"
            || name
                .strip_prefix("cpu")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        {
            if let Some(cpu) = Cpu::parse(line) {
                sample.cpu_counters.push(cpu);
            }
            if sample.cpu_counters.len() >= 513 {
                break;
            }
        }
    }
    if sample
        .cpu_counters
        .first()
        .is_none_or(|cpu| cpu.index != u32::MAX)
    {
        return Err("CPU 计数器不可用。".into());
    }
    let mut mem = HashMap::new();
    for line in lines("memory") {
        if let Some((name, value)) = line.split_once(':')
            && let Some(value) = value
                .split_whitespace()
                .next()
                .and_then(counter)
                .and_then(|v| v.checked_mul(1024))
        {
            mem.insert(name, value);
        }
    }
    sample.total_memory = *mem
        .get("MemTotal")
        .filter(|v| **v > 0)
        .ok_or("内存总量不可用。")?;
    sample.available_memory = *mem
        .get("MemAvailable")
        .ok_or("MemAvailable 不可用，无法可靠判断内存压力。")?;
    sample.available_memory = sample.available_memory.min(sample.total_memory);
    sample.cached_memory = mem
        .get("Cached")
        .copied()
        .unwrap_or(0)
        .saturating_add(mem.get("SReclaimable").copied().unwrap_or(0));
    sample.swap_total = mem.get("SwapTotal").copied().unwrap_or(0);
    sample.swap_used = sample
        .swap_total
        .saturating_sub(mem.get("SwapFree").copied().unwrap_or(sample.swap_total));
    if let Some(line) = lines("load").first() {
        for (i, value) in line.split_whitespace().take(3).enumerate() {
            sample.load[i] = finite(value).unwrap_or(0.0);
        }
    }
    sample.swap_out = lines("vm")
        .iter()
        .find_map(|line| line.strip_prefix("pswpout ").and_then(counter));
    for (i, category) in ["pressure_cpu", "pressure_memory", "pressure_io"]
        .iter()
        .enumerate()
    {
        sample.pressure[i] = lines(category)
            .iter()
            .find(|line| line.starts_with("some "))
            .and_then(|line| {
                line.split_whitespace()
                    .find_map(|field| field.strip_prefix("avg10=").and_then(finite))
            })
            .filter(|v| *v <= 100.0);
    }
    sample.tasks = lines("processes")
        .iter()
        .filter_map(|line| task(line, page))
        .take(MAX_PROCESSES)
        .collect();
    if let Some(line) = lines("selected").first() {
        let mut fields = line.split_whitespace();
        if let (Some(pid), Some(start)) = (
            fields.next().and_then(counter),
            fields.next().and_then(counter),
        ) {
            let id = Identity { pid, start };
            // Never attribute a reused PID's threads/memory to the selected old process.
            let start_id = lines("selectedstat")
                .first()
                .and_then(|line| task(line, page))
                .map(|task| task.id);
            let end_id = lines("selectedendstat")
                .first()
                .and_then(|line| task(line, page))
                .map(|task| task.id);
            if start_id == Some(id)
                && end_id == Some(id)
                && sample.tasks.iter().any(|task| task.id == id)
            {
                let mut detail = Detail {
                    id,
                    threads_truncated: sections.contains_key("threadtruncated"),
                    ..Default::default()
                };
                let mut waits = HashMap::new();
                for line in lines("threads") {
                    if let Some(rest) = line.strip_prefix("wait ") {
                        if let Some((tid, name)) = rest.split_once(' ')
                            && let Some(tid) = counter(tid)
                        {
                            waits.insert(
                                tid,
                                name.chars()
                                    .filter(|c| !c.is_control())
                                    .take(80)
                                    .collect::<String>(),
                            );
                        }
                    } else if detail.threads.len() < MAX_THREADS
                        && let Some(thread) = task(line, page)
                    {
                        detail.threads.push(thread);
                    }
                }
                for thread in &mut detail.threads {
                    thread.wait = waits.remove(&thread.id.pid).unwrap_or_default();
                }
                for line in lines("status") {
                    if let Some((key, value)) = line.split_once(':') {
                        let value = value
                            .split_whitespace()
                            .next()
                            .and_then(counter)
                            .and_then(|v| v.checked_mul(1024));
                        match key {
                            "RssAnon" => detail.anonymous = value,
                            "RssFile" => detail.file_backed = value,
                            "VmSwap" => detail.swap = value,
                            _ => {}
                        }
                    }
                }
                detail.fds = lines("fds").first().and_then(|v| counter(v.trim()));
                detail.fds_lower_bound = sections.contains_key("fdtruncated");
                detail.fd_limit = lines("limits").iter().find_map(|line| {
                    line.strip_prefix("Max open files")
                        .and_then(|rest| rest.split_whitespace().next())
                        .and_then(counter)
                });
                for line in lines("io") {
                    if let Some((key, value)) = line.split_once(':') {
                        match key {
                            "read_bytes" => detail.read_bytes = counter(value.trim()),
                            "write_bytes" => detail.write_bytes = counter(value.trim()),
                            _ => {}
                        }
                    }
                }
                sample.detail = Some(detail);
            }
        }
    }
    Ok(sample)
}

fn percent(now: u64, before: u64, total: u64) -> Option<f64> {
    let delta = now.checked_sub(before)?;
    (total > 0).then(|| (100.0 * delta as f64 / total as f64).clamp(0.0, 100.0))
}
fn rate(now: Option<u64>, before: Option<u64>, elapsed: f64) -> Option<f64> {
    Some(now?.checked_sub(before?)? as f64 / elapsed)
}

#[derive(Default)]
pub struct Tracker {
    previous: Option<Sample>,
}
impl Tracker {
    pub fn next(&mut self, mut sample: Sample) -> Sample {
        if let Some(before) = &self.previous {
            let elapsed = sample.uptime - before.uptime;
            if elapsed > 0.0 && elapsed <= 60.0 && sample.clock == before.clock {
                sample.interval = Some(elapsed);
                for (i, cpu) in sample.cpu_counters.iter().enumerate() {
                    let value = before
                        .cpu_counters
                        .iter()
                        .find(|old| old.index == cpu.index)
                        .and_then(|old| cpu.total.checked_sub(old.total).map(|total| (old, total)));
                    if i == 0 {
                        sample.cpu =
                            value.and_then(|(old, total)| percent(cpu.busy, old.busy, total));
                        sample.io_wait =
                            value.and_then(|(old, total)| percent(cpu.wait, old.wait, total));
                    } else {
                        sample.per_core.push((
                            cpu.index,
                            value.and_then(|(old, total)| percent(cpu.busy, old.busy, total)),
                        ));
                    }
                }
                task_rates(&mut sample.tasks, &before.tasks, elapsed, sample.clock);
                sample.swap_rate = rate(sample.swap_out, before.swap_out, elapsed);
                if let Some(detail) = &mut sample.detail
                    && let Some(old) = &before.detail
                    && detail.id == old.id
                {
                    task_rates(&mut detail.threads, &old.threads, elapsed, sample.clock);
                    detail.read_rate = rate(detail.read_bytes, old.read_bytes, elapsed);
                    detail.write_rate = rate(detail.write_bytes, old.write_bytes, elapsed);
                }
            }
        }
        self.previous = Some(sample.clone());
        sample
    }
}
fn task_rates(tasks: &mut [Task], previous: &[Task], elapsed: f64, hz: f64) {
    let before: HashMap<Identity, u64> =
        previous.iter().map(|task| (task.id, task.ticks)).collect();
    for task in tasks {
        task.cpu = before
            .get(&task.id)
            .and_then(|ticks| task.ticks.checked_sub(*ticks))
            .map(|ticks| ticks as f64 / hz / elapsed * 100.0);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Trend {
    pub times: VecDeque<f64>,
    pub cpu: VecDeque<Option<f64>>,
    pub memory: VecDeque<f64>,
}
#[derive(Clone, Debug, Default)]
pub struct History {
    pub times: VecDeque<f64>,
    pub cpu: VecDeque<Option<f64>>,
    pub memory: VecDeque<f64>,
    pub wait: VecDeque<Option<f64>>,
    pub processes: HashMap<Identity, Trend>,
}
fn push<T>(values: &mut VecDeque<T>, value: T) {
    values.push_back(value);
    if values.len() > HISTORY {
        values.pop_front();
    }
}
impl History {
    pub fn update(&mut self, sample: &Sample, selected: Option<Identity>) {
        push(&mut self.times, sample.uptime);
        push(&mut self.cpu, sample.cpu);
        push(&mut self.memory, sample.memory_percent());
        push(&mut self.wait, sample.io_wait);
        let mut ranked: Vec<&Task> = sample.tasks.iter().collect();
        ranked.sort_by(|a, b| b.cpu.unwrap_or(0.0).total_cmp(&a.cpu.unwrap_or(0.0)));
        let mut keep: Vec<Identity> = ranked.iter().take(TRACKED).map(|task| task.id).collect();
        if let Some(id) = selected
            && !keep.contains(&id)
        {
            keep.push(id);
        }
        self.processes.retain(|id, _| keep.contains(id));
        for task in sample.tasks.iter().filter(|task| keep.contains(&task.id)) {
            let trend = self.processes.entry(task.id).or_default();
            push(&mut trend.times, sample.uptime);
            push(&mut trend.cpu, task.cpu);
            push(&mut trend.memory, task.rss as f64);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Cpu,
    Memory,
    Blocked,
    Zombie,
    Threads,
    Process(Identity),
}
#[derive(Clone, Debug)]
pub struct Finding {
    pub title: String,
    pub evidence: String,
    pub advice: String,
    pub focus: Focus,
    pub urgent: bool,
}

/// Rules expose evidence and a next inspection step; they are clues, never a root-cause claim.
pub fn findings(sample: &Sample, history: &History) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut add = |title: &str, evidence: String, advice: &str, focus, urgent| {
        out.push(Finding {
            title: title.into(),
            evidence,
            advice: advice.into(),
            focus,
            urgent,
        })
    };
    let hot = history
        .cpu
        .iter()
        .rev()
        .take(3)
        .filter(|v| v.is_some_and(|v| v >= 85.0))
        .count();
    if hot >= 3 {
        add(
            "CPU 持续高负载",
            format!("连续 3 次采样 ≥85%，当前 {:.1}%", sample.cpu.unwrap_or(0.0)),
            "先定位 CPU 排名第一的进程，再展开热点线程。",
            Focus::Cpu,
            true,
        );
    }
    let cores = sample
        .per_core
        .iter()
        .filter(|(_, v)| v.is_some_and(|v| v >= 90.0))
        .count();
    if cores > 0 && sample.cpu.is_some_and(|v| v < 60.0) {
        add(
            "总 CPU 不高，但有单核热点",
            format!(
                "{cores} 个核心 ≥90%；主机总 CPU {:.1}%",
                sample.cpu.unwrap_or(0.0)
            ),
            "检查进程内 CPU 最高的线程；平均值会掩盖单线程瓶颈。",
            Focus::Cpu,
            false,
        );
    }
    let blocked = sample.tasks.iter().filter(|task| task.state == 'D').count();
    if sample.io_wait.is_some_and(|v| v >= 10.0) || sample.pressure[2].is_some_and(|v| v >= 5.0) {
        add(
            "I/O 等待值得检查",
            format!(
                "I/O wait {} · {} 个 D 状态进程 · I/O PSI {}",
                sample
                    .io_wait
                    .map(|v| format!("{v:.1}%"))
                    .unwrap_or_else(|| "计算中".into()),
                blocked,
                sample.pressure[2]
                    .map(|v| format!("{v:.1}%"))
                    .unwrap_or_else(|| "不可用".into())
            ),
            "检查阻塞进程的等待点及磁盘/网络存储；D 状态本身不能确定设备故障。",
            Focus::Blocked,
            true,
        );
    }
    if sample.memory_percent() >= 90.0 {
        add(
            "可用内存偏低",
            format!(
                "可用 {:.0} MiB / {:.1} GiB · 换出 {} 页/s",
                sample.available_memory as f64 / 1048576.0,
                sample.total_memory as f64 / 1073741824.0,
                sample
                    .swap_rate
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "计算中".into())
            ),
            "按 RSS 查看主要占用；同时观察内存 PSI 与持续换出。缓存和已有 swap 不等于泄漏。",
            Focus::Memory,
            sample.pressure[1].is_some_and(|v| v >= 1.0)
                || sample.swap_rate.is_some_and(|v| v > 0.0),
        );
    }
    let zombies = sample.tasks.iter().filter(|task| task.state == 'Z').count();
    if zombies > 0 {
        add(
            "发现僵尸进程",
            format!("{zombies} 个 Z 状态进程"),
            "查看父进程 PPID，检查是否正确回收子进程；僵尸通常不占用 CPU。",
            Focus::Zombie,
            false,
        );
    }
    if let Some(task) = sample
        .tasks
        .iter()
        .max_by_key(|task| task.threads)
        .filter(|task| task.threads >= 512)
    {
        add(
            "线程数量偏高",
            format!(
                "{} · PID {} · {} 个线程（提示阈值 512）",
                task.name, task.id.pid, task.threads
            ),
            "检查线程池是否有界，以及线程数是否持续增长；线程多并不直接说明故障。",
            Focus::Threads,
            false,
        );
    }
    if let Some(detail) = &sample.detail {
        if detail.fds_lower_bound {
            add(
                "文件描述符数量较多",
                format!(
                    "PID {} · 至少 {} 个（采样计数上限）",
                    detail.id.pid,
                    detail.fds.unwrap_or(16385)
                ),
                "检查文件/连接数量与业务负载；为限制开销，此处不遍历全部描述符。需要时进一步精确计数。",
                Focus::Process(detail.id),
                false,
            );
        }
        if let (Some(fds), Some(limit)) = (detail.fds, detail.fd_limit)
            && limit > 0
            && fds as f64 / limit as f64 >= 0.8
        {
            add(
                "文件描述符接近上限",
                format!("PID {} · {fds} / {limit}（≥80%）", detail.id.pid),
                "检查未关闭的文件/连接，结合业务峰值判断是否存在泄漏。",
                Focus::Process(detail.id),
                true,
            );
        }
        if let Some(trend) = history
            .processes
            .get(&detail.id)
            .filter(|trend| trend.memory.len() >= 8)
        {
            let values: Vec<f64> = trend.memory.iter().rev().take(8).copied().collect();
            let growth = values[0] - values[7];
            if growth >= 64.0 * 1048576.0
                && values.windows(2).all(|w| w[0] >= w[1])
                && growth > values[7] * 0.2
            {
                add(
                    "RSS 持续增长",
                    format!(
                        "PID {} · 最近 8 次采样增长 {:.0} MiB",
                        detail.id.pid,
                        growth / 1048576.0
                    ),
                    "继续观察匿名内存与业务负载，结合 heap/profile 验证；此趋势不能单独确认内存泄漏。",
                    Focus::Process(detail.id),
                    false,
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stat(pid: u64, start: u64, name: &str, ticks: u64, state: &str) -> String {
        let mut fields = vec!["0".to_string(); 22];
        for (i, value) in [
            (0, state.to_string()),
            (1, "1".into()),
            (11, ticks.to_string()),
            (17, "4".into()),
            (19, start.to_string()),
            (21, "256".into()),
        ] {
            fields[i] = value;
        }
        format!("{pid} ({name}) {}", fields.join(" "))
    }
    fn raw(time: u64, ticks: u64, total: u64, idle: u64) -> String {
        format!(
            "@@clock\n100\n4096\n@@uptime\n{time}.0 0\n@@cpu\ncpu {} 0 0 {idle} 0 0 0 0 100 10\ncpu0 {} 0 0 {idle} 0 0 0 0\n@@memory\nMemTotal: 1048576 kB\nMemAvailable: 524288 kB\nCached: 400000 kB\nSwapTotal: 200000 kB\nSwapFree: 100000 kB\n@@load\n1.0 0.5 0.2 1/10 7\n@@vm\npswpout 10\n@@pressure_cpu\nsome avg10=1.25 avg60=1 avg300=1 total=5\n@@processes\n{}\n@@complete\n",
            total - idle,
            total - idle,
            stat(7, 50, "worker ) name (test)", ticks, "R")
        )
    }
    #[test]
    fn stat_names_and_memory_units_are_not_split_by_spaces_or_parentheses() {
        let sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        assert_eq!(sample.tasks[0].name, "worker ) name (test)");
        assert_eq!(sample.tasks[0].rss, 1048576);
        assert_eq!(sample.tasks[0].threads, 4);
        assert_eq!(sample.tasks[0].id, Identity { pid: 7, start: 50 });
        assert_eq!(sample.memory_percent(), 50.0);
        assert_eq!(sample.pressure[0], Some(1.25));
        assert!(sample.cpu.is_none());
    }
    #[test]
    fn interval_cpu_counts_one_core_and_ignores_guest_double_counting() {
        let mut tracker = Tracker::default();
        tracker.next(parse(&raw(10, 100, 2000, 1000)).unwrap());
        let sample = tracker.next(parse(&raw(12, 300, 2400, 1200)).unwrap());
        assert_eq!(sample.cpu, Some(50.0));
        assert_eq!(sample.tasks[0].cpu, Some(100.0));
        assert_eq!(sample.interval, Some(2.0));
    }
    #[test]
    fn pid_reuse_and_counter_resets_do_not_create_spikes() {
        let mut tracker = Tracker::default();
        tracker.next(parse(&raw(10, 500, 2000, 1000)).unwrap());
        let mut sample = parse(&raw(12, 100, 2400, 1200)).unwrap();
        sample.tasks[0].id.start = 51;
        assert!(tracker.next(sample).tasks[0].cpu.is_none());
        let sample = tracker.next(parse(&raw(14, 50, 100, 50)).unwrap());
        assert!(sample.cpu.is_none());
        assert!(sample.tasks[0].cpu.is_none());
    }
    #[test]
    fn cpu_hotplug_matches_core_identity_instead_of_vector_position() {
        let mut tracker = Tracker::default();
        let mut first = parse(&raw(10, 100, 2000, 1000)).unwrap();
        first.cpu_counters.push(Cpu {
            index: 2,
            busy: 200,
            total: 1000,
            wait: 0,
        });
        tracker.next(first);
        let mut next = parse(&raw(12, 100, 2400, 1200)).unwrap();
        next.cpu_counters.truncate(1);
        next.cpu_counters.push(Cpu {
            index: 2,
            busy: 300,
            total: 1200,
            wait: 0,
        });
        assert_eq!(tracker.next(next).per_core, vec![(2, Some(50.0))]);
    }
    #[test]
    fn incomplete_or_hostile_samples_are_not_a_healthy_empty_host() {
        assert!(parse("@@complete\n").is_err());
        assert!(parse(&raw(10, 100, 2000, 1000).replace("@@complete", "@@partial")).is_err());
        assert!(parse(&raw(10, 100, 2000, 1000).replace("100\n4096", "NaN\n4096")).is_err());
        assert!(parse("@@unsupported\nDarwin\n").is_err());
    }
    #[test]
    fn thread_details_cannot_be_attached_to_a_reused_pid() {
        let base = raw(10, 100, 2000, 1000).replace("@@complete\n", "");
        let details = format!(
            "@@selected\n7 50\n@@selectedstat\n{}\n@@selectedendstat\n{}\n@@status\nRssAnon: 512 kB\nVmSwap: 0 kB\n@@fds\n80\n@@limits\nMax open files            100                  100                  files\n@@threads\n{}\nwait 8 futex_wait_queue\n@@complete\n",
            stat(7, 50, "worker", 100, "R"),
            stat(7, 50, "worker", 100, "R"),
            stat(8, 60, "thread", 10, "S")
        );
        let sample = parse(&(base.clone() + &details)).unwrap();
        let detail = sample.detail.unwrap();
        assert_eq!(detail.threads[0].wait, "futex_wait_queue");
        assert_eq!(detail.fds, Some(80));
        assert_eq!(detail.fd_limit, Some(100));
        assert_eq!(detail.anonymous, Some(512 * 1024));
        assert!(
            parse(&(base + &details.replace("7 50", "7 51")))
                .unwrap()
                .detail
                .is_none()
        );
    }
    #[test]
    fn cache_and_existing_swap_do_not_trigger_memory_alarm() {
        let mut sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        sample.available_memory = sample.total_memory * 9 / 10;
        assert!(sample.swap_used > 0);
        assert!(findings(&sample, &History::default()).is_empty());
    }
    #[test]
    fn clues_have_evidence_and_target_the_right_inspection() {
        let mut sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        sample.cpu = Some(25.0);
        sample.per_core = vec![(0, Some(98.0)), (1, Some(2.0))];
        sample.available_memory = sample.total_memory / 100;
        sample.swap_rate = Some(20.0);
        sample.io_wait = Some(20.0);
        sample.tasks[0].state = 'Z';
        let found = findings(&sample, &History::default());
        assert!(found.iter().any(|f| f.focus == Focus::Cpu));
        assert!(found.iter().any(|f| f.focus == Focus::Memory && f.urgent));
        assert!(found.iter().any(|f| f.focus == Focus::Blocked));
        assert!(found.iter().any(|f| f.focus == Focus::Zombie));
        assert!(
            found
                .iter()
                .all(|f| !f.evidence.is_empty() && !f.advice.is_empty())
        );
    }
    #[test]
    fn an_isolated_spike_is_not_reported_as_sustained_cpu() {
        let mut sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        sample.cpu = Some(95.0);
        let mut history = History {
            cpu: VecDeque::from([Some(10.0), Some(10.0), Some(95.0)]),
            ..Default::default()
        };
        assert!(
            !findings(&sample, &history)
                .iter()
                .any(|f| f.title.contains("持续高负载"))
        );
        history.cpu = VecDeque::from([Some(90.0), Some(95.0), Some(99.0)]);
        assert!(
            findings(&sample, &history)
                .iter()
                .any(|f| f.title.contains("持续高负载"))
        );
    }
    #[test]
    fn histories_remain_bounded_even_with_many_processes() {
        let mut sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        let mut history = History::default();
        sample.tasks = (0..1000)
            .map(|i| Task {
                id: Identity { pid: i, start: 1 },
                cpu: Some(i as f64),
                ..Default::default()
            })
            .collect();
        for _ in 0..100 {
            history.update(&sample, Some(Identity { pid: 0, start: 1 }));
        }
        assert_eq!(history.cpu.len(), HISTORY);
        assert!(history.processes.len() <= TRACKED + 1);
        assert!(
            history
                .processes
                .values()
                .all(|trend| trend.cpu.len() <= HISTORY && trend.memory.len() <= HISTORY)
        );
    }
    #[test]
    fn fd_limit_and_growth_are_specific_process_clues() {
        let mut sample = parse(&raw(10, 100, 2000, 1000)).unwrap();
        let id = sample.tasks[0].id;
        sample.detail = Some(Detail {
            id,
            fds: Some(90),
            fd_limit: Some(100),
            ..Default::default()
        });
        let mut history = History::default();
        history.processes.insert(
            id,
            Trend {
                memory: (0..8)
                    .map(|i| 100000000.0 + i as f64 * 16000000.0)
                    .collect(),
                ..Default::default()
            },
        );
        let clues = findings(&sample, &history);
        assert!(clues.iter().any(|f| f.title.contains("文件描述符")));
        assert!(clues.iter().any(|f| f.title.contains("RSS")));
        assert!(clues.iter().all(|f| f.focus == Focus::Process(id)));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn actual_linux_probe_is_quote_safe_and_reads_its_own_process() {
        let command = script(None);
        assert!(!command.contains('\''));
        let sample = parse(&crate::monitor::probe::run_local(&command).unwrap()).unwrap();
        let me = sample
            .tasks
            .iter()
            .find(|task| task.id.pid == std::process::id() as u64)
            .expect("probe missed test process");
        let command = script(Some((me.id.pid, me.id.start)));
        assert!(!command.contains('\''));
        let selected = parse(&crate::monitor::probe::run_local(&command).unwrap()).unwrap();
        assert_eq!(selected.detail.as_ref().unwrap().id, me.id);
        assert!(!selected.detail.unwrap().threads.is_empty());
    }
}
