// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! Theme-aware diagnostic presentation, separate from the sampler lifecycle.
use super::*;

fn panel<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let palette = style::palette(ui);
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(palette.panel)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(7)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                body(ui)
            })
            .inner
    })
    .inner
}

pub(super) fn overview(
    ui: &mut Ui,
    sample: &Sample,
    history: &History,
    window: &mut ProcessWindow,
) {
    let columns = if ui.available_width() >= 900.0 { 4 } else { 2 };
    if sample.truncated {
        ui.label(
            RichText::new("进程采样已达 5000 条上限；排名与诊断仅覆盖已采样范围。")
                .size(11.0)
                .color(charts::AMBER),
        );
    }
    let tasks = &sample.tasks;
    let threads: u64 = tasks.iter().map(|task| task.threads).sum();
    let blocked = tasks.iter().filter(|task| task.state == 'D').count();
    let metrics = [
        (
            "CPU 使用率",
            cpu(sample.cpu),
            format!(
                "{} 个逻辑核 · Load {:.2}",
                sample.cpu_counters.len().saturating_sub(1),
                sample.load[0]
            ),
            charts::CYAN,
            sample.cpu,
            Focus::Cpu,
        ),
        (
            "物理内存",
            format!("{:.1}%", sample.memory_percent()),
            format!(
                "{} / {}",
                bytes(sample.total_memory.saturating_sub(sample.available_memory)),
                bytes(sample.total_memory)
            ),
            charts::PURPLE,
            Some(sample.memory_percent()),
            Focus::Memory,
        ),
        (
            "进程",
            format!("{}{}", if sample.truncated { "≥" } else { "" }, tasks.len()),
            format!(
                "{blocked} 个阻塞 · {} 个僵尸",
                tasks.iter().filter(|task| task.state == 'Z').count()
            ),
            charts::GREEN,
            None,
            Focus::Blocked,
        ),
        (
            "线程",
            threads.to_string(),
            format!(
                "I/O wait {} · PSI {}",
                cpu(sample.io_wait),
                cpu(sample.pressure[2])
            ),
            charts::AMBER,
            None,
            Focus::Threads,
        ),
    ];
    for chunk in metrics.chunks(columns) {
        ui.columns(columns, |uis| {
            for (i, (label, value, note, tint, usage, focus)) in chunk.iter().enumerate() {
                let ui = &mut uis[i];
                panel(ui, label, |ui| {
                    ui.set_min_width((ui.available_width() - 1.0).max(0.0));
                    ui.label(
                        RichText::new(*label)
                            .size(11.0)
                            .color(style::palette(ui).muted()),
                    );
                    let (rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
                    ui.painter().text(
                        rect.left_center(),
                        Align2::LEFT_CENTER,
                        value,
                        FontId::proportional(28.0),
                        style::palette(ui).text(),
                    );
                    if usage.is_some() {
                        charts::ring(
                            ui,
                            rect.right_center() - Vec2::new(20.0, -2.0),
                            18.0,
                            *usage,
                            *tint,
                        );
                    }
                    if response.on_hover_text("点击定位相关进程").clicked() {
                        window.sort = match focus {
                            Focus::Memory => Sort::Memory,
                            Focus::Threads => Sort::Threads,
                            _ => Sort::Cpu,
                        };
                        window.descending = true;
                        window.filter = Filter::All;
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(note)
                                .size(10.5)
                                .color(style::palette(ui).muted()),
                        )
                        .truncate(),
                    )
                    .on_hover_text(note);
                });
            }
        });
        ui.add_space(8.0);
    }
    let graphs = |ui: &mut Ui, cpu_graph: bool| {
        panel(
            ui,
            if cpu_graph {
                "cpu-trend"
            } else {
                "memory-trend"
            },
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if cpu_graph {
                            "CPU · 全核趋势"
                        } else {
                            "内存 · 使用趋势"
                        })
                        .strong()
                        .size(12.0),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("0–100% · 悬停查看")
                                .size(10.0)
                                .color(style::palette(ui).muted()),
                        );
                    });
                });
                let values: Vec<Option<f64>> = if cpu_graph {
                    history.cpu.iter().copied().collect()
                } else {
                    history.memory.iter().map(|v| Some(*v)).collect()
                };
                charts::plot(
                    ui,
                    &values,
                    84.0,
                    if cpu_graph {
                        charts::CYAN
                    } else {
                        charts::PURPLE
                    },
                    Some(100.0),
                    "%",
                    &history.times.iter().copied().collect::<Vec<_>>(),
                );
                let note = if cpu_graph {
                    format!(
                        "Load 1 / 5 / 15m   {:.2} / {:.2} / {:.2}   · CPU PSI {}",
                        sample.load[0],
                        sample.load[1],
                        sample.load[2],
                        cpu(sample.pressure[0])
                    )
                } else {
                    format!(
                        "可用 {} · 缓存 {} · Swap {} / {} · 内存 PSI {}",
                        bytes(sample.available_memory),
                        bytes(sample.cached_memory),
                        bytes(sample.swap_used),
                        bytes(sample.swap_total),
                        cpu(sample.pressure[1])
                    )
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(note)
                            .size(10.5)
                            .color(style::palette(ui).muted()),
                    )
                    .wrap(),
                );
            },
        );
    };
    if ui.available_width() >= 820.0 {
        ui.columns(2, |uis| {
            graphs(&mut uis[0], true);
            graphs(&mut uis[1], false);
        });
    } else {
        graphs(ui, true);
        ui.add_space(6.0);
        graphs(ui, false);
    }
    ui.add_space(8.0);
    panel(ui, "core-map", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("核心热力图").size(11.0).strong());
            ui.label(
                RichText::new("每格一个逻辑核 · 暖色表示热点")
                    .size(10.5)
                    .color(style::palette(ui).muted()),
            );
            for (i, value) in &sample.per_core {
                let tint = if value.is_some_and(|v| v >= 90.0) {
                    charts::AMBER
                } else {
                    charts::CYAN
                };
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(24.0, 18.0), Sense::hover());
                let fill = tint.gamma_multiply(0.05 + value.unwrap_or(0.0) as f32 / 100.0 * 0.35);
                ui.painter().rect_filled(rect, 3.0, fill);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    i.to_string(),
                    FontId::monospace(9.0),
                    style::palette(ui).text_soft(),
                );
                response.on_hover_text(format!("CPU {i} · {}", cpu(*value)));
            }
            if sample.per_core.is_empty() {
                ui.label(
                    RichText::new("等待下一次采样")
                        .size(10.5)
                        .color(style::palette(ui).muted()),
                );
            }
        });
    });
    ui.add_space(10.0);
}

pub(super) fn findings(ui: &mut Ui, snapshot: &Snapshot, window: &mut ProcessWindow) {
    panel(ui, "findings", |ui| {
        ui.horizontal(|ui| {
            ui.label(icon(icons::CROSSHAIR, 16.0).color(charts::CYAN));
            ui.label(RichText::new("快速定位").strong().size(13.0));
            ui.label(
                RichText::new(format!("{} 条指标线索", snapshot.findings.len()))
                    .size(10.5)
                    .color(style::palette(ui).muted()),
            );
        });
        if snapshot.at.is_none() {
            ui.label(
                RichText::new("正在建立采样基线…")
                    .size(11.0)
                    .color(style::palette(ui).muted()),
            );
        } else if snapshot.findings.is_empty() {
            ui.label(RichText::new("暂未触发常见异常规则。可点击 CPU / 内存 / 线程卡片查看占用排名；短时或应用内部问题仍需进一步分析。").size(11.0).color(style::palette(ui).muted()));
        }
        egui::ScrollArea::vertical()
            .id_salt("finding-list")
            .max_height(160.0)
            .show(ui, |ui| {
                for finding in &snapshot.findings {
                    ui.horizontal(|ui| {
                        let tint = if finding.urgent {
                            charts::AMBER
                        } else {
                            charts::CYAN
                        };
                        ui.label(RichText::new("●").color(tint));
                        let width = (ui.available_width() - 68.0).max(60.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, 36.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_min_width(width);
                                ui.label(RichText::new(&finding.title).size(12.0).strong());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&finding.evidence)
                                            .size(10.5)
                                            .color(style::palette(ui).muted()),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        if style::secondary_button(ui, "定位").clicked() {
                            window.locate(finding.focus, snapshot);
                        }
                    })
                    .response
                    .on_hover_text(&finding.advice);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&finding.advice)
                                .size(10.5)
                                .color(style::palette(ui).muted()),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                }
            });
    });
    ui.add_space(12.0);
}

fn column_rects(row: Rect) -> [Rect; 6] {
    let fixed = [68.0, 0.0, 94.0, 110.0, 66.0, 62.0];
    let scale = (row.width() / 400.0).clamp(0.0, 1.0);
    let mut left = row.left();
    std::array::from_fn(|i| {
        let width = if i == 1 {
            (row.width() - 400.0).max(0.0)
        } else {
            fixed[i] * scale
        };
        let rect = Rect::from_min_size(egui::pos2(left, row.top()), Vec2::new(width, row.height()));
        left += width;
        rect
    })
}
fn cell_text(ui: &Ui, rect: Rect, text: String) {
    let palette = style::palette(ui);
    let mut job = egui::text::LayoutJob::simple_singleline(
        text,
        FontId::monospace(11.0),
        palette.text_soft(),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 10.0).max(0.0));
    let galley = ui.painter_at(rect).layout_job(job);
    ui.painter_at(rect).galley(
        egui::pos2(rect.left() + 5.0, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.text_soft(),
    );
}
pub(super) fn process_table(ui: &mut Ui, snapshot: &Snapshot, window: &mut ProcessWindow) {
    let mut activate = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("进程").size(14.0).strong());
        for (filter, label) in [
            (Filter::All, "全部"),
            (Filter::Cpu, "CPU 热点"),
            (Filter::Memory, "内存占用"),
            (Filter::Blocked, "阻塞 D"),
            (Filter::Zombie, "僵尸 Z"),
        ] {
            ui.selectable_value(&mut window.filter, filter, label);
        }
        let search = ui.add(
            egui::TextEdit::singleline(&mut window.query)
                .id(egui::Id::unique("diagnostic-query"))
                .hint_text("名称 / PID / PPID · Ctrl+F")
                .desired_width(230.0),
        );
        if window.find_requested {
            search.request_focus();
            search.scroll_to_me(Some(Align::Center));
            window.find_requested = false;
        }
        activate = (search.has_focus() || search.lost_focus())
            && ui.input(|input| input.key_pressed(egui::Key::Enter));
    });
    let query = window.query.trim().to_lowercase();
    let memory = snapshot
        .sample
        .as_ref()
        .map(|sample| sample.total_memory)
        .unwrap_or(0);
    let mut list: Vec<&Task> = snapshot
        .tasks
        .iter()
        .filter(|task| {
            (query.is_empty()
                || task.name.to_lowercase().contains(&query)
                || task.id.pid.to_string() == query
                || task.parent.to_string() == query)
                && match window.filter {
                    Filter::All => true,
                    Filter::Cpu => task.cpu.is_some_and(|v| v >= 20.0),
                    Filter::Memory => {
                        if memory > 0 {
                            task.rss >= memory / 100
                        } else {
                            task.rss > 0
                        }
                    }
                    Filter::Blocked => task.state == 'D',
                    Filter::Zombie => task.state == 'Z',
                }
        })
        .collect();
    list.sort_by(|a, b| {
        let order = match window.sort {
            Sort::Cpu => a.cpu.unwrap_or(-1.0).total_cmp(&b.cpu.unwrap_or(-1.0)),
            Sort::Memory => a.rss.cmp(&b.rss),
            Sort::Pid => a.id.pid.cmp(&b.id.pid),
            Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Sort::Threads => a.threads.cmp(&b.threads),
            Sort::State => a.state.cmp(&b.state),
        };
        let order = if window.descending {
            order.reverse()
        } else {
            order
        };
        order.then(a.id.pid.cmp(&b.id.pid))
    });
    if activate && let Some(task) = list.first() {
        window.selected = Some(task.id);
        window.reveal_detail = true;
    }
    let (header, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 27.0), Sense::hover());
    for ((sort, label), rect) in [
        (Sort::Pid, "PID"),
        (Sort::Name, "进程名称"),
        (Sort::Cpu, "CPU %"),
        (Sort::Memory, "RSS 内存"),
        (Sort::Threads, "线程"),
        (Sort::State, "状态"),
    ]
    .into_iter()
    .zip(column_rects(header))
    {
        let label = if window.sort == sort {
            format!("{label} {}", if window.descending { "↓" } else { "↑" })
        } else {
            label.into()
        };
        let response = ui.interact(
            rect,
            egui::Id::unique(("process-sort", sort as u8)),
            Sense::click(),
        );
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, 3.0, style::palette(ui).hover());
        }
        ui.painter().text(
            rect.left_center() + Vec2::new(5.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.0),
            if window.sort == sort {
                style::palette(ui).accent()
            } else {
                style::palette(ui).muted()
            },
        );
        if response.clicked() {
            if window.sort == sort {
                window.descending = !window.descending;
            } else {
                window.sort = sort;
                window.descending = !matches!(sort, Sort::Name | Sort::Pid | Sort::State);
            }
        }
    }
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("process-list")
        .max_height(if window.selected.is_some() {
            200.0
        } else {
            290.0
        })
        .auto_shrink([false, true])
        .min_scrolled_height(28.0)
        .show_rows(ui, 27.0, list.len(), |ui, rows| {
            for task in &list[rows] {
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 27.0), Sense::click());
                let palette = style::palette(ui);
                if window.selected == Some(task.id) {
                    ui.painter()
                        .rect_filled(rect, 3.0, style::alpha(palette.tokens.accent, 0.16));
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 3.0, palette.hover());
                }
                let columns = column_rects(rect);
                if let Some(value) = task.cpu {
                    let bar = Rect::from_min_max(
                        columns[2].left_bottom() + Vec2::new(4.0, -3.0),
                        columns[2].right_bottom() - Vec2::new(10.0, 1.0),
                    );
                    charts::meter(ui, bar, value, charts::CYAN);
                }
                let cells = [
                    task.id.pid.to_string(),
                    task.name.clone(),
                    cpu(task.cpu),
                    bytes(task.rss),
                    if snapshot.basic {
                        "—".into()
                    } else {
                        task.threads.to_string()
                    },
                    task.state.to_string(),
                ];
                for (rect, text) in columns.into_iter().zip(cells) {
                    cell_text(ui, rect, text);
                }
                if response
                    .on_hover_text(format!(
                        "{} · PID {} · PPID {}\n点击查看内存、I/O 与线程",
                        task.name, task.id.pid, task.parent
                    ))
                    .clicked()
                {
                    window.selected = Some(task.id);
                    window.reveal_detail = true;
                }
            }
        });
    if list.is_empty() {
        ui.label(
            RichText::new("没有匹配的进程；可切换到「全部」或清空筛选。")
                .size(11.0)
                .color(style::palette(ui).muted()),
        );
    }
    ui.label(
        RichText::new(format!(
            "显示 {} / {} 个进程 · 点击表头排序 · 点击行展开线程",
            list.len(),
            snapshot.tasks.len()
        ))
        .size(10.5)
        .color(style::palette(ui).muted()),
    );
}

pub(super) fn process_detail(
    ui: &mut Ui,
    task: &Task,
    detail: Option<&Detail>,
    snapshot: &Snapshot,
    window: &mut ProcessWindow,
    start: &mut impl FnMut(Option<String>, Target, String),
) {
    panel(ui, "process-detail", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&task.name).size(15.0).strong());
            ui.label(
                RichText::new(format!(
                    "PID {} · PPID {} · {}",
                    task.id.pid, task.parent, task.state
                ))
                .size(11.0)
                .color(style::palette(ui).muted()),
            );
            if style::ghost_button(ui, "查看父进程").clicked()
                && let Some(parent) = snapshot.tasks.iter().find(|p| p.id.pid == task.parent)
            {
                window.selected = Some(parent.id);
                window.reveal_detail = true;
            }
            if style::secondary_button(ui, "持续监控此进程").clicked() {
                start(
                    window.host.clone(),
                    Target::Process {
                        pid: Some(task.id.pid),
                        name: None,
                    },
                    task.name.clone(),
                );
            }
            if style::icon_button(ui, icons::X, "收起进程详情", true).clicked() {
                window.selected = None;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "CPU {}   RSS {}   {} 个线程",
                    cpu(task.cpu),
                    bytes(task.rss),
                    task.threads
                ))
                .size(12.0),
            );
        });
        if let Some(trend) = snapshot.history.processes.get(&task.id) {
            ui.columns(2, |uis| {
                uis[0].label(RichText::new("进程 CPU · 100% = 1 核").size(10.5));
                charts::plot(
                    &mut uis[0],
                    &trend.cpu.iter().copied().collect::<Vec<_>>(),
                    58.0,
                    charts::CYAN,
                    None,
                    "%",
                    &trend.times.iter().copied().collect::<Vec<_>>(),
                );
                uis[1].label(RichText::new("RSS 内存 · MiB").size(10.5));
                charts::plot(
                    &mut uis[1],
                    &trend
                        .memory
                        .iter()
                        .map(|v| Some(v / 1048576.0))
                        .collect::<Vec<_>>(),
                    58.0,
                    charts::PURPLE,
                    None,
                    " MiB",
                    &trend.times.iter().copied().collect::<Vec<_>>(),
                );
            });
        }
        if let Some(detail) = detail {
            ui.horizontal_wrapped(|ui| {
                for (key, value) in [
                    ("匿名内存", detail.anonymous.map(bytes)),
                    ("文件映射", detail.file_backed.map(bytes)),
                    ("Swap", detail.swap.map(bytes)),
                    (
                        "读取/s",
                        detail
                            .read_rate
                            .map(|v| crate::ui::remote_panel::format_bytes(v) + "/s"),
                    ),
                    (
                        "写入/s",
                        detail
                            .write_rate
                            .map(|v| crate::ui::remote_panel::format_bytes(v) + "/s"),
                    ),
                    (
                        "文件描述符",
                        detail.fds.map(|v| {
                            format!(
                                "{}{v} / {}",
                                if detail.fds_lower_bound { "≥" } else { "" },
                                detail
                                    .fd_limit
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "—".into())
                            )
                        }),
                    ),
                ] {
                    ui.label(
                        RichText::new(format!(
                            "{key} {}",
                            value.unwrap_or_else(|| "不可用".into())
                        ))
                        .size(11.0)
                        .color(style::palette(ui).muted()),
                    );
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "热点线程 · {}{} / {} · 按区间 CPU 排序",
                    if detail.threads_truncated {
                        "最多 "
                    } else {
                        ""
                    },
                    detail.threads.len(),
                    task.threads
                ))
                .strong()
                .size(12.0),
            );
            let mut threads: Vec<&Task> = detail.threads.iter().collect();
            threads.sort_by(|a, b| {
                b.cpu
                    .unwrap_or(-1.0)
                    .total_cmp(&a.cpu.unwrap_or(-1.0))
                    .then(a.id.pid.cmp(&b.id.pid))
            });
            let columns = |row: Rect| {
                let fixed = [66.0, 94.0, 48.0, 0.0, 0.0, 56.0];
                let free = (row.width() - 264.0).max(0.0);
                let mut left = row.left();
                std::array::from_fn::<_, 6, _>(|i| {
                    let width = if i == 3 || i == 4 {
                        free / 2.0
                    } else {
                        fixed[i]
                    };
                    let cell = Rect::from_min_size(
                        egui::pos2(left, row.top()),
                        Vec2::new(width, row.height()),
                    );
                    left += width;
                    cell
                })
            };
            let (header, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            for (rect, label) in columns(header).into_iter().zip([
                "TID",
                "CPU / 单核",
                "状态",
                "线程名称",
                "等待点",
                "",
            ]) {
                cell_text(ui, rect, label.into());
            }
            egui::ScrollArea::vertical()
                .id_salt("thread-list")
                .max_height(180.0)
                .min_scrolled_height((threads.len() as f32 * 30.0).clamp(30.0, 180.0))
                .auto_shrink([false, true])
                .show_rows(ui, 26.0, threads.len(), |ui, rows| {
                    for thread in &threads[rows] {
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 26.0),
                            Sense::hover(),
                        );
                        if response.hovered() {
                            ui.painter()
                                .rect_filled(rect, 3.0, style::palette(ui).hover());
                        }
                        let cells = columns(rect);
                        let values = [
                            thread.id.pid.to_string(),
                            cpu(thread.cpu),
                            thread.state.to_string(),
                            thread.name.clone(),
                            if thread.wait.is_empty() || thread.wait == "0" {
                                "不可用".into()
                            } else {
                                thread.wait.clone()
                            },
                        ];
                        for (rect, text) in cells.iter().copied().zip(values) {
                            cell_text(ui, rect, text);
                        }
                        if ui
                            .put(
                                cells[5],
                                egui::Button::new(RichText::new("监控").size(11.0)).frame(false),
                            )
                            .on_hover_text("为此 TID 创建只读监控")
                            .clicked()
                        {
                            start(
                                window.host.clone(),
                                Target::Thread {
                                    pid: task.id.pid,
                                    tid: thread.id.pid,
                                },
                                format!("{} · TID {}", task.name, thread.id.pid),
                            );
                        }
                        response.on_hover_text(format!(
                            "{} · TID {}\n等待点 {}",
                            thread.name, thread.id.pid, thread.wait
                        ));
                    }
                });
            ui.label(RichText::new("S / futex 等待通常正常；高 CPU + 热点线程、持续 D 状态或 PSI 升高才是进一步排查线索。").size(10.5).color(style::palette(ui).muted()));
        } else if !snapshot.basic {
            ui.label(
                RichText::new("正在采集线程和进程详情；权限不足的指标会显示为不可用。")
                    .size(11.0)
                    .color(style::palette(ui).muted()),
            );
        }
    });
}

pub(super) fn report(snapshot: &Snapshot, host: &str, selected: Option<Identity>) -> String {
    let mut out = format!(
        "omniTerm · 只读系统诊断快照\n目标：{host}\n采样时间：{}\n",
        crate::agent::service::iso_time(snapshot.captured)
    );
    if let Some(sample) = &snapshot.sample {
        out.push_str(&format!(
            "CPU {} · 内存 {:.1}% · 可用 {} · Load {:.2}/{:.2}/{:.2}\n",
            cpu(sample.cpu),
            sample.memory_percent(),
            bytes(sample.available_memory),
            sample.load[0],
            sample.load[1],
            sample.load[2]
        ));
    }
    if let Some(error) = &snapshot.error {
        out.push_str(&format!("注意：采样失败，以下为旧数据。{error}\n"));
    }
    for finding in &snapshot.findings {
        out.push_str(&format!(
            "\n{}\n{}\n建议：{}\n",
            finding.title, finding.evidence, finding.advice
        ));
    }
    if let Some(id) = selected
        && let Some(task) = snapshot.tasks.iter().find(|task| task.id == id)
    {
        out.push_str(&format!(
            "\n选中进程 {} · PID {} · PPID {} · CPU {} · RSS {}\n",
            task.name,
            id.pid,
            task.parent,
            cpu(task.cpu),
            bytes(task.rss)
        ));
        if let Some(detail) = snapshot
            .sample
            .as_ref()
            .and_then(|sample| sample.detail.as_ref())
            .filter(|detail| detail.id == id)
        {
            let mut threads: Vec<&Task> = detail.threads.iter().collect();
            threads.sort_by(|a, b| b.cpu.unwrap_or(0.0).total_cmp(&a.cpu.unwrap_or(0.0)));
            for thread in threads.iter().take(8) {
                out.push_str(&format!(
                    "  TID {} {} CPU {} 状态 {} 等待点 {}\n",
                    thread.id.pid,
                    thread.name,
                    cpu(thread.cpu),
                    thread.state,
                    thread.wait
                ));
            }
        }
    }
    let mut tasks: Vec<&Task> = snapshot.tasks.iter().collect();
    tasks.sort_by(|a, b| b.cpu.unwrap_or(0.0).total_cmp(&a.cpu.unwrap_or(0.0)));
    out.push_str("\nCPU Top 10（100%=1核）\n");
    for task in tasks.iter().take(10) {
        out.push_str(&format!(
            "PID {} PPID {} {} CPU {} RSS {} threads {} state {}\n",
            task.id.pid,
            task.parent,
            task.name,
            cpu(task.cpu),
            bytes(task.rss),
            task.threads,
            task.state
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnosis_report_preserves_host_and_selected_thread_identity() {
        let id = Identity { pid: 42, start: 9 };
        let task = Task {
            id,
            name: "demo".into(),
            cpu: Some(180.0),
            ..Default::default()
        };
        let detail = Detail {
            id,
            threads: vec![Task {
                id: Identity { pid: 43, start: 10 },
                name: "hot-worker".into(),
                cpu: Some(90.0),
                state: 'R',
                ..Default::default()
            }],
            ..Default::default()
        };
        let snapshot = Snapshot {
            tasks: vec![task],
            sample: Some(Sample {
                detail: Some(detail),
                ..Default::default()
            }),
            ..Default::default()
        };
        let text = report(&snapshot, "test-host", Some(id));
        assert!(text.contains("test-host"));
        assert!(text.contains("选中进程 demo"));
        assert!(text.contains("TID 43 hot-worker"));
        let text = report(
            &snapshot,
            "test-host",
            Some(Identity { pid: 42, start: 11 }),
        );
        assert!(!text.contains("TID 43"));
        let mut window = ProcessWindow::default();
        window.query.push_str("old-filter");
        window.locate(Focus::Cpu, &snapshot);
        assert_eq!(window.selected, Some(id));
        assert!(window.query.is_empty());
        assert!(window.reveal_detail);
    }

    #[test]
    fn long_process_names_fit_their_column_at_minimum_window_size() {
        for width in [612.0, 1164.0] {
            let ctx = egui::Context::default();
            let row = Rect::from_min_size(egui::pos2(12.0, 12.0), Vec2::new(width, 27.0));
            let columns = column_rects(row);
            assert!((columns[5].right() - row.right()).abs() < 0.01);
            for pair in columns.windows(2) {
                assert_eq!(pair[0].right(), pair[1].left());
            }
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(width + 24.0, 300.0),
                    )),
                    ..Default::default()
                },
                |ui| cell_text(ui, columns[1], "very-long-process-name-".repeat(30)),
            );
            for clipped in &output.shapes {
                if let egui::Shape::Text(text) = &clipped.shape {
                    assert!(columns[1].contains_rect(clipped.clip_rect));
                    assert!(text.pos.x + text.galley.size().x <= columns[1].right());
                }
            }
            output.drop_without_applying_deltas();
        }
    }
}
