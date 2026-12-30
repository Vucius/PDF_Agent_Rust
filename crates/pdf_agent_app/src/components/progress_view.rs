use crate::easing::CubicBezier;
use crate::message::Message;
use crate::theme::{BOLD_FONT, DARK_PALETTE};
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke};
use iced::widget::{column, container, row, text, Space};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};
use pdf_agent_core::pipeline::job_event::JobProgress;
use pdf_agent_core::pipeline::stage::PipelineStage;

const PIPELINE_STEPS: [(&str, usize); 5] = [
    ("Load", 0),
    ("Layout", 1),
    ("OCR", 2),
    ("Process", 3),
    ("Render", 4),
];

/// Maps `(stage, current_page, total_pages)` into a smooth normalized `[0.0, 1.0]`
/// target progress value so stage transitions and per-page ticks progress continuously.
pub fn stage_target_progress(stage: PipelineStage, current_page: usize, total_pages: usize) -> f32 {
    let page_frac = if total_pages > 0 {
        (current_page as f32 / total_pages as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    match stage {
        PipelineStage::Idle => 0.03,
        PipelineStage::LoadingPdf => 0.06 + 0.08 * page_frac,
        PipelineStage::LayoutAnalysis => 0.14 + 0.28 * page_frac,
        PipelineStage::Ocr => 0.42 + 0.36 * page_frac,
        PipelineStage::RunningProcessors => 0.80 + 0.12 * page_frac,
        PipelineStage::Rendering => 0.92 + 0.06 * page_frac,
        PipelineStage::Completed => 1.0,
        PipelineStage::Failed => 0.0,
    }
}

fn active_step_index(stage: PipelineStage) -> Option<usize> {
    match stage {
        PipelineStage::Idle | PipelineStage::LoadingPdf => Some(0),
        PipelineStage::LayoutAnalysis => Some(1),
        PipelineStage::Ocr => Some(2),
        PipelineStage::RunningProcessors => Some(3),
        PipelineStage::Rendering => Some(4),
        PipelineStage::Completed => Some(5),
        PipelineStage::Failed => None,
    }
}

fn stage_label(stage: PipelineStage) -> &'static str {
    match stage {
        PipelineStage::Idle => "Initializing pipeline…",
        PipelineStage::LoadingPdf => "Loading PDF document",
        PipelineStage::LayoutAnalysis => "Analyzing page layout",
        PipelineStage::Ocr => "Running OCR recognition",
        PipelineStage::RunningProcessors => "Structuring Markdown AST",
        PipelineStage::Rendering => "Rendering output",
        PipelineStage::Completed => "Completed",
        PipelineStage::Failed => "Failed",
    }
}

struct ProgressBarCanvas {
    progress: f32,
    pulse_phase: f32,
    completed: bool,
}

impl canvas::Program<Message> for ProgressBarCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let width = bounds.width.max(1.0);
        let height = bounds.height.max(1.0);
        let radius = (height * 0.5).min(width * 0.5);

        // Background track pill.
        draw_pill(
            &mut frame,
            0.0,
            0.0,
            width,
            height,
            radius,
            DARK_PALETTE.border,
        );

        // Filled progress pill.
        let fill_w = (width * self.progress.clamp(0.0, 1.0)).max(if self.progress > 0.0 {
            height
        } else {
            0.0
        });
        if fill_w > 0.5 {
            let fill_color = if self.completed {
                DARK_PALETTE.success
            } else {
                DARK_PALETTE.primary
            };
            draw_pill(&mut frame, 0.0, 0.0, fill_w, height, radius, fill_color);

            // Subtle eased highlight gliding along the active fill while converting.
            if !self.completed && fill_w > height * 2.0 {
                let eased_phase = CubicBezier::EASE_IN_OUT.sample(self.pulse_phase % 1.0);
                let glow_w = (fill_w * 0.28).clamp(18.0, 72.0);
                let travel = (fill_w - glow_w).max(0.0);
                let glow_x = travel * eased_phase;
                let glow_color = Color::from_rgba(1.0, 1.0, 1.0, 0.22);
                draw_pill(
                    &mut frame,
                    glow_x,
                    1.0,
                    glow_w,
                    (height - 2.0).max(2.0),
                    ((height - 2.0) * 0.5).max(1.0),
                    glow_color,
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

struct StageStepperCanvas {
    active_step: Option<usize>,
    pulse_phase: f32,
}

impl canvas::Program<Message> for StageStepperCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let count = PIPELINE_STEPS.len();
        let pad_x = 18.0_f32;
        let usable_w = (bounds.width - pad_x * 2.0).max(1.0);
        let cy = bounds.height * 0.5;
        let node_r = 6.5_f32;
        let active_idx = self.active_step.unwrap_or(0);

        let x_for = |i: usize| -> f32 { pad_x + usable_w * (i as f32 / (count - 1) as f32) };

        // Connecting segments.
        for i in 0..(count - 1) {
            let x0 = x_for(i) + node_r + 2.0;
            let x1 = x_for(i + 1) - node_r - 2.0;
            if x1 <= x0 {
                continue;
            }
            let seg_color = if i < active_idx {
                DARK_PALETTE.success
            } else {
                DARK_PALETTE.border
            };
            let line = Path::line(Point::new(x0, cy), Point::new(x1, cy));
            frame.stroke(
                &line,
                Stroke::default().with_color(seg_color).with_width(2.5),
            );
        }

        // Step nodes.
        for i in 0..count {
            let center = Point::new(x_for(i), cy);
            if i < active_idx {
                frame.fill(&Path::circle(center, node_r), DARK_PALETTE.success);
            } else if i == active_idx && self.active_step.is_some() {
                let pulse = (self.pulse_phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                let halo_r = node_r + 3.0 + 2.5 * pulse;
                let halo_alpha = 0.28 - 0.14 * pulse;
                frame.fill(
                    &Path::circle(center, halo_r),
                    Color::from_rgba(
                        DARK_PALETTE.primary.r,
                        DARK_PALETTE.primary.g,
                        DARK_PALETTE.primary.b,
                        halo_alpha,
                    ),
                );
                frame.fill(&Path::circle(center, node_r), DARK_PALETTE.primary);
            } else {
                frame.fill(&Path::circle(center, node_r - 1.0), DARK_PALETTE.surface);
                frame.stroke(
                    &Path::circle(center, node_r - 1.0),
                    Stroke::default()
                        .with_color(DARK_PALETTE.border)
                        .with_width(2.0),
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

fn draw_pill(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
    let r = r.min(w * 0.5).min(h * 0.5);
    if w <= r * 2.0 + 0.5 {
        frame.fill(
            &Path::circle(Point::new(x + w * 0.5, y + h * 0.5), r),
            color,
        );
        return;
    }
    let left_cap = Path::circle(Point::new(x + r, y + h * 0.5), r);
    let right_cap = Path::circle(Point::new(x + w - r, y + h * 0.5), r);
    let middle = Path::rectangle(Point::new(x + r, y), Size::new(w - 2.0 * r, h));
    frame.fill(&left_cap, color);
    frame.fill(&right_cap, color);
    frame.fill(&middle, color);
}

pub fn view<'a>(
    file_path: &'a std::path::Path,
    progress: &'a JobProgress,
    smoothed_progress: f32,
    pulse_phase: f32,
) -> Element<'a, Message> {
    let file_name = file_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Document.pdf".to_string());
    let clamped = smoothed_progress.clamp(0.0, 1.0);
    let pct = (clamped * 100.0).round() as u32;
    let active_step = active_step_index(progress.stage);
    let completed = matches!(progress.stage, PipelineStage::Completed);

    let header = row![
        text("Converting PDF").size(22).font(BOLD_FONT),
        Space::with_width(Length::Fill),
        text(format!("{}%", pct))
            .size(22)
            .font(BOLD_FONT)
            .style(if completed {
                DARK_PALETTE.success
            } else {
                DARK_PALETTE.primary
            }),
    ]
    .align_items(Alignment::Center)
    .width(Length::Fill);

    let page_text = if progress.total_pages > 0 {
        format!("Page {} / {}", progress.current_page, progress.total_pages)
    } else {
        "Preparing pages…".to_string()
    };

    let progress_bar = Canvas::new(ProgressBarCanvas {
        progress: clamped,
        pulse_phase,
        completed,
    })
    .width(Length::Fill)
    .height(Length::Fixed(10.0));

    let stepper_track = Canvas::new(StageStepperCanvas {
        active_step,
        pulse_phase,
    })
    .width(Length::Fill)
    .height(Length::Fixed(28.0));

    let mut stepper_labels = row![].width(Length::Fill);
    for (idx, (label, _)) in PIPELINE_STEPS.iter().enumerate() {
        let color = match active_step {
            Some(cur) if idx < cur => DARK_PALETTE.success,
            Some(cur) if idx == cur => DARK_PALETTE.text,
            _ => DARK_PALETTE.text_muted,
        };
        stepper_labels = stepper_labels.push(
            container(text(*label).size(12).style(color))
                .width(Length::FillPortion(1))
                .center_x(),
        );
    }

    let metrics_row = row![
        text(stage_label(progress.stage))
            .size(14)
            .style(DARK_PALETTE.text),
        Space::with_width(Length::Fill),
        text(page_text).size(13).style(DARK_PALETTE.text_muted),
        Space::with_width(16),
        text(format!("{:.1}s", progress.elapsed_seconds))
            .size(13)
            .style(DARK_PALETTE.text_muted),
    ]
    .align_items(Alignment::Center)
    .width(Length::Fill);

    column![
        header,
        Space::with_height(6),
        text(file_name).size(13).style(DARK_PALETTE.text_muted),
        Space::with_height(20),
        progress_bar,
        Space::with_height(12),
        metrics_row,
        Space::with_height(24),
        stepper_track,
        Space::with_height(4),
        stepper_labels,
    ]
    .width(Length::FillPortion(1))
    .padding(24)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stage_target_progress_is_monotonic_across_pipeline() {
        let samples = [
            stage_target_progress(PipelineStage::Idle, 0, 10),
            stage_target_progress(PipelineStage::LoadingPdf, 5, 10),
            stage_target_progress(PipelineStage::LayoutAnalysis, 2, 10),
            stage_target_progress(PipelineStage::LayoutAnalysis, 8, 10),
            stage_target_progress(PipelineStage::Ocr, 3, 10),
            stage_target_progress(PipelineStage::Ocr, 10, 10),
            stage_target_progress(PipelineStage::RunningProcessors, 5, 10),
            stage_target_progress(PipelineStage::Rendering, 10, 10),
            stage_target_progress(PipelineStage::Completed, 10, 10),
        ];

        for pair in samples.windows(2) {
            assert!(
                pair[1] >= pair[0],
                "expected monotonic progress: {} -> {}",
                pair[0],
                pair[1]
            );
        }
        assert!((samples[samples.len() - 1] - 1.0).abs() < 1e-5);
    }
}
