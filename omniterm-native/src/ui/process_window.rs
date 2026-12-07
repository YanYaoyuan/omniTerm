// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! A read-only host → process → thread workbench. One background worker, bounded history.
use super::{
    monitor_charts as charts,
    style::{self, icon},
};
use crate::{
    icons,
    monitor::{
        probe::{self, Platform, Target},
        system::{self, Detail, Finding, Focus, History, Identity, Sample, Task, Tracker},
    },
};
use eframe::egui::{
    self, Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2, ViewportBuilder,
    ViewportId,
};
mod view;
use view::{findings, overview, process_detail, process_table, report};

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}
fn bytes(value: u64) -> String {
    super::remote_panel::format_bytes(value as f64)
}
fn cpu(value: Option<f64>) -> String {
    value
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "—".into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Cpu,
    Memory,
    Pid,
    Name,
    Threads,
    State,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Cpu,
    Memory,
    Blocked,
    Zombie,
}

#[derive(Clone, Default)]
struct Snapshot {
    sample: Option<Sample>,
    tasks: Vec<Task>,
    history: History,
    findings: Vec<Finding>,
    error: Option<String>,
    at: Option<Instant>,
    cost: Duration,
    captured: f64,
    basic: bool,
}
#[derive(Clone, PartialEq, Eq)]
struct Request {
    host: Option<String>,
    selected: Option<Identity>,
    open: bool,
    paused: bool,
    seconds: u64,
    epoch: u64,
    stop: bool,
}
impl Default for Request {
    fn default() -> Self {
        Self {
            host: None,
            selected: None,
            open: false,
            paused: false,
            seconds: 2,
            epoch: 0,
            stop: false,
        }
    }
}
type SharedRequest = Arc<(Mutex<Request>, Condvar)>;

pub struct ProcessWindow {
    pub open: bool,
    host: Option<String>,
    query: String,
    sort: Sort,
    descending: bool,
    filter: Filter,
    selected: Option<Identity>,
    reveal_detail: bool,
    find_requested: bool,
    paused: bool,
    seconds: u64,
    data: Arc<Mutex<Arc<Snapshot>>>,
    request: SharedRequest,
    started: bool,
}
impl Default for ProcessWindow {
    fn default() -> Self {
        Self {
            open: false,
            host: None,
            query: String::new(),
            sort: Sort::Cpu,
            descending: true,
            filter: Filter::All,
            selected: None,
            reveal_detail: false,
            find_requested: false,
            paused: false,
            seconds: 2,
            data: Arc::default(),
            request: Arc::new((Mutex::new(Request::default()), Condvar::new())),
            started: false,
        }
    }
}
impl Drop for ProcessWindow {
    fn drop(&mut self) {
        lock(&self.request.0).stop = true;
        self.request.1.notify_one();
    }
}
impl ProcessWindow {
    pub fn open_for(&mut self, host: Option<String>) {
        if self.host != host {
            self.selected = None;
            self.query.clear();
            self.filter = Filter::All;
            *lock(&self.data) = Arc::new(Snapshot::default());
            lock(&self.request.0).epoch += 1;
        }
        self.host = host;
        self.open = true;
        self.paused = false;
        self.sync();
    }
    fn sync(&self) {
        let mut request = lock(&self.request.0);
        let changed = request.host != self.host
            || request.selected != self.selected
            || request.open != self.open
            || request.paused != self.paused
            || request.seconds != self.seconds;
        if changed {
            request.host = self.host.clone();
            request.selected = self.selected;
            request.open = self.open;
            request.paused = self.paused;
            request.seconds = self.seconds;
            request.epoch += 1;
            self.request.1.notify_one();
        }
    }
    fn refresh(&self) {
        lock(&self.request.0).epoch += 1;
        self.request.1.notify_one();
    }
    fn ensure_sampler(
        &mut self,
        remotes: &Arc<crate::remote::manager::Manager>,
        ctx: &egui::Context,
    ) {
        if self.started {
            return;
        }
        self.started = true;
        let (request, data, remotes, ctx) = (
            self.request.clone(),
            self.data.clone(),
            remotes.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let mut tracker = Tracker::default();
            let mut history = History::default();
            let mut scope = None;
            let mut previous_basic = Vec::new();
            let mut previous_basic_at = Instant::now();
            loop {
                let config = {
                    let mut config = lock(&request.0);
                    while !config.stop && (!config.open || config.paused) {
                        tracker = Tracker::default();
                        previous_basic.clear();
                        config = request.1.wait(config).unwrap_or_else(|p| p.into_inner());
                    }
                    if config.stop {
                        return;
                    }
                    config.clone()
                };
                // Reset the rate baseline after host/cadence/pause changes. Selection
                // changes only reset detail counters via the process identity check.
                let key = (config.host.clone(), config.seconds);
                if scope.as_ref() != Some(&key) {
                    tracker = Tracker::default();
                    history = History::default();
                    previous_basic.clear();
                    scope = Some(key);
                }
                let started = Instant::now();
                let platform = if config.host.is_some() {
                    Platform::Linux
                } else {
                    Platform::local()
                };
                let script = if platform == Platform::Linux {
                    system::script(config.selected.map(|id| (id.pid, id.start)))
                } else {
                    probe::process_list_script(platform).into()
                };
                let output = match &config.host {
                    None => probe::run_local(&script),
                    Some(id) => remotes
                        .get(id)
                        .ok_or_else(|| "这个 SSH 会话已经关闭。".into())
                        .and_then(|remote| remote.exec(&script, Duration::from_secs(10))),
                };
                let (platform, output) = match output {
                    Ok(output) if output.starts_with("@@unsupported") => {
                        let script = probe::process_list_script(Platform::Mac);
                        let output = match &config.host {
                            None => probe::run_local(script),
                            Some(id) => remotes
                                .get(id)
                                .ok_or_else(|| "这个 SSH 会话已经关闭。".into())
                                .and_then(|remote| remote.exec(script, Duration::from_secs(10))),
                        };
                        (Platform::Mac, output)
                    }
                    output => (platform, output),
                };
                let result = output.and_then(|output| {
                    if platform == Platform::Linux {
                        let sample = tracker.next(system::parse(&output)?);
                        history.update(&sample, config.selected);
                        let findings = system::findings(&sample, &history);
                        Ok(Snapshot {
                            tasks: sample.tasks.clone(),
                            sample: Some(sample),
                            history: history.clone(),
                            findings,
                            at: Some(Instant::now()),
                            cost: started.elapsed(),
                            captured: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs_f64()
                                * 1000.0,
                            ..Default::default()
                        })
                    } else {
                        let mut tasks = probe::parse_processes(&output, platform);
                        probe::with_process_rates(
                            &mut tasks,
                            &previous_basic,
                            previous_basic_at.elapsed().as_secs_f64(),
                        );
                        previous_basic = tasks.clone();
                        previous_basic_at = Instant::now();
                        Ok(Snapshot {
                            tasks: tasks
                                .into_iter()
                                .map(|p| Task {
                                    id: Identity {
                                        pid: p.pid,
                                        start: 0,
                                    },
                                    parent: p.ppid,
                                    name: p.command,
                                    cpu: Some(p.cpu),
                                    rss: p.memory_kb.saturating_mul(1024),
                                    state: '?',
                                    ..Default::default()
                                })
                                .collect(),
                            basic: true,
                            at: Some(Instant::now()),
                            cost: started.elapsed(),
                            captured: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs_f64()
                                * 1000.0,
                            ..Default::default()
                        })
                    }
                });
                let current = lock(&request.0);
                if current.stop {
                    return;
                }
                if current.epoch == config.epoch {
                    let snapshot = match result {
                        Ok(snapshot) => snapshot,
                        Err(error) => {
                            let mut old = (**lock(&data)).clone();
                            old.error = Some(error);
                            old
                        }
                    };
                    *lock(&data) = Arc::new(snapshot);
                    ctx.request_repaint_of(ViewportId::from_hash_of("omniterm-processes"));
                }
                if current.epoch == config.epoch {
                    let _ = request
                        .1
                        .wait_timeout(current, Duration::from_secs(config.seconds))
                        .unwrap_or_else(|p| p.into_inner());
                }
            }
        });
    }
    fn locate(&mut self, focus: Focus, snapshot: &Snapshot) {
        self.query.clear();
        self.descending = true;
        match focus {
            Focus::Cpu => {
                self.filter = Filter::All;
                self.sort = Sort::Cpu;
                self.selected = snapshot
                    .tasks
                    .iter()
                    .max_by(|a, b| a.cpu.unwrap_or(0.0).total_cmp(&b.cpu.unwrap_or(0.0)))
                    .map(|task| task.id);
            }
            Focus::Memory => {
                self.filter = Filter::All;
                self.sort = Sort::Memory;
                self.selected = snapshot
                    .tasks
                    .iter()
                    .max_by_key(|task| task.rss)
                    .map(|task| task.id);
            }
            Focus::Threads => {
                self.filter = Filter::All;
                self.sort = Sort::Threads;
                self.selected = snapshot
                    .tasks
                    .iter()
                    .max_by_key(|task| task.threads)
                    .map(|task| task.id);
            }
            Focus::Blocked => {
                self.filter = Filter::Blocked;
                self.selected = snapshot
                    .tasks
                    .iter()
                    .find(|task| task.state == 'D')
                    .map(|task| task.id);
            }
            Focus::Zombie => {
                self.filter = Filter::Zombie;
                self.selected = snapshot
                    .tasks
                    .iter()
                    .find(|task| task.state == 'Z')
                    .map(|task| task.id);
            }
            Focus::Process(id) => {
                self.selected = Some(id);
                self.filter = Filter::All;
                self.query = id.pid.to_string();
            }
        }
        self.reveal_detail = self.selected.is_some();
    }
}

/// `start` creates an existing read-only process/thread monitor; it never executes a remedy.
pub fn show(
    window: &mut ProcessWindow,
    ctx: &egui::Context,
    remotes: &Arc<crate::remote::manager::Manager>,
    hosts: &[(String, String)],
    mut start: impl FnMut(Option<String>, Target, String),
) {
    window.sync();
    if !window.open {
        return;
    }
    window.ensure_sampler(remotes, ctx);
    let builder = ViewportBuilder::default()
        .with_title("omniTerm 系统诊断")
        .with_inner_size([1200.0, 900.0])
        .with_min_inner_size([640.0, 420.0]);
    ctx.show_viewport_immediate(ViewportId::from_hash_of("omniterm-processes"), builder, |ctx, _| {
        if ctx.input(|input| input.viewport().close_requested()) { window.open = false; window.sync(); return; }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) { window.find_requested = true; }
        let palette = style::palette_of(ctx);
        let mut snapshot = lock(&window.data).clone(); // Never hold the sampler mutex while painting.
        egui::CentralPanel::default().frame(egui::Frame::new().fill(palette.panel_bg).inner_margin(18)).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(icon(icons::CPU, 22.0).color(palette.accent()));
                ui.label(RichText::new("系统诊断").size(20.0).strong().color(palette.text()));
                ui.add_space(10.0);
                let current = window.host.as_ref().and_then(|id| hosts.iter().find(|(host, _)| host == id)).map(|(_, label)| label.clone()).unwrap_or_else(|| if window.host.is_some() { "已断开的 SSH".into() } else { "本机 · LOCAL".into() });
                let mut chosen = window.host.clone();
                egui::ComboBox::from_id_salt("process-host").width(190.0).truncate().selected_text(&current).show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, None, "本机 · LOCAL");
                    for (id, label) in hosts { ui.selectable_value(&mut chosen, Some(id.clone()), label); }
                });
                if chosen != window.host { window.open_for(chosen); snapshot = Arc::new(Snapshot::default()); }
                egui::ComboBox::from_id_salt("sample-interval").selected_text(format!("{}s 采样间隔", window.seconds)).width(110.0).show_ui(ui, |ui| {
                    for seconds in [2, 5, 10] { ui.selectable_value(&mut window.seconds, seconds, format!("{seconds}s{}", if seconds == 5 { " · 低开销" } else { "" })); }
                });
                if style::icon_button(ui, if window.paused { icons::PLAY } else { icons::PAUSE }, if window.paused { "恢复采样" } else { "暂停采样" }, true).clicked() { window.paused = !window.paused; }
                if style::icon_button(ui, icons::ARROW_CLOCKWISE, "立即刷新", !window.paused).clicked() { window.refresh(); }
                if style::icon_button(ui, icons::COPY, "复制当前诊断摘要（包含主机进程名与 PID）", snapshot.at.is_some()).clicked() { ui.ctx().copy_text(report(&snapshot, &current, window.selected)); }
            });
            ui.horizontal_wrapped(|ui| {
                let status = if snapshot.error.is_some() { "采样失败 · 下方是上次成功数据" } else if window.paused { "采样已暂停" } else if snapshot.at.is_none() { "连接主机并读取指标…" } else { "实时采样 · 只读" };
                let tint = if snapshot.error.is_some() { charts::AMBER } else if window.paused { palette.muted() } else { charts::GREEN };
                ui.label(RichText::new(format!("●  {status}")).size(11.0).color(charts::tone(ui, tint)));
                if let Some(at) = snapshot.at { ui.label(RichText::new(format!("采样耗时 {} ms · 数据距今 {:.0}s", snapshot.cost.as_millis(), at.elapsed().as_secs_f64())).size(11.0).color(palette.muted())); }
            });
            ui.add_space(10.0);
            if let Some(error) = &snapshot.error { ui.add(egui::Label::new(RichText::new(error).color(palette.danger())).wrap()); }
            if snapshot.basic { ui.label(RichText::new("此平台显示基础进程列表；完整的 CPU / 内存 / PSI / 线程诊断需要 Linux 主机。").size(11.0).color(palette.muted())); }
            egui::ScrollArea::vertical().id_salt("diagnostic-workbench").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(sample) = &snapshot.sample { overview(ui, sample, &snapshot.history, window); }
                if !snapshot.basic { findings(ui, &snapshot, window); }
                process_table(ui, &snapshot, window);
                if let Some(id) = window.selected {
                    ui.add_space(12.0);
                    if let Some(task) = snapshot.tasks.iter().find(|task| task.id == id) {
                        if window.reveal_detail {
                            ui.scroll_to_rect(Rect::from_min_size(ui.next_widget_position(), Vec2::new(ui.available_width(), 220.0)), Some(Align::Min));
                            window.reveal_detail = false;
                        }
                        process_detail(ui, task, snapshot.sample.as_ref().and_then(|sample| sample.detail.as_ref()).filter(|detail| detail.id == id), &snapshot, window, &mut start);
                    } else { ui.label(RichText::new(format!("PID {} 已退出或被重用；请选择新的进程。", id.pid)).color(palette.muted())); }
                }
                ui.add_space(8.0);
                ui.label(RichText::new("CPU 进程/线程：100% = 1 个逻辑核；主机 CPU：全核归一化 0–100%。首个样本需等待差分。线程共享进程内存，不重复累计 RSS。数据受当前账号权限限制。").size(10.5).color(palette.muted()));
            });
        });
        window.sync();
        if !window.paused { ctx.request_repaint_after(Duration::from_secs(1)); }
    });
}
