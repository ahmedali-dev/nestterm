//! Command blocks: their shapes behind the output, and what ran in them.

use super::*;

pub(super) fn running_command(blocks: &[CommandBlock]) -> Option<String> {
    let command = &blocks.iter().rev().find(|block| block.running)?.command;
    Some(command.lines().next().unwrap_or_default().trim().to_string())
}

/// Filled, bordered background for each command block. Drawn before the text.
#[allow(clippy::too_many_arguments)]
pub(super) fn block_rects(
    spans: &[BlockSpan],
    style: BlockStyle,
    size: &SizeInfo,
    scale: f32,
    // How bright the mark of the running command is, if one runs.
    running: Option<f32>,
    bg: crate::display::color::Rgb,
    fg: crate::display::color::Rgb,
    ui: theme::UiColors,
    alpha: f32,
    selected: Option<u64>,
    // Room above and below a block's text, in rows.
    padding: f32,
) -> Vec<RenderRect> {
    let shape = shape::current();
    let corner = shape.px(shape::Field::BlockRadius, scale);
    let theme::UiColors { accent, error, success, .. } = ui;
    let cell_h = size.cell_height();
    let inset = 0.5 * cell_h;
    let margin = shape.px(shape::Field::Margin, scale);
    let line = scale.max(1.);
    let left = size.sidebar() + margin;
    let width = size.width() - size.sidebar() - 2. * margin;
    let grid_bottom = size.padding_y() + size.screen_lines() as f32 * cell_h;
    // Nothing of a block reaches into the input below the grid.
    let limit = grid_bottom + 0.15 * cell_h;

    let full_gap = shape.gap_rows(cell_h, scale);
    let between = shape.margin_rows(cell_h, scale);

    let mut rects = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        // Neighbours share the empty rows between them. The factors are
        // relative to the normal padding of half a row.
        let room = |gap: u8| {
            let rows = f32::from(gap);
            // With fewer rows than usual, margin and padding share them.
            let side = if gap >= full_gap { padding } else { (rows - between.min(rows / 2.)) / 2. };
            side.min(padding) / 0.5
        };
        // The first block has no empty row above it, so its padding goes into
        // the window's own.
        let above = if span.gap == 0 { padding / 0.5 } else { room(span.gap) };
        let below = spans.get(index + 1).map_or(padding / 0.5, |next| room(next.gap));
        // A block with a header starts at the row kept for it.
        let first = span.header.as_ref().map_or(span.start, |header| header.line);
        let header_rows = span.header_rows + (span.start - first).max(0) as usize;
        let y = (size.padding_y() + first as f32 * cell_h - above * inset).max(-20. * scale);
        let bottom = (size.padding_y() + (span.end + 1) as f32 * cell_h + below * inset)
            .min(limit);
        let height = bottom - y;
        let failed = design::failed(span.exit);
        let active = running.is_some() && span.exit.is_none();

        let succeeded = span.exit == Some(0);
        // Success is the usual case: its mark says enough, and output keeps the
        // colours it was written for.
        let tint = if failed { error } else { fg };
        let strength = if failed { 0.09 } else { 0.045 };
        let fill = mix(bg, tint, strength);
        let header = mix(bg, tint, strength + 0.05);
        let border = if active || span.bookmarked {
            accent
        } else if failed {
            mix(bg, error, 0.6)
        } else if succeeded {
            mix(bg, success, if style == BlockStyle::Rail { 0.55 } else { 0.32 })
        } else {
            mix(bg, fg, 0.17)
        };

        let picked = selected == Some(span.id);
        match style {
            BlockStyle::None => {},
            BlockStyle::Flat => {
                // A soft panel inset from the edges, lined up with the input.
                let x = left;
                let w = width;
                let top = size.padding_y() + (first as f32 - 0.5 * above) * cell_h;
                let under = span.end as f32 + 1. + 0.5 * below;
                let bottom = (size.padding_y() + under * cell_h).min(limit);
                let height = bottom - top;
                let radius = corner;
                let mut tinted = |x, y, w, h, color, alpha, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                if active {
                    let ring = 3. * scale;
                    tinted(
                        x - ring,
                        top - ring,
                        w + 2. * ring,
                        height + 2. * ring,
                        mix(bg, accent, 0.13),
                        1.,
                        radius + ring,
                    );
                    tinted(x, top, w, height, mix(bg, accent, 0.5), 1., radius);
                    let (inner_w, inner_h) = (w - 2. * line, height - 2. * line);
                    let panel = mix(bg, fg, 0.045);
                    tinted(x + line, top + line, inner_w, inner_h, panel, 1., radius - line);
                } else if failed {
                    tinted(x, top, w, height, error, 0.11, radius);
                } else {
                    // Nothing to look at when all went well.
                    tinted(x, top, w, height, fg, 0.03, radius);
                }
                // The stripe on the left tells the state at a glance.
                let mark = if failed {
                    Some(error)
                } else if active || span.bookmarked {
                    Some(accent)
                } else if succeeded {
                    Some(success)
                } else {
                    None
                };
                if let Some(mark) = mark {
                    let bar = 3. * scale;
                    let inset = (0.4 * cell_h).min(height / 4.);
                    let strength = match running.filter(|_| active) {
                        Some(pulse) => pulse,
                        None if failed || span.bookmarked => 1.,
                        None => 0.45,
                    };
                    let tall = height - 2. * inset;
                    tinted(x + 5. * scale, top + inset, bar, tall, mark, strength, bar / 2.);
                }
                if picked {
                    let edge = 2. * scale;
                    tinted(x, top, w, height, accent, 0.14, radius);
                    tinted(x + radius, top, w - 2. * radius, edge, accent, 1., 0.);
                    tinted(x + radius, bottom - edge, w - 2. * radius, edge, accent, 1., 0.);
                }
            },
            BlockStyle::Warp => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                // A card with a margin outside and room inside: the empty
                // header row above and half a row below the output.
                let top = size.padding_y() + (first as f32 - 0.5 * above) * cell_h;
                let bottom = (size.padding_y() + (span.end as f32 + 1. + 0.5 * below) * cell_h)
                    .min(limit);
                let mark = if failed {
                    error
                } else if active || span.bookmarked {
                    accent
                } else if succeeded {
                    success
                } else {
                    mix(bg, fg, 0.3)
                };
                // A rounded card with a fine outline, and the state shown by
                // a pill which sits inside the corners.
                let radius = corner;
                let height = bottom - top;
                add(left, top, width, height, mix(bg, mark, 0.24), radius);
                add(
                    left + line,
                    top + line,
                    width - 2. * line,
                    height - 2. * line,
                    fill,
                    radius - line,
                );
                let bar = 4. * scale;
                let inset = (0.45 * cell_h).min(height / 4.);
                add(left + 7. * scale, top + inset, bar, height - 2. * inset, mark, bar / 2.);
            },
            BlockStyle::Divider => {
                rects.push(RenderRect::rounded(left, y, width, line, border, alpha, 0.));
            },
            BlockStyle::Rail => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                // The rail follows the corners of the panel lying on it.
                let rail = 4. * scale;
                let radius = corner.min(height / 2.);
                add(left, y, (2. * radius + rail).min(width), height, border, radius);
                add(left + rail, y, width - rail, height, fill, radius);
            },
            BlockStyle::Card | BlockStyle::Tab => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                let radius = corner;
                add(left, y, width, height, border, radius);
                let (x, w) = (left + line, width - 2. * line);
                let inner = radius - line;
                add(x, y + line, w, height - 2. * line, fill, inner);
                if first >= 0 {
                    let header_w = if style == BlockStyle::Tab {
                        let cols = span.header_len as f32 * size.cell_width();
                        (cols + 2. * (size.padding_right() - margin)).min(w)
                    } else {
                        w
                    };
                    let header_rows = header_rows as f32 * cell_h;
                    let header_h = (above * inset + header_rows).min(height - line) - line;
                    add(x, y + line, header_w, header_h, header, inner);
                    if header_h + 2. * line < height - inner {
                        add(x, y + line + header_h - inner, header_w, inner, header, 0.);
                    }
                }
            },
        }
        // Cards show the selection as an outline around the whole block.
        if picked && !matches!(style, BlockStyle::Flat | BlockStyle::None) {
            rects.push(RenderRect::rounded(left, y, width, height, accent, 0.16, corner));
        }
    }
    rects
}

/// Empty rows between blocks: the margin, plus the padding on both sides.
pub(super) fn apply_block_spacing(cell_height: f32, scale: f32) {
    let rows = shape::current().gap_rows(cell_height, scale);
    alacritty_terminal::term::blocks::set_block_gap(rows);
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // command/cwd kept for history search
pub struct CommandBlock {
    pub command: String,
    pub cwd: Option<String>,
    pub started: std::time::Instant,
    pub duration: Option<std::time::Duration>,
    pub exit_code: Option<i32>,
    pub running: bool,
}

impl Display {
    /// The block under a window position.
    pub fn block_at(&self, spans: &[BlockSpan], x: usize, y: usize) -> Option<BlockSpan> {
        let size = self.size_info;
        let y = y as f32 - size.padding_y();
        let grid = size.screen_lines() as f32 * size.cell_height();
        if y < 0. || y > grid + 0.15 * size.cell_height() || (x as f32) < size.sidebar() {
            return None;
        }
        // A block reaches half a row beyond its text on both sides.
        let row = y / size.cell_height();
        spans
            .iter()
            .find(|span| {
                let first = span.header.as_ref().map_or(span.start, |header| header.line);
                row >= first as f32 - 0.5 && row < span.end as f32 + 1.5
            })
            .cloned()
    }

    pub fn begin_command_block(&mut self, command: String) {
        if command.trim().is_empty() {
            return;
        }
        self.command_input.next = None;
        self.command_blocks.push(CommandBlock {
            command,
            cwd: self.shell_cwd.clone(),
            started: std::time::Instant::now(),
            duration: None,
            exit_code: None,
            running: true,
        });
        self.anim.start(anim::Motion::Rise);
        if self.command_blocks.len() > 100 {
            self.command_blocks.remove(0);
        }
    }

    pub fn finish_command_block(&mut self, exit_code: Option<i32>) {
        if let Some(block) = self.command_blocks.iter_mut().rev().find(|b| b.running) {
            block.running = false;
            block.exit_code = exit_code;
            block.duration = Some(block.started.elapsed());
            if let Some(folder) = &block.cwd {
                history::ran(folder, &block.command, exit_code.unwrap_or(0));
            }
            if exit_code.is_none_or(|code| code == 0) {
                if let Some(folder) = &block.cwd {
                    history::worked(folder, &block.command);
                }
            }
            self.command_input.plan_next(&block.command, exit_code);
            // Long commands which end out of sight are worth a word.
            let long = block.started.elapsed() >= std::time::Duration::from_secs(10);
            if long && learn::NOTIFY.get() && (self.out_of_sight || !self.window.has_focus()) {
                let command: String = block.command.chars().take(200).collect();
                let title = match exit_code {
                    None | Some(0) => "Finished".to_string(),
                    Some(design::STOPPED) => "Stopped".to_string(),
                    Some(code) => format!("Failed with exit {code}"),
                };
                system::notify(&title, &command);
                self.window.set_urgent(true);
            }
        }
        self.branch_cache = None;
        self.anim.start(anim::Motion::Block);
        self.anim.start(anim::Motion::Rise);
    }

    /// Look at the branch again, as another program may have switched it.
    pub fn forget_branch(&mut self) {
        self.branch_cache = None;
        self.runtime_cache = None;
    }

    pub fn git_branch(&mut self) -> Option<String> {
        let cwd = self.shell_cwd.clone().filter(|cwd| !is_remote(cwd))?;
        if let Some((cached_cwd, branch)) = &self.branch_cache {
            if cached_cwd == &cwd {
                return branch.clone();
            }
        }
        let branch = alacritty_terminal::term::blocks::git_branch(&cwd);
        self.branch_cache = Some((cwd, branch.clone()));
        branch
    }

    /// A finished block lights up and settles.
    pub(super) fn draw_glow(&mut self, block_spans: &[BlockSpan]) {
        let glow = 1. - self.anim.progress(anim::Motion::Block);
        if glow <= 0. {
            return;
        }
        let Some(span) = block_spans.iter().rev().find(|span| span.exit.is_some()) else { return };
        let size_info = self.size_info;
        let scale = self.window.scale_factor as f32;
        let metrics = self.glyph_cache.font_metrics();
        let ui = self.ui();
        let color = match span.exit {
            Some(0) => ui.success,
            exit if design::failed(exit) => ui.error,
            _ => ui.muted,
        };
        let cell_h = size_info.cell_height();
        let first = span.header.as_ref().map_or(span.start, |header| header.line);
        let top = size_info.padding_y() + (first as f32 - 0.25) * cell_h;
        let bottom = (size_info.padding_y() + (span.end as f32 + 1.25) * cell_h)
            .min(size_info.padding_y() + size_info.screen_lines() as f32 * cell_h);
        let margin = shape::current().px(shape::Field::Margin, scale);
        let x = size_info.sidebar() + margin;
        let width = size_info.width() - size_info.sidebar() - 2. * margin;
        let rect = RenderRect::rounded(
            x,
            top,
            width,
            bottom - top,
            color,
            0.16 * glow,
            shape::current().px(shape::Field::BlockRadius, scale),
        );
        self.renderer.draw_rects(&size_info, &metrics, vec![rect]);
    }
}
