// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! Native, theme-aware monitoring charts; gaps stay gaps and unknown is never zero.
use super::style;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

pub const CYAN: Color32 = Color32::from_rgb(47, 185, 212);
pub const PURPLE: Color32 = Color32::from_rgb(165, 124, 238);
pub const AMBER: Color32 = Color32::from_rgb(228, 166, 64);
pub const GREEN: Color32 = Color32::from_rgb(67, 181, 129);

pub fn tone(ui: &Ui, color: Color32) -> Color32 {
    if style::palette(ui).light {
        Color32::from_rgb(
            (color.r() as f32 * 0.68) as u8,
            (color.g() as f32 * 0.68) as u8,
            (color.b() as f32 * 0.68) as u8,
        )
    } else {
        color
    }
}

pub fn plot(
    ui: &mut Ui,
    values: &[Option<f64>],
    height: f32,
    tint: Color32,
    ceiling: Option<f64>,
    unit: &str,
    times: &[f64],
) {
    let tint = tone(ui, tint);
    let palette = style::palette(ui);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let graph = rect.shrink2(Vec2::new(4.0, 6.0));
    let painter = ui.painter_at(rect);
    let low = if ceiling.is_some() {
        0.0
    } else {
        values
            .iter()
            .flatten()
            .filter(|v| v.is_finite())
            .copied()
            .fold(0.0, f64::min)
    };
    let high = ceiling
        .filter(|v| v.is_finite())
        .unwrap_or_else(|| {
            values
                .iter()
                .flatten()
                .filter(|v| v.is_finite())
                .copied()
                .fold(1.0, f64::max)
                * 1.12
        })
        .clamp(1.0, f64::MAX);
    let scale = high.abs().max(low.abs()).max(1.0);
    for step in 0..=3 {
        let y = graph.bottom() - graph.height() * step as f32 / 3.0;
        painter.hline(graph.x_range(), y, Stroke::new(1.0, palette.border));
    }
    let timed = times.len() == values.len()
        && times.len() >= 2
        && times.iter().all(|v| v.is_finite())
        && times.windows(2).all(|w| w[1] >= w[0])
        && (times[times.len() - 1] - times[0]).is_finite()
        && times[times.len() - 1] > times[0];
    let point = |i: usize, value: f64| {
        let x = if timed {
            ((times[i] - times[0]) / (times[times.len() - 1] - times[0])) as f32
        } else {
            i as f32 / values.len().saturating_sub(1).max(1) as f32
        };
        let y =
            ((value / scale - low / scale) / (high / scale - low / scale)).clamp(0.0, 1.0) as f32;
        Pos2::new(
            graph.left() + graph.width() * x,
            graph.bottom() - y * graph.height(),
        )
    };
    let mut last = None;
    for (i, value) in values.iter().enumerate() {
        let Some(value) = value.filter(|v| v.is_finite()) else {
            last = None;
            continue;
        };
        let p = point(i, value);
        if let Some(previous) = last {
            let mut mesh = egui::Mesh::default();
            for (pos, color) in [
                (previous, tint.gamma_multiply(0.20)),
                (p, tint.gamma_multiply(0.20)),
                (Pos2::new(p.x, graph.bottom()), Color32::TRANSPARENT),
                (Pos2::new(previous.x, graph.bottom()), Color32::TRANSPARENT),
            ] {
                mesh.colored_vertex(pos, color);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(egui::Shape::mesh(mesh));
            painter.line_segment([previous, p], Stroke::new(5.0, tint.gamma_multiply(0.09)));
            painter.line_segment([previous, p], Stroke::new(1.8, tint));
        }
        last = Some(p);
    }
    if let Some(p) = last {
        painter.circle_filled(p, 3.0, tint);
    }
    if response.hovered()
        && let Some(pointer) = response.hover_pos()
        && !values.is_empty()
    {
        let fraction = ((pointer.x - graph.left()) / graph.width()).clamp(0.0, 1.0);
        let i = if timed {
            let target = times[0] + fraction as f64 * (times[times.len() - 1] - times[0]);
            times
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (**a - target).abs().total_cmp(&(**b - target).abs()))
                .map(|(i, _)| i)
                .unwrap_or(0)
        } else {
            (fraction * values.len().saturating_sub(1) as f32).round() as usize
        };
        let x = point(i, 0.0).x;
        painter.vline(x, graph.y_range(), Stroke::new(1.0, palette.muted()));
        response.on_hover_text(
            values[i]
                .filter(|v| v.is_finite())
                .map(|v| {
                    format!(
                        "采样 {} / {} · {v:.1}{unit}{}",
                        i + 1,
                        values.len(),
                        if timed {
                            format!(" · 距最新采样 {:.1}s", times[times.len() - 1] - times[i])
                        } else {
                            String::new()
                        }
                    )
                })
                .unwrap_or_else(|| "该次采样无有效区间值".into()),
        );
    }
    if values.iter().flatten().count() < 2 {
        painter.text(
            graph.center(),
            Align2::CENTER_CENTER,
            "等待下一次有效采样…",
            FontId::proportional(11.0),
            palette.muted(),
        );
    }
}

pub fn ring(ui: &Ui, center: Pos2, radius: f32, value: Option<f64>, tint: Color32) {
    let tint = tone(ui, tint);
    let palette = style::palette(ui);
    let start = std::f32::consts::PI * 0.75;
    let sweep = std::f32::consts::PI * 1.5;
    let arc = |fraction: f32| {
        (0..=48)
            .map(|i| {
                let a = start + sweep * fraction * i as f32 / 48.0;
                center + Vec2::new(a.cos(), a.sin()) * radius
            })
            .collect::<Vec<_>>()
    };
    ui.painter().add(egui::Shape::line(
        arc(1.0),
        Stroke::new(5.0, palette.border_strong),
    ));
    if let Some(value) = value {
        ui.painter().add(egui::Shape::line(
            arc((value / 100.0).clamp(0.0, 1.0) as f32),
            Stroke::new(5.0, tint),
        ));
    }
}

pub fn meter(ui: &Ui, rect: Rect, value: f64, tint: Color32) {
    let tint = tone(ui, tint);
    ui.painter()
        .rect_filled(rect, 2.0, style::palette(ui).border);
    let fill = Rect::from_min_size(
        rect.min,
        Vec2::new(
            rect.width() * (value / 100.0).clamp(0.0, 1.0) as f32,
            rect.height(),
        ),
    );
    ui.painter().rect_filled(fill, 2.0, tint);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_negative_fields_and_extreme_samples_never_emit_nan_geometry() {
        let ctx = egui::Context::default();
        let values = [
            Some(f64::MAX),
            Some(-f64::MAX),
            None,
            Some(f64::NAN),
            Some(0.0),
        ];
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                plot(
                    ui,
                    &values,
                    100.0,
                    CYAN,
                    None,
                    "",
                    &[1.0, 2.0, 3.0, 4.0, 5.0],
                )
            },
        );
        let mut meshes = 0;
        for clipped in &output.shapes {
            match &clipped.shape {
                egui::Shape::Mesh(mesh) => {
                    meshes += 1;
                    assert!(
                        mesh.vertices
                            .iter()
                            .all(|v| v.pos.x.is_finite() && v.pos.y.is_finite())
                    );
                }
                egui::Shape::LineSegment { points, .. } => {
                    assert!(points.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
                }
                _ => {}
            }
        }
        assert!(meshes > 0);
        output.drop_without_applying_deltas();
    }
}
