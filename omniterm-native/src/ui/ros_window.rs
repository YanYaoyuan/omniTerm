// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! ROS graph and receive-side diagnostics, drawn with native egui/wgpu widgets.
use super::{
    monitor_charts as charts,
    style::{self, icon},
};
use crate::{
    icons,
    ros::{Config, Service},
};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, Ui, Vec2};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Topics,
    Nodes,
    Health,
    Logs,
}
pub struct Window {
    pub open: bool,
    host: Option<String>,
    setup: String,
    domain: String,
    local_only: Option<bool>,
    seconds: u64,
    expected: String,
    query: String,
    selected: String,
    tab: Tab,
    auto: bool,
    find_requested: bool,
    job: Option<String>,
    snapshot: Option<Arc<Value>>,
    error: Option<String>,
    at: Instant,
    history: VecDeque<(f64, Option<f64>)>,
    last_sample: Option<Value>,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            open: false,
            host: None,
            setup: String::new(),
            domain: String::new(),
            local_only: None,
            seconds: 3,
            expected: String::new(),
            query: String::new(),
            selected: String::new(),
            tab: Tab::Topics,
            auto: false,
            find_requested: false,
            job: None,
            snapshot: None,
            error: None,
            at: Instant::now(),
            history: VecDeque::new(),
            last_sample: None,
        }
    }
}
impl Window {
    pub fn open_for(&mut self, host: Option<String>) {
        if self.host != host {
            self.host = host;
            self.reset();
            self.setup.clear();
            self.domain.clear();
            self.local_only = None;
        }
        self.open = true;
    }
    fn reset(&mut self) {
        self.job = None;
        self.snapshot = None;
        self.error = None;
        self.auto = false;
        self.history.clear();
        self.last_sample = None;
        self.selected.clear();
    }
    fn start(&mut self, service: &Arc<Service>, sample: bool) {
        let config = (|| -> Result<Config, String> {
            Ok(Config {
                setup: (!self.setup.trim().is_empty()).then(|| self.setup.trim().to_string()),
                domain: if self.domain.trim().is_empty() {
                    None
                } else {
                    Some(
                        self.domain
                            .trim()
                            .parse()
                            .map_err(|_| "Domain ID 应为 0–232 的整数。")?,
                    )
                },
                local_only: self.local_only,
                seconds: self.seconds,
                topic: sample.then(|| self.selected.clone()),
                expected_hz: if sample && !self.expected.trim().is_empty() {
                    Some(
                        self.expected
                            .trim()
                            .parse()
                            .map_err(|_| "预期 Hz 应为正数。")?,
                    )
                } else {
                    None
                },
            })
        })();
        match config.and_then(|config| service.start_ui(self.host.as_deref(), &config)) {
            Ok(id) => {
                self.job = Some(id);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
}
fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("—")
}
fn number(value: &Value, key: &str, unit: &str) -> String {
    value[key]
        .as_f64()
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:.1}{unit}"))
        .unwrap_or_else(|| "—".into())
}
fn panel<R>(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = style::palette(ui);
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0, p.border))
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

pub fn show(
    window: &mut Window,
    ctx: &egui::Context,
    service: &Arc<Service>,
    hosts: &[(String, String)],
    mut resources: impl FnMut(Option<String>),
) {
    if !window.open {
        return;
    }
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("omniterm-ros"),egui::ViewportBuilder::default().with_title("omniTerm ROS 2").with_inner_size([1150.0,860.0]).with_min_inner_size([640.0,420.0]),|ctx,_|{
        if ctx.input(|i|i.viewport().close_requested()) {window.open=false;window.auto=false;window.job=None;return;}
        if let Some(id)=window.job.clone() {
            match service.handle("ros.result",json!({"requestId":id})) {
                Ok(result) if result["operation"]["status"]=="completed" => {
                    let snapshot=result["snapshot"].clone();
                    if snapshot["sample"]["topic"]==window.selected && snapshot["sample"]["status"]=="completed" {
                        window.history.push_back((snapshot["capturedAt"].as_f64().unwrap_or(0.0),snapshot["sample"]["hz"].as_f64()));
                        while window.history.len()>60 {window.history.pop_front();}
                        let mut sample=snapshot["sample"].clone();sample["capturedAt"]=snapshot["capturedAt"].clone();window.last_sample=Some(sample);
                    }
                    window.snapshot=Some(Arc::new(snapshot));window.job=None;window.at=Instant::now();
                },
                Ok(result) if result["operation"]["status"]=="failed" => {window.error=Some(text(&result["operation"],"error").into());window.job=None;window.auto=false;},
                Err(error)=>{window.error=Some(error);window.job=None;window.auto=false;},
                _=>{},
            }
        }
        if ctx.input_mut(|i|i.consume_key(egui::Modifiers::COMMAND,egui::Key::F)){window.tab=Tab::Topics;window.find_requested=true;}
        let p=style::palette_of(ctx);
        let mut run=None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.panel_bg).inner_margin(18)).show(ctx,|ui|{
            let old=(window.host.clone(),window.setup.clone(),window.domain.clone(),window.local_only);
            ui.horizontal_wrapped(|ui|{
                ui.label(icon(icons::BROADCAST,22.0).color(p.accent()));
                ui.label(RichText::new("ROS 2 工作台").size(20.0).strong());
                let label=window.host.as_ref().and_then(|id|hosts.iter().find(|(h,_)|h==id)).map(|(_,s)|s.as_str()).unwrap_or(if window.host.is_some(){"SSH 已断开"}else{"本机 · LOCAL"});
                egui::ComboBox::from_id_salt("ros-host").width(180.0).truncate().selected_text(label).show_ui(ui,|ui|{
                    ui.selectable_value(&mut window.host,None,"本机 · LOCAL");
                    for (id,label) in hosts {ui.selectable_value(&mut window.host,Some(id.clone()),label);}
                });
                if ui.add_enabled(window.job.is_none(),egui::Button::new("刷新图谱")).clicked(){run=Some(false);}
                ui.checkbox(&mut window.auto,"10s 自动刷新");
                if style::icon_button(ui,icons::CPU,"打开此主机的 CPU / 内存 / 线程诊断",true).clicked(){resources(window.host.clone());}
                if style::icon_button(ui,icons::COPY,"复制带主机和时间的 ROS 诊断 JSON",window.snapshot.is_some()).clicked(){
                    ui.ctx().copy_text(serde_json::to_string_pretty(&json!({"host":window.host.as_deref().unwrap_or("local"),"snapshot":window.snapshot.as_deref(),"lastTopicSample":window.last_sample})).unwrap_or_default());
                }
            });
            ui.horizontal_wrapped(|ui|{
                ui.label(RichText::new("ROS 环境").small().color(p.muted()));
                ui.add(egui::TextEdit::singleline(&mut window.setup).hint_text("自动选择 /opt/ros；或填写主机上的 setup.bash").desired_width(360.0));
                ui.label("Domain");ui.add(egui::TextEdit::singleline(&mut window.domain).hint_text("继承").desired_width(52.0));
                egui::ComboBox::from_id_salt("ros-discovery-scope").width(105.0).selected_text(match window.local_only{None=>"继承发现范围",Some(true)=>"仅本机发现",Some(false)=>"网络发现"}).show_ui(ui,|ui|{
                    ui.selectable_value(&mut window.local_only,None,"继承发现范围");
                    ui.selectable_value(&mut window.local_only,Some(true),"仅本机发现");
                    ui.selectable_value(&mut window.local_only,Some(false),"网络发现");
                });
            });
            if old!=(window.host.clone(),window.setup.clone(),window.domain.clone(),window.local_only) {
                let changed_host=old.0!=window.host;
                window.reset();
                if changed_host {window.setup.clear();window.domain.clear();window.local_only=None;}
                // Editing configuration never launches a probe until explicit refresh.
                window.error=Some("环境已修改；点击“刷新图谱”应用。".into());run=None;
            }
            ui.horizontal_wrapped(|ui|{
                let status=if window.job.is_some(){"正在发现 / 观察 · 只读"}else if window.error.is_some(){"需要检查 · 旧快照仅供参考"}else if window.snapshot.as_ref().is_some_and(|s|s["status"]=="unavailable"){"ROS 环境不可用"}else if window.snapshot.is_some(){"图谱快照 · 只读"}else{"准备发现 ROS 2"};
                ui.label(RichText::new(format!("● {status}")).size(11.0).color(charts::tone(ui,if window.error.is_some() || window.snapshot.as_ref().is_some_and(|s|s["status"]=="unavailable"){charts::AMBER}else{charts::GREEN})));
                if window.snapshot.is_some(){ui.label(RichText::new(format!("距今 {:.0}s",window.at.elapsed().as_secs_f64())).small().color(p.muted()));}
            });
            if let Some(error)=&window.error {ui.add(egui::Label::new(RichText::new(error).color(charts::tone(ui,charts::AMBER))).wrap());}
            ui.add_space(10.0);
            let snapshot=window.snapshot.clone();
            egui::ScrollArea::vertical().id_salt("ros-workbench").auto_shrink([false,false]).show(ui,|ui|{
                if let Some(s)=snapshot.as_deref() {
                    overview(ui,s);
                    if let Some(error)=s["error"].as_str(){ui.add(egui::Label::new(RichText::new(error).color(p.danger())).wrap());}
                    if s["status"]=="unavailable" {
                        ui.label("选择本机/机器人上的 ROS setup.bash；终端里的临时 export、工作目录和容器环境不会自动继承。");
                        for setup in rows(&s["environment"],"availableSetups") {if let Some(path)=setup.as_str() && ui.button(path).clicked(){window.setup=path.into();window.error=None;run=Some(false);}}
                    }
                    ui.add_space(10.0);
                    clues(ui,s,window);
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui|{
                        for (tab,label) in [(Tab::Topics,"Topics"),(Tab::Nodes,"节点"),(Tab::Health,"硬件诊断"),(Tab::Logs,"WARN / ERROR")]{ui.selectable_value(&mut window.tab,tab,label);}
                        let search=ui.add(egui::TextEdit::singleline(&mut window.query).hint_text("搜索 Topic / 节点 / 诊断 · Ctrl+F").desired_width(260.0));
                        if window.find_requested {search.request_focus();window.find_requested=false;}
                        if (search.has_focus() || search.lost_focus()) && ui.input(|i|i.key_pressed(egui::Key::Enter)) && window.tab==Tab::Topics {
                            let q=window.query.to_lowercase();
                            if let Some(topic)=rows(s,"topics").iter().find(|t|text(t,"name").to_lowercase().contains(&q)){select(window,text(topic,"name"));}
                        }
                    });
                    ui.add_space(6.0);
                    match window.tab {
                        Tab::Topics=>topics(ui,s,window),
                        Tab::Nodes=>nodes(ui,s,&window.query),
                        Tab::Health=>health(ui,s,&window.query),
                        Tab::Logs=>logs(ui,s,&window.query),
                    }
                    if !window.selected.is_empty(){
                        ui.add_space(12.0);
                        panel(ui,"ros-selected",|ui|{
                            ui.horizontal_wrapped(|ui|{ui.label(RichText::new(&window.selected).monospace().strong());
                                if ui.add_enabled(window.job.is_none(),egui::Button::new("测量此 Topic")).clicked(){run=Some(true);}
                                egui::ComboBox::from_id_salt("ros-seconds").selected_text(format!("{}s 窗口",window.seconds)).show_ui(ui,|ui|{for n in [2,3,5,10]{ui.selectable_value(&mut window.seconds,n,format!("{n}s"));}});
                                ui.label("预期 Hz");ui.add(egui::TextEdit::singleline(&mut window.expected).hint_text("可选").desired_width(60.0));
                            });
                            if let Some(topic)=rows(s,"topics").iter().find(|t|t["name"]==window.selected){
                                flow(ui,topic);
                                qos_details(ui,topic);
                            }
                            if let Some(sample)=window.last_sample.as_ref().filter(|v|v["topic"]==window.selected){sample_metrics(ui,sample,&window.history);}
                            if s["sample"]["topic"]==window.selected && let Some(error)=s["sample"]["error"].as_str(){ui.label(RichText::new(error).color(p.danger()));}
                            ui.label(RichText::new("按需订阅 · BEST_EFFORT / VOLATILE · 接收频率受观察端与网络影响；未测量端到端延迟。").small().color(p.muted()));
                        });
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new("节点不等于进程；当前不推测 PID。图谱与诊断仅代表本次观察，空结果不表示机器人健康。关闭窗口后不再触发采样，已发起的短时观察会完成。").small().color(p.muted()));
                }else{
                    panel(ui,"ros-empty",|ui|{ui.label(RichText::new("连接机器人，查看数据链路").size(22.0).strong());ui.label("发现节点和 Topic，检查发布 / 订阅关系与 QoS，按需测量传感器频率。");ui.add_space(12.0);ui.label("SSH 复用已登录连接 · 不向终端发送按键 · 不安装远程软件");});
                }
            });
        });
        if window.job.is_none() && (run.is_some() || window.snapshot.is_none() && window.error.is_none() || window.auto && window.at.elapsed()>=Duration::from_secs(10)) {
            window.start(service,run.unwrap_or(false));
        }
        if window.job.is_some() || window.auto {ctx.request_repaint_after(Duration::from_millis(200));}
        else if window.snapshot.is_some(){ctx.request_repaint_after(Duration::from_secs(1));}
    });
}

fn overview(ui: &mut Ui, s: &Value) {
    let p = style::palette(ui);
    let env = &s["environment"];
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("ROS {}", text(env, "distro"))).strong());
        ui.label(format!(
            "Domain {} · {} · LOCALHOST_ONLY={}",
            text(env, "domainId"),
            text(env, "rmw"),
            text(env, "localOnly")
        ));
        if let Some(path) = env["setup"].as_str().filter(|s| !s.is_empty()) {
            ui.label(RichText::new(path).small().color(p.muted()));
        }
    });
    ui.add_space(8.0);
    let metrics = [
        ("节点", rows(s, "nodes").len().to_string(), charts::CYAN),
        (
            "Topics",
            rows(s, "topics").len().to_string(),
            charts::PURPLE,
        ),
        (
            "诊断消息",
            rows(s, "diagnostics").len().to_string(),
            charts::GREEN,
        ),
        (
            "检查线索",
            rows(s, "findings").len().to_string(),
            charts::AMBER,
        ),
    ];
    let n = if ui.available_width() < 850.0 { 2 } else { 4 };
    for chunk in metrics.chunks(n) {
        ui.columns(n, |cols| {
            for (col, (label, value, tint)) in cols.iter_mut().zip(chunk) {
                panel(col, label, |ui| {
                    ui.label(RichText::new(*label).small().color(p.muted()));
                    ui.label(
                        RichText::new(value)
                            .size(28.0)
                            .color(charts::tone(ui, *tint)),
                    );
                });
            }
        });
        ui.add_space(6.0);
    }
    if s["truncated"] == true {
        ui.label(
            RichText::new("结果达到采集上限，当前列表和线索只覆盖部分图谱 / 消息。")
                .color(charts::tone(ui, charts::AMBER)),
        );
    }
}
fn clues(ui: &mut Ui, s: &Value, w: &mut Window) {
    panel(ui, "ros-clues", |ui| {
        ui.label(RichText::new("链路检查").strong());
        let findings = rows(s, "findings");
        if findings.is_empty() {
            ui.label("本次观察未形成明确异常线索；可选中传感器 Topic 测量频率。");
        }
        for finding in findings.iter().take(6) {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(text(finding, "title")).color(charts::tone(ui, charts::AMBER)),
                );
                if let Some(topic) = finding["topic"].as_str()
                    && ui.small_button("定位 Topic").clicked()
                {
                    select(w, topic);
                    w.query = topic.into();
                    w.tab = Tab::Topics;
                }
            });
            ui.add(egui::Label::new(RichText::new(text(finding, "evidence")).small()).wrap());
            ui.add(
                egui::Label::new(
                    RichText::new(text(finding, "advice"))
                        .small()
                        .color(style::palette(ui).muted()),
                )
                .wrap(),
            );
            ui.add_space(4.0);
        }
        if findings.len() > 6 {
            ui.label(format!(
                "另有 {} 条，复制诊断 JSON 查看完整列表。",
                findings.len() - 6
            ));
        }
    });
}
fn select(w: &mut Window, name: &str) {
    if w.selected != name {
        w.selected = name.into();
        w.last_sample = None;
        w.history.clear();
    }
}
fn topic_columns(rect: egui::Rect) -> [egui::Rect; 3] {
    let a = rect.left() + rect.width() * 0.45;
    let b = rect.left() + rect.width() * 0.60;
    [
        egui::Rect::from_min_max(rect.min, egui::pos2(a, rect.bottom())),
        egui::Rect::from_min_max(egui::pos2(a, rect.top()), egui::pos2(b, rect.bottom())),
        egui::Rect::from_min_max(egui::pos2(b, rect.top()), rect.max),
    ]
}
fn topics(ui: &mut Ui, s: &Value, w: &mut Window) {
    let q = w.query.to_lowercase();
    let list: Vec<_> = rows(s, "topics")
        .iter()
        .filter(|t| {
            text(t, "name").to_lowercase().contains(&q)
                || rows(t, "types")
                    .iter()
                    .any(|t| t.as_str().unwrap_or("").to_lowercase().contains(&q))
        })
        .collect();
    let p = style::palette(ui);
    let paint_row = |ui: &mut Ui, rect: egui::Rect, labels: [&str; 3], muted: bool| {
        let columns = topic_columns(rect);
        for (cell, label) in columns.into_iter().zip(labels) {
            ui.painter().with_clip_rect(cell.shrink(4.0)).text(
                egui::pos2(cell.left() + 5.0, cell.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::monospace(11.0),
                if muted { p.muted() } else { p.text() },
            );
        }
    };
    let (header, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 23.0), egui::Sense::hover());
    paint_row(ui, header, ["TOPIC", "发布 → 订阅", "消息类型"], true);
    egui::ScrollArea::vertical()
        .id_salt("ros-topics")
        .max_height(250.0)
        .auto_shrink([false, true])
        .show_rows(ui, 27.0, list.len(), |ui, range| {
            for i in range {
                let t = list[i];
                let name = text(t, "name");
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 25.0),
                    egui::Sense::click(),
                );
                if w.selected == name || response.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        3,
                        if w.selected == name {
                            p.accent().gamma_multiply(0.18)
                        } else {
                            p.panel_soft
                        },
                    );
                }
                let endpoints = format!("{} → {}", t["publisherCount"], t["subscriberCount"]);
                let types = rows(t, "types")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                paint_row(ui, rect, [name, &endpoints, &types], false);
                if response.on_hover_text(format!("{name}\n{types}")).clicked() {
                    select(w, name);
                }
            }
        });
    ui.label(
        RichText::new(format!(
            "显示 {} / {} 个 Topics · 点击查看链路和测量频率",
            list.len(),
            rows(s, "topics").len()
        ))
        .small()
        .color(p.muted()),
    );
}
fn nodes(ui: &mut Ui, s: &Value, query: &str) {
    let q = query.to_lowercase();
    let list: Vec<_> = rows(s, "nodes")
        .iter()
        .filter(|n| text(n, "name").to_lowercase().contains(&q))
        .collect();
    egui::ScrollArea::vertical()
        .id_salt("ros-nodes")
        .max_height(280.0)
        .show_rows(ui, 25.0, list.len(), |ui, r| {
            for i in r {
                let n = list[i];
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(text(n, "name")).monospace());
                    if n["lifecycleAvailable"] == true {
                        ui.label(
                            RichText::new("Lifecycle 接口可用 · 状态未读取")
                                .small()
                                .color(charts::tone(ui, charts::PURPLE)),
                        );
                    }
                    ui.label(
                        RichText::new("PID 未关联")
                            .small()
                            .color(style::palette(ui).muted()),
                    );
                });
            }
        });
}
fn health(ui: &mut Ui, s: &Value, query: &str) {
    if rows(s, "diagnostics").is_empty() {
        ui.label("观察窗口内未收到 /diagnostics 或 /diagnostics_agg；不代表设备正常。");
    }
    for d in rows(s, "diagnostics").iter().filter(|d| {
        text(d, "name")
            .to_lowercase()
            .contains(&query.to_lowercase())
    }) {
        ui.horizontal_wrapped(|ui| {
            let level = d["level"].as_u64().unwrap_or(3);
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    ["OK", "WARN", "ERROR", "STALE"][level.min(3) as usize],
                    text(d, "name")
                ))
                .color(charts::tone(
                    ui,
                    if level == 0 {
                        charts::GREEN
                    } else {
                        charts::AMBER
                    },
                )),
            );
            ui.label(text(d, "message"));
        });
        for v in rows(d, "values") {
            ui.label(
                RichText::new(format!("{}: {}", text(v, "key"), text(v, "value")))
                    .small()
                    .monospace(),
            );
        }
        ui.separator();
    }
}
fn logs(ui: &mut Ui, s: &Value, query: &str) {
    if rows(s, "logs").is_empty() {
        ui.label("观察窗口内未收到 WARN / ERROR 日志；不读取完整终端历史。");
    }
    for log in rows(s, "logs")
        .iter()
        .filter(|v| v.to_string().to_lowercase().contains(&query.to_lowercase()))
    {
        ui.label(
            RichText::new(format!("[{}] {}", log["level"], text(log, "node")))
                .color(charts::tone(ui, charts::AMBER)),
        );
        ui.add(egui::Label::new(text(log, "message")).wrap());
        ui.separator();
    }
}
fn flow(ui: &mut Ui, topic: &Value) {
    let p = style::palette(ui);
    let pubs = rows(topic, "publishers");
    let subs = rows(topic, "subscribers");
    let count = pubs.len().max(subs.len()).clamp(1, 4);
    let height = 48.0 * count as f32 + 42.0;
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let width = rect.width() * 0.28;
    let center = egui::Rect::from_center_size(rect.center(), Vec2::new(width, 52.0));
    let painter = ui.painter();
    let box_at = |rect: egui::Rect, label: &str, tint: Color32| {
        painter.rect_filled(rect, 5, p.panel_soft);
        painter.rect_stroke(
            rect,
            5,
            Stroke::new(1.0, charts::tone(ui, tint)),
            egui::StrokeKind::Inside,
        );
        let clipped = painter.with_clip_rect(rect.shrink(5.0));
        clipped.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(10.5),
            p.text(),
        );
    };
    for (side, items, tint) in [(false, pubs, charts::CYAN), (true, subs, charts::PURPLE)] {
        for (i, item) in items.iter().take(4).enumerate() {
            let y = rect.top() + 30.0 + i as f32 * 48.0;
            let x = if side {
                rect.right() - width * 0.5
            } else {
                rect.left() + width * 0.5
            };
            let cell = egui::Rect::from_center_size(egui::pos2(x, y), Vec2::new(width, 32.0));
            let (a, b) = if side {
                (center.right_center(), cell.left_center())
            } else {
                (cell.right_center(), center.left_center())
            };
            painter.line_segment([a, b], Stroke::new(1.5, charts::tone(ui, tint)));
            painter.circle_filled(b, 3.0, charts::tone(ui, tint));
            box_at(cell, text(item, "node"), tint);
        }
    }
    box_at(center, text(topic, "name"), charts::GREEN);
    painter.text(
        rect.left_top(),
        Align2::LEFT_TOP,
        format!("发布者 {}", topic["publisherCount"]),
        FontId::proportional(10.5),
        p.muted(),
    );
    painter.text(
        rect.right_top(),
        Align2::RIGHT_TOP,
        format!("订阅者 {}", topic["subscriberCount"]),
        FontId::proportional(10.5),
        p.muted(),
    );
}
fn qos_details(ui: &mut Ui, topic: &Value) {
    egui::CollapsingHeader::new("端点 QoS · 每侧图示最多 4 个，展开看详情")
        .id_salt("ros-qos")
        .show(ui, |ui| {
            for (key, label) in [("publishers", "PUB"), ("subscribers", "SUB")] {
                for e in rows(topic, key) {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{label} {} · {} / {} · depth {}",
                                text(e, "node"),
                                text(e, "reliability"),
                                text(e, "durability"),
                                e["depth"]
                            ))
                            .monospace()
                            .small(),
                        )
                        .wrap(),
                    );
                }
            }
        });
}
fn sample_metrics(ui: &mut Ui, s: &Value, history: &VecDeque<(f64, Option<f64>)>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    if let Some(at) = s["capturedAt"].as_f64() {
        ui.label(
            RichText::new(format!(
                "上次测量距今约 {:.0}s（主机墙钟）",
                (now - at).max(0.0)
            ))
            .small()
            .color(style::palette(ui).muted()),
        );
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(number(s, "hz", " Hz"))
                .size(26.0)
                .color(charts::tone(ui, charts::CYAN)),
        );
        ui.label(format!(
            "{} 条 / {} · 间隔抖动 {} · 最大间隔 {}",
            s["messages"],
            number(s, "windowSeconds", "s"),
            number(s, "jitterMs", "ms"),
            number(s, "maxGapMs", "ms")
        ));
    });
    ui.label(format!(
        "接收带宽 {} /s",
        super::remote_panel::format_bytes(s["bytesPerSecond"].as_f64().unwrap_or(0.0))
    ));
    let series = rows(s, "rateSeries");
    let (values, times) = if series.is_empty() {
        (
            history.iter().map(|(_, v)| *v).collect::<Vec<_>>(),
            history.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        )
    } else {
        let start = s["startedAt"].as_f64().unwrap_or(0.0);
        ui.label(
            RichText::new("本次观察窗口 · 滚动 1s 接收频率")
                .small()
                .color(style::palette(ui).muted()),
        );
        (
            series.iter().map(|v| v["hz"].as_f64()).collect(),
            series
                .iter()
                .map(|v| start + v["offsetSeconds"].as_f64().unwrap_or(0.0))
                .collect(),
        )
    };
    charts::plot(ui, &values, 70.0, charts::CYAN, None, " Hz", &times);
    if s["measurementLimited"] == true {
        ui.label(
            RichText::new("消息数量达到上限；此次频率测量不完整。")
                .color(charts::tone(ui, charts::AMBER)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_and_topic_columns_stay_inside_small_viewports() {
        for width in [580.0, 760.0, 1100.0] {
            let ctx = egui::Context::default();
            let _ = ctx.run_ui(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(width,800.0))),..Default::default()},|ui|{
                let rect=ui.available_rect_before_wrap();let cols=topic_columns(rect);
                assert_eq!(cols[0].left(),rect.left());assert_eq!(cols[2].right(),rect.right());assert_eq!(cols[0].right(),cols[1].left());
                let topic=json!({"name":format!("/{}","very_long_topic".repeat(30)),"publisherCount":64,"subscriberCount":64,"publishers":[{"node":"/long_publisher_name"}],"subscribers":[{"node":"/long_subscriber_name"}]});
                flow(ui,&topic);assert!(ui.min_rect().right()<=rect.right()+0.5);
            });
        }
    }
}
