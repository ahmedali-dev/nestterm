//! The command input: its place, its prompt and the text in it.

use super::*;

/// Runtime segment from version files only; never runs a tool.
pub fn runtime_segment(cwd: &str) -> Option<String> {
    let dir = std::path::Path::new(cwd);
    for (file, label) in [(".nvmrc", "node"), (".python-version", "python"), ("rust-toolchain.toml", "rust")] {
        if let Ok(v) = std::fs::read_to_string(dir.join(file)) {
            let v = v.trim().trim_start_matches('v');
            if !v.is_empty() { return Some(format!("via {label} {v}")); }
        }
    }
    if dir.join("Cargo.toml").exists() { return Some("via rust".into()); }
    if dir.join("composer.json").exists() { return Some("via php".into()); }
    if dir.join("package.json").exists() { return Some("via node".into()); }
    None
}

/// One layout for resize, drawing and mouse clicks.
/// Popup rows draw over the grid; they never resize the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputLayout {
    pub rows: usize,
    pub chip_row: usize,
    pub input_row: usize,
    pub popup_rows: usize,
}

/// Input lines shown at once; longer commands scroll.
/// A command running this long takes over the input's place. Quicker ones
/// leave the window still.
pub const HIDE_INPUT_AFTER: std::time::Duration = std::time::Duration::from_millis(120);

pub const MAX_INPUT_LINES: usize = 12;

/// Lines of the shell's own prompt shown over the command.
pub(super) const MAX_PROMPT_LINES: usize = 5;

/// Lines of a command shown at once: never more than half of the window, nor
/// than what is left beside the input's own edges.
pub fn lines_shown(total_rows: usize, style: PromptStyle, above: usize, lines: usize) -> usize {
    let edges = input_layout(style, 0, 1, above).rows - 1;
    let room = total_rows.saturating_sub(edges + MIN_SCREEN_LINES);
    lines.clamp(1, room.min(total_rows / 2).clamp(1, MAX_INPUT_LINES))
}

/// `above` is how many lines the prompt has over the command.
pub fn input_layout(
    style: PromptStyle,
    popup_visible: usize,
    lines: usize,
    above: usize,
) -> InputLayout {
    let warp = style == PromptStyle::Warp;
    let shape = shape::current();
    let padding = shape.get(shape::Field::InputPadding) as usize;
    let lines = lines.clamp(1, MAX_INPUT_LINES);
    // A wide outer margin needs rows of its own.
    let margin = shape.get(shape::Field::Margin).saturating_sub(8).div_ceil(18) as usize;
    InputLayout {
        // Warp: the text, and one row for the card's edges.
        // Others: margin, context lines, field padding, text, field padding.
        rows: if warp { above + lines + 1 } else { 3 + above.max(1) + lines }
            + 2 * padding
            + margin,
        chip_row: if warp { 0 } else { 1 + padding },
        input_row: if warp { above } else { 2 + above.max(1) + padding },
        // The entries and the line above them.
        popup_rows: if popup_visible > 0 { popup_visible + 1 } else { 0 },
    }
}

/// Column of the first typed character in the command box.
pub const INPUT_TEXT_COL: usize = 4;

/// Where `new` has letters which `old` lacks, if that is all that changed.
pub(super) fn inserted(old: &str, new: &str) -> Option<(usize, usize)> {
    let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let count = new.len().checked_sub(old.len()).filter(|&count| count > 0)?;
    let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    (old[same..] == new[same + count..]).then_some((same, count))
}

impl Display {
    /// Columns at each side of the input and lines below it.
    pub(super) fn input_area(&self, empty: bool, running: bool, rows: usize) -> (usize, usize) {
        if !self.input_centered {
            return (0, 0);
        }
        // Output stacks from the bottom, so only an empty screen leaves room.
        let fresh = !running && empty;
        let size = self.size_info;
        let total = ((size.height() - size.padding_y() - size.padding_bottom())
            / size.cell_height()) as usize;
        let lift = if fresh { total.saturating_sub(rows) / 2 } else { 0 };
        // Docked, it lines up with the blocks above it.
        if lift == 0 {
            return (0, 0);
        }
        (size.columns().saturating_sub(88) / 2, lift)
    }

    /// The input caret, which glides from where it was.
    pub(super) fn caret(&mut self, point: Point<usize>, size: &SizeInfo, color: crate::display::color::Rgb) -> RenderRect {
        let scale = self.window.scale_factor as f32;
        let to = [
            size.padding_x() + point.column.0 as f32 * size.cell_width(),
            size.padding_y() + point.line as f32 * size.cell_height(),
        ];
        let now = self.anim.now();
        let (mut x, y, before) = self.caret_at.unwrap_or((to[0], to[1], now));
        // Jumps between lines or across the input are not followed.
        if y != to[1] || (x - to[0]).abs() > 24. * size.cell_width() {
            x = to[0];
        }
        if x != to[0] {
            x = self.anim.chase(x, to[0], now.saturating_duration_since(before));
            // Frames keep coming until it has arrived.
            self.anim.start(anim::Motion::Caret);
        }
        let to_y = to[1];
        self.caret_at = Some((x, to_y, now));
        let width = (2. * scale).max(2.).floor();
        RenderRect::rounded(x, to_y + scale, width, size.cell_height() - 2. * scale, color, 1., width / 2.)
    }

    /// Size of the area the command input was drawn in.
    pub fn input_size(&self) -> SizeInfo {
        let mut size = self.size_info.inset(self.input_inset.0, self.input_inset.1);
        // Moving both keeps the number of rows.
        size.padding_top += self.input_shift;
        size.padding_bottom -= self.input_shift;
        size
    }

    /// Lines of the command shown at once in a window of this size.
    pub fn input_lines(&self, size: &SizeInfo) -> usize {
        let ci = &self.command_input;
        lines_shown(size.total_rows(), ci.prompt_style, self.prompt_above(), ci.line_count())
    }

    /// The wheel over the input or an open menu; `false` leaves it to the output.
    /// `by` is how many columns and lines it moved, upwards being positive.
    pub fn scroll_input(&mut self, x: usize, y: usize, (across, up): (f64, f64)) -> bool {
        let (x, y) = (x as f32, y as f32);
        if self.settings_active() {
            return false;
        }
        let palette = self.command_input.palette_open;
        if let Some(menu) = &self.popup_menu {
            if menu.card.contains(x, y) {
                self.input_scroll.1 += up;
                let steps = self.input_scroll.1.trunc();
                self.input_scroll.1 -= steps;
                let ci = &mut self.command_input;
                let last = ci.popup.len().saturating_sub(1);
                let at = ci.popup_sel as i64 - steps as i64;
                if steps != 0. {
                    ci.popup_sel = at.clamp(0, last as i64) as usize;
                    ci.popup_navigated = true;
                }
                return true;
            }
        }
        if palette {
            return true;
        }
        let over = self.input_card.is_some_and(|card| card.contains(x, y));
        if !over || self.input_hidden {
            self.input_scroll = (0., 0.);
            return false;
        }
        let shown = self.input_lines(&self.size_info);
        let columns = self.input_columns;
        let ci = &mut self.command_input;
        let most = ci.line_count().saturating_sub(shown);
        let widest = ci.text.split('\n').map(design::width).max().unwrap_or(0) + 1;
        let most_across = widest.saturating_sub(columns);
        // A single short line has nowhere to go, so the output scrolls instead.
        if most == 0 && (most_across == 0 || across == 0.) {
            return false;
        }
        self.input_scroll.0 += across;
        self.input_scroll.1 += up;
        let (right, down) = (-self.input_scroll.0.trunc(), -self.input_scroll.1.trunc());
        self.input_scroll.0 += right;
        self.input_scroll.1 += down;
        let step = |at: usize, by: f64, most: usize| (at as i64 + by as i64).clamp(0, most as i64);
        ci.view_line = step(ci.view_line, down, most) as usize;
        ci.view_start = step(ci.view_start, right, most_across.max(ci.view_start)) as usize;
        ci.view_held = Some((ci.cursor, ci.text.len()));
        // The menu belongs to the caret, which may be out of sight now.
        if ci.popup_open {
            ci.close_popup();
        }
        true
    }

    /// Lines of context the input shows above the command.
    pub fn prompt_above(&self) -> usize {
        // The shell's prompt is in the output already.
        if self.shell_prompt {
            return 0;
        }
        let size = &self.size_info;
        // A tall prompt may not fill a small window.
        let most = (size.height() / size.cell_height() / 4.) as usize;
        let warp = self.command_input.prompt_style == PromptStyle::Warp;
        match self.own_prompt(size.columns()) {
            // Elsewhere the last line is not in front of the command.
            Some(own) => (own.above.len() + usize::from(!warp))
                .min(most.clamp(1, MAX_PROMPT_LINES)),
            None => 1,
        }
    }

    /// The shell's own prompt laid out for `columns`; read again only when it
    /// or the width changes.
    pub(super) fn own_prompt(&self, columns: usize) -> Option<std::rc::Rc<shell_prompt::Prompt>> {
        let raw = self.shell_ps.as_deref()?;
        let mut cache = self.prompt_cache.borrow_mut();
        match &*cache {
            Some((of, wide, prompt)) if of == raw && *wide == columns => Some(prompt.clone()),
            _ => {
                let prompt = std::rc::Rc::new(shell_prompt::layout(raw, columns));
                *cache = Some((raw.to_owned(), columns, prompt.clone()));
                Some(prompt)
            },
        }
    }

    /// Air between the context line and the command, in rows. The lines of the
    /// shell's own prompt stay together, as frames drawn around them need.
    pub(super) fn prompt_air(&self) -> f32 {
        if self.shell_ps.is_none() && self.prompt_above() > 0 { 0.2 } else { 0. }
    }

    pub fn set_input_centered(&mut self, centered: bool) {
        self.input_centered = centered;
        save_setting("input_position", if centered { "center" } else { "bottom" });
        self.redraw_all();
    }

    /// Whether the running command should have the input's rows as well.
    pub(super) fn wants_input_hidden(&self) -> bool {
        !self.shell_at_prompt
            && !self.command_input.palette_open
            && self.running_since.is_some_and(|since| since.elapsed() >= HIDE_INPUT_AFTER)
    }

    /// Recompute the layout once the delay after a command's start has passed.
    pub fn refresh_input_visibility(&mut self) {
        if self.wants_input_hidden() != self.input_hidden {
            self.resize_next_frame();
        }
    }

    /// Flat, full-width input with a coloured prompt and a floating
    /// suggestion menu. Returns the cursor position.
    /// One line of the shell's own prompt, in its colours.
    pub(super) fn prompt_line(
        &self,
        rects: &mut Vec<RenderRect>,
        labels: &mut Vec<(String, f32, f32, crate::display::color::Rgb)>,
        spans: &[shell_prompt::Span],
        y: f32,
        panel: crate::display::color::Rgb,
    ) {
        let size = self.size_info;
        let (cols, cell_w) = (size.columns(), size.cell_width());
        let paint = |paint| match paint {
            shell_prompt::Paint::Index(index) => self.colors[usize::from(index)],
            shell_prompt::Paint::Rgb(rgb) => rgb,
        };
        let mut col = 0;
        for span in spans {
            let mut used = col;
            let text: String = span
                .text
                .chars()
                .take_while(|c| {
                    used += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
                    used <= cols
                })
                .collect();
            let wide = used.min(cols) - col;
            let x = size.padding_x() + col as f32 * cell_w;
            let mut color = span.style.fg.map_or(self.colors[NamedColor::Foreground], paint);
            let mut back = span.style.bg.map(paint);
            if span.style.reverse {
                (color, back) = (back.unwrap_or(panel), Some(color));
            }
            if let Some(back) = back {
                let width = wide as f32 * cell_w;
                rects.push(RenderRect::rounded(x, y, width, size.cell_height(), back, 1., 0.));
            }
            labels.push((text, x, y, color));
            col += wide;
        }
    }

    /// The command input: the prompt, the line being typed and its menu. Returns
    /// where the caret is. `empty` is a window without any output yet.
    pub(super) fn draw_command_input(
        &mut self,
        empty: bool,
        foreground_color: Rgb,
        background_color: Rgb,
        rects: &mut Vec<RenderRect>,
    ) -> Point<usize> {
        let size_info = self.size_info;
        let scale = self.window.scale_factor as f32;
        let running = self.shell_integration_seen && !self.shell_at_prompt;
        let popup_n = if self.command_input.popup_open && !self.command_input.palette_open {
            self.command_input.popup.len().min(popup::most_rows())
        } else {
            0
        };
        let layout = input_layout(
            self.command_input.prompt_style,
            popup_n,
            self.input_lines(&self.size_info),
            self.prompt_above(),
        );
        if layout.rows != self.command_footer_lines {
            // The grid must make room for a taller or shorter input.
            self.resize_next_frame();
        }
        self.command_footer_lines = layout.rows;
        self.command_popup_rows = layout.popup_rows;
        let cell_w = size_info.cell_width();
        let cell_h = size_info.cell_height();
        let total_lines =
            ((size_info.height() - size_info.padding_y() - size_info.padding_bottom()) / cell_h) as usize;
        let base_line = total_lines
            .saturating_sub(self.command_footer_lines + self.command_popup_rows);
        // Floating command box with a margin on every side.
        let margin = shape::current().px(shape::Field::Margin, scale);
        let bar_line = base_line + layout.popup_rows;

        // Context chips are measured before rects are created.
        let cwd_label = self
            .shell_cwd
            .as_ref()
            .map(|p| {
                let home = std::env::var("HOME").unwrap_or_default();
                if !home.is_empty() && p.starts_with(&home) {
                    format!("~{}", &p[home.len()..])
                } else {
                    p.clone()
                }
            })
            .unwrap_or_else(|| "~".to_string());
        let branch = self.git_branch();
        let style = self.command_input.prompt_style;
        // Draw the input in its own area: centred, and halfway up
        // the window while there is nothing above it yet.
        let inset = self.input_area(empty, running, layout.rows);
        if inset != self.input_inset {
            self.input_inset = inset;
            self.damage_tracker.frame().mark_fully_damaged();
            self.damage_tracker.next_frame().mark_fully_damaged();
        }
        // A new empty tab writes its greeting.
        if inset.1 > 0 && !self.welcome_shown {
            self.anim.start(anim::Motion::Welcome);
        }
        self.welcome_shown = inset.1 > 0;
        let window_size = size_info;
        self.menu_ceiling = window_size.padding_y();
        self.input_shift = 0.;
        let size_info = self.input_size();
        let inset_px = inset.0 as f32 * cell_w;
        let card_x = size_info.sidebar() + margin;
        let card_w_px =
            size_info.width() - inset_px - size_info.sidebar() - 2. * margin;
        let row_y = |line: usize| size_info.padding_y() + line as f32 * cell_h;
        // The card starts just under the output and, when docked,
        // ends a margin above the window's edge. Its text is
        // centred between the two.
        let lines = self.input_lines(&size_info) as f32;
        let above = layout.input_row - layout.chip_row;
        let content = if style == PromptStyle::Warp {
            (lines + above as f32 + self.prompt_air()) * cell_h
        } else {
            (above as f32 + lines + 0.5) * cell_h
        };
        let card_top = row_y(bar_line) + (0.3 * cell_h).max(6. * scale);
        let card_bottom = if inset.1 == 0 {
            size_info.height() - margin - self.input_margin
        } else {
            let padding = shape::current().get(shape::Field::InputPadding) as f32;
            card_top + content + (1.4 + 2. * padding) * cell_h
        };
        let text_top = card_top + (card_bottom - card_top - content) / 2.;
        let drawn_top = if style == PromptStyle::Warp {
            // The first row of text, after the line above it.
            row_y(bar_line) - self.prompt_air() * cell_h
        } else {
            row_y(bar_line + layout.chip_row)
        };
        self.input_shift = (text_top - drawn_top).round();
        self.input_card = Some(tabs::Area {
            x: card_x,
            y: card_top,
            width: card_w_px,
            height: card_bottom - card_top,
        });
        let (card_top, card_bottom) = self.grown((card_top, card_bottom), inset);
        if inset.1 > 0 {
            self.draw_welcome(card_top, card_bottom);
        }
        let size_info = self.input_size();
        self.size_info = size_info;
        self.renderer.resize(&size_info);
        let place = (cwd_label.as_str(), branch.as_deref());
        let card = (card_top, card_bottom);
        let point = if style == PromptStyle::Warp {
            let place = (!self.shell_prompt).then_some(place);
            self.draw_warp_input(base_line, place, running, popup_n, card)
        } else {
            let colors = (foreground_color, background_color);
            let card = tabs::Area {
                x: card_x,
                y: card_top,
                width: card_w_px,
                height: card_bottom - card_top,
            };
            self.draw_classic_input(base_line, place, running, (popup_n, &layout), card, colors)
        };
        if !self.cursor_hidden && self.caret_in_view && !running && !self.finding {
            let color = self.ui().accent;
            rects.push(self.caret(point, &size_info, color));
        }
        self.size_info = window_size;
        self.renderer.resize(&window_size);
        point
    }

    /// The input styles with a line of context over a field for the command.
    fn draw_classic_input(
        &mut self,
        base_line: usize,
        place: (&str, Option<&str>),
        running: bool,
        (popup_n, layout): (usize, &InputLayout),
        card: tabs::Area,
        (foreground_color, background_color): (Rgb, Rgb),
    ) -> Point<usize> {
        let size_info = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cell_w, cell_h) = (size_info.cell_width(), size_info.cell_height());
        let cols = size_info.columns();
        let style = self.command_input.prompt_style;
        let bar_line = base_line + layout.popup_rows;
        let (card_x, card_top, card_w_px) = (card.x, card.y, card.width);
        let row_y = |line: usize| size_info.padding_y() + line as f32 * cell_h;
        let fg = foreground_color;
        let panel = mix(background_color, fg, 0.07);
        let panel_sel = mix(background_color, fg, 0.14);
        let border = mix(background_color, fg, 0.20);
        // The input field sits below the card: darker, or white on light themes.
        let bg = background_color;
        let light = u16::from(bg.r) + u16::from(bg.g) + u16::from(bg.b) > 3 * 128;
        let dark = if light {
            mix(bg, Rgb::new(0xff, 0xff, 0xff), 0.7)
        } else {
            mix(bg, Rgb::new(0, 0, 0), 0.25)
        };
        let theme::UiColors { accent, muted, .. } = self.ui();
        // A prompt drawn by the shell already shows where we are.
        let own = self.own_prompt(cols).filter(|_| !self.shell_prompt);
        let chips = self.context_chips(place, running, own.is_some(), fg);

        // Chips sit on cell columns so their fill matches the text.
        let mut placed: Vec<(usize, String, Rgb)> = Vec::new();
        let gap = usize::from(style != PromptStyle::Powerline);
        let mut next_col = 0;
        for (label, color) in &chips {
            let text: String = label.trim().chars().take(34).collect();
            let label = format!(" {text} ");
            let len = label.chars().count();
            if next_col + len > cols {
                break;
            }
            placed.push((next_col, label, *color));
            next_col += len + gap;
        }

        let mut card_rects = Vec::new();
        let add_card = |rects: &mut Vec<RenderRect>, y: f32, h: f32, radius: f32| {
            rects.push(RenderRect::rounded(card_x, y, card_w_px, h, border, 1., radius));
            rects.push(RenderRect::rounded(
                card_x + scale,
                y + scale,
                card_w_px - 2. * scale,
                h - 2. * scale,
                panel,
                1.,
                radius - scale,
            ));
        };
        let card_h = card.height;
        add_card(&mut card_rects, card_top, card_h, shape::current().px(shape::Field::InputRadius, scale));
        let pills = matches!(style, PromptStyle::Lean | PromptStyle::Shell | PromptStyle::Powerline);
        if pills {
            for (i, (col, label, _)) in placed.iter().enumerate() {
                let fill = if style == PromptStyle::Powerline && i % 2 == 1 {
                    border
                } else {
                    panel_sel
                };
                card_rects.push(RenderRect::rounded(
                    size_info.padding_x() + *col as f32 * cell_w,
                    row_y(bar_line + layout.chip_row) - 2. * scale,
                    label.chars().count() as f32 * cell_w,
                    cell_h + 4. * scale,
                    fill,
                    1.,
                    if style == PromptStyle::Powerline { 0. } else { 6. * scale },
                ));
            }
        }
        // Input field: two cells tall with the text centred.
        let field_y = row_y(bar_line + layout.input_row) - 0.5 * cell_h;
        // The extra padding surrounds the field, not its text.
        let padding = layout.chip_row - 1;
        let context = layout.input_row - layout.chip_row - 1;
        let field_h = (layout.rows - 2 - context - 2 * padding) as f32 * cell_h;
        let field_x = card_x + 8. * scale;
        let field_w = card_w_px - 16. * scale;
        card_rects.push(RenderRect::rounded(
            field_x,
            field_y,
            field_w,
            field_h,
            if running { border } else { mix(panel, accent, 0.65) },
            1.,
            shape::current().px(shape::Field::InputRadius, scale) * 0.7,
        ));
        card_rects.push(RenderRect::rounded(
            field_x + scale,
            field_y + scale,
            field_w - 2. * scale,
            field_h - 2. * scale,
            dark,
            1.,
            (shape::current().px(shape::Field::InputRadius, scale) * 0.7 - scale).max(0.),
        ));
        let text_col = INPUT_TEXT_COL;
        self.command_input.text_col = text_col;
        let mut labels = Vec::new();
        if let Some(own) = &own {
            let lines: Vec<_> = own.above.iter().chain([&own.inline]).collect();
            // The lines nearest to the command, when not all have room.
            let skip = lines.len().saturating_sub(context);
            for (row, line) in lines.into_iter().skip(skip).enumerate() {
                let y = row_y(bar_line + layout.chip_row + row);
                self.prompt_line(&mut card_rects, &mut labels, line, y, panel);
            }
        }
        self.renderer.draw_rects(&size_info, &metrics, card_rects);
        for (text, x, y, color) in &labels {
            self.draw_text_at(text, *x, *y, *color);
        }
        self.renderer.resize(&self.size_info);

        let mut offset = layout.popup_rows;

        // Context chip labels.
        offset += layout.chip_row;
        for (col, label, color) in &placed {
            self.draw_bar_at_col(label, offset, *col, *color, panel_sel);
        }
        offset += layout.input_row - layout.chip_row;

        self.draw_bar_at_col(
            self.command_input.prompt_style.symbol(),
            offset,
            2,
            if running { muted } else { accent },
            dark,
        );
        let visible_cols = cols.saturating_sub(text_col + 3).max(8);
        let point = self.draw_editor(
            base_line,
            offset,
            text_col,
            visible_cols,
            running,
            dark,
        );
        if popup_n > 0 {
            self.draw_menu(base_line, popup_n, point.column.0);
        }
        point
    }

    /// What the line over the field says, in NestTerm's own words.
    fn context_chips(
        &mut self,
        (cwd_label, branch): (&str, Option<&str>),
        running: bool,
        // The shell's own prompt is shown instead.
        own: bool,
        fg: Rgb,
    ) -> Vec<(String, Rgb)> {
        let style = self.command_input.prompt_style;
        let theme::UiColors { accent, success, error, muted } =
            self.ui();
        let user_label = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        // Only this style names it, and a folder rarely changes its kind.
        let runtime = match (style, self.shell_cwd.clone()) {
            (PromptStyle::Lean, Some(cwd)) if !is_remote(&cwd) => {
                if self.runtime_cache.as_ref().is_none_or(|(dir, _)| *dir != cwd) {
                    let runtime = runtime_segment(&cwd);
                    self.runtime_cache = Some((cwd, runtime));
                }
                self.runtime_cache.as_ref().and_then(|(_, runtime)| runtime.clone())
            },
            _ => None,
        };
        let status = if running {
            let elapsed = self.command_blocks.iter().rev().find(|b| b.running)
                .map(|b| b.started.elapsed().as_secs()).unwrap_or(0);
            let frames = ["⠋","⠙","⠹","⠸","⠼","⠴","⠦","⠧","⠇","⠏"];
            Some((format!("{} {elapsed}s", frames[(elapsed as usize) % frames.len()]), muted))
        } else if let Some(block) = self.command_blocks.last() {
            block.exit_code.map(|code| {
                let secs = block.duration.map(|d| d.as_secs_f32()).unwrap_or(0.);
                if code == 0 { (format!("✔ {secs:.1}s"), success) }
                else if code == design::STOPPED { (format!("■ {secs:.1}s"), muted) }
                else { (format!("✘ {code} {secs:.1}s"), error) }
            })
        } else { None };
        let mut chips: Vec<(String, Rgb)> = Vec::new();
        if own {
            // Its lines are drawn below, each on its own row.
        } else if !self.shell_prompt || running {
            match style {
                // Drawn by `draw_warp_input`.
                PromptStyle::Warp => {},
                PromptStyle::Lean => {
                    chips.push((format!("  {cwd_label}  "), fg));
                    if let Some(b) = &branch { chips.push((format!("  on  {b}  "), accent)); }
                    if let Some(r) = &runtime { chips.push((format!("  {r}  "), muted)); }
                    if std::env::var_os("SSH_CONNECTION").is_some() {
                        chips.push(("  ssh  ".to_string(), error));
                    }
                },
                PromptStyle::Powerline => {
                    chips.push((format!("  {user_label}  "), fg));
                    chips.push((format!("  {cwd_label}  "), accent));
                    if let Some(b) = &branch { chips.push((format!("   {b} ±  "), success)); }
                },
                PromptStyle::Arrow => {
                    let base = cwd_label.rsplit('/').next().unwrap_or(cwd_label);
                    chips.push((format!("  {base}  "), fg));
                    if let Some(b) = &branch { chips.push((format!("  git:({b})  "), accent)); }
                },
                PromptStyle::Boxed => {
                    chips.push((format!("╭─ {cwd_label} ─"), fg));
                    if let Some(b) = &branch { chips.push((format!("─  {b} ─"), accent)); }
                },
                PromptStyle::Connected => {
                    chips.push((format!("╭─ {cwd_label}  "), fg));
                    if let Some(b) = &branch { chips.push((format!("  {b}  "), accent)); }
                },
                PromptStyle::Shell => {
                    chips.push((format!("  {cwd_label}  "), muted));
                },
            }
        }
        if let Some((label, color)) = status.filter(|_| !own) {
            chips.push((format!("  {label}  "), color));
        }
        chips
    }

    pub(super) fn draw_warp_input(
        &mut self,
        base_line: usize,
        prompt: Option<(&str, Option<&str>)>,
        running: bool,
        popup_n: usize,
        // Top and bottom of the card.
        card: (f32, f32),
    ) -> Point<usize> {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let cell_h = size.cell_height();
        let cols = size.columns();
        let layout = input_layout(
            PromptStyle::Warp,
            popup_n,
            self.input_lines(&self.size_info),
            self.prompt_above(),
        );
        let row_y = |line: usize| size.padding_y() + line as f32 * cell_h;

        let colors = self.colors;
        let bg = colors[NamedColor::Background];
        let fg = colors[NamedColor::Foreground];
        let green = colors[NamedColor::Green];
        let magenta = colors[NamedColor::Magenta];
        self.menu_floor = card.0;

        let mut rects = Vec::new();
        let left = size.sidebar();
        let inset_px = self.input_inset.0 as f32 * size.cell_width();
        let width = size.width() - inset_px - left;
        let alpha = self.panel_alpha();
        // A floating card around the prompt and the command.
        let line = scale.max(1.);
        let margin = shape::current().px(shape::Field::Margin, scale);
        let (card_x, card_w) = (left + margin, width - 2. * margin);
        // Centred or docked it is the same card.
        let (card_y, card_h) = (card.0, card.1 - card.0);
        let panel = mix(bg, fg, 0.045);
        let ui = self.ui();
        // Bright while the window has the keyboard, red after a failure.
        let lit = {
            let t = self.anim.progress(anim::Motion::Focus);
            if self.focused { t } else { 1. - t }
        };
        let failed = self.command_input.text.is_empty()
            && design::failed(self.last_exit_code);
        let hue = if failed { ui.error } else { ui.accent };
        let edge = if running {
            mix(bg, fg, 0.16)
        } else {
            mix(mix(bg, fg, 0.18), mix(bg, hue, 0.6), lit)
        };
        let radius = shape::current().px(shape::Field::InputRadius, scale);
        let ring = 3. * scale;
        {
            if !running {
                rects.push(RenderRect::rounded(
                    card_x - ring,
                    card_y - ring,
                    card_w + 2. * ring,
                    card_h + 2. * ring,
                    mix(bg, hue, 0.15),
                    alpha * lit,
                    radius + ring,
                ));
            }
            rects.push(RenderRect::rounded(card_x, card_y, card_w, card_h, edge, 1., radius));
            rects.push(RenderRect::rounded(
                card_x + line,
                card_y + line,
                card_w - 2. * line,
                card_h - 2. * line,
                panel,
                1.,
                radius - line,
            ));
        }

        // Where we are, the way the shell would say it.
        let chip_line = layout.popup_rows + layout.chip_row;
        let mut labels = Vec::new();
        // The user's own prompt takes the place of ours.
        let own = match (prompt, self.shell_ps.as_deref()) {
            (Some(_), Some(_)) => self.own_prompt(cols),
            _ => None,
        };
        let text_col = own.as_ref().map_or(0, |own| shell_prompt::width(&own.inline));
        self.command_input.text_col = text_col;
        let mut pieces = Vec::new();
        if let Some(own) = &own {
            // The lines nearest to the command, when not all have room.
            let skip = own.above.len().saturating_sub(layout.input_row);
            for (row, line) in own.above.iter().skip(skip).enumerate() {
                pieces.push((line.as_slice(), row_y(base_line + chip_line + row)));
            }
            let y = row_y(base_line + layout.popup_rows + layout.input_row);
            pieces.push((own.inline.as_slice(), y));
        }
        for (spans, y) in pieces {
            self.prompt_line(&mut rects, &mut labels, spans, y, panel);
        }
        if let Some((cwd, branch)) = prompt.filter(|_| own.is_none()) {
            let cell_w = size.cell_width();
            // Lifted a little, to leave air above the command.
            let y = row_y(base_line + chip_line) - self.prompt_air() * cell_h;
            let yellow = colors[NamedColor::Yellow];
            let mut parts = vec![(cwd.to_string(), magenta)];
            if let Some(branch) = branch {
                parts.push((" git:(".into(), green));
                parts.push((branch.to_string(), yellow));
                parts.push((")".into(), green));
            }
            let mut col = 0;
            for (text, color) in parts {
                let text: String = text.chars().take(cols.saturating_sub(col)).collect();
                let len = text.chars().count();
                labels.push((text, size.padding_x() + col as f32 * cell_w, y, color));
                col += len;
            }
        }
        // At the right: the branch and how the last command went.
        if !running {
            let y = row_y(base_line + layout.popup_rows + layout.input_row);
            let mut right = size.width() - size.padding_right();
            // The bar of a long command keeps the edge to itself.
            if self.command_input.line_count() > self.input_lines(&size) {
                let edge = size.width() - inset_px - margin;
                right = right.min(edge - 14. * scale - 0.8 * size.cell_width());
            }
            let shown = own.as_ref().map(|own| shell_prompt::visible(own, cols));
            let place = prompt.zip(shown.as_deref()).map(|((_, branch), shown)| (branch, shown));
            self.input_chips(&mut rects, &mut labels, place, text_col, (right, y), panel);
        }
        self.renderer.draw_rects(&size, &metrics, rects);

        for (text, x, y, color) in &labels {
            self.draw_text_at(text, *x, *y, *color);
        }
        self.renderer.resize(&self.size_info);

        let offset = layout.popup_rows + layout.input_row;
        let visible_cols = cols.saturating_sub(text_col + 1).max(8);
        let point =
            self.draw_editor(base_line, offset, text_col, visible_cols, running, panel);

        if popup_n > 0 {
            self.draw_menu(base_line, popup_n, point.column.0);
        }

        point
    }

    /// Note which letters are new since the last frame.
    pub(super) fn note_typing(&mut self, text: &str) {
        if text == self.typed_text {
            let now = self.anim.now();
            let anim = &self.anim;
            self.typed_new.retain(|(_, _, at)| anim.since(*at, anim::Motion::Type) < 1. && *at <= now);
            return;
        }
        match inserted(&self.typed_text, text) {
            Some((at, count)) => {
                for new in &mut self.typed_new {
                    if new.0 >= at {
                        new.0 += count;
                    }
                }
                self.typed_new.push((at, count, self.anim.now()));
                self.anim.start(anim::Motion::Type);
            },
            None => self.typed_new.clear(),
        }
        self.typed_text = text.to_string();
    }

    /// The command being typed: syntax colours, flag tags, selection and
    /// suggestion, one row per line. Returns the cursor position.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_editor(
        &mut self,
        base_line: usize,
        offset: usize,
        text_col: usize,
        visible_cols: usize,
        running: bool,
        bg: crate::display::color::Rgb,
    ) -> Point<usize> {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cell_w, cell_h) = (size.cell_width(), size.cell_height());
        let first_row = base_line + offset;
        let row_y = |line: usize| size.padding_y() + (first_row + line) as f32 * cell_h;

        let fg = self.colors[NamedColor::Foreground];
        let green = self.colors[NamedColor::Green];
        let yellow = self.colors[NamedColor::Yellow];
        let pale_blue = self.colors[NamedColor::BrightBlue];
        let ui = self.ui();

        // Typing keeps the cursor in view; the wheel may leave it behind.
        let shown = self.input_lines(&size);
        self.input_columns = visible_cols;
        let ci = &mut self.command_input;
        let (cursor_line, _) = ci.line_col(ci.cursor);
        let before = ci.line_before_cursor();
        let whole: Vec<char> =
            ci.text.split('\n').nth(cursor_line).unwrap_or_default().chars().collect();
        let cursor_col = bidi::caret(&whole, before.chars().count())
            .unwrap_or_else(|| design::width(&before));
        let held = ci.view_held.is_some_and(|held| held == (ci.cursor, ci.text.len()));
        let shown = shown.min(ci.line_count());
        ci.view_line = ci.view_line.min(ci.line_count() - shown);
        if !held {
            ci.view_held = None;
            ci.view_start = ci.view_start.min(cursor_col);
            if cursor_col >= ci.view_start + visible_cols {
                ci.view_start = cursor_col + 1 - visible_cols;
            }
            ci.view_line = ci.view_line.min(cursor_line);
            if cursor_line >= ci.view_line + shown {
                ci.view_line = cursor_line + 1 - shown;
            }
        }
        let count = ci.line_count();
        let in_view = (ci.view_line..ci.view_line + shown).contains(&cursor_line)
            && (ci.view_start..=ci.view_start + visible_cols).contains(&cursor_col);
        let (view, view_line) = (ci.view_start, ci.view_line);
        let text = ci.text.clone();
        let selection = ci.selection_range();
        let ghost = ci.suggestion().unwrap_or_default();
        let hint = ci.next_hint();
        let shell = ci.shell.clone();
        let caret_index = ci.cursor;
        self.note_typing(&text);
        self.caret_in_view = in_view;
        // It fades in once; while typing goes on it only changes its words.
        let line = if ghost.is_empty() { String::new() } else { format!("{text}{ghost}") };
        if line != self.ghost_line {
            if !line.is_empty() && self.ghost_line.is_empty() {
                self.anim.start(anim::Motion::Ghost);
            }
            self.ghost_line = line;
        }
        let ghost_color = mix(bg, fg, 0.38 * self.anim.progress(anim::Motion::Ghost));

        let cursor = Point::new(
            first_row + cursor_line.saturating_sub(view_line).min(shown - 1),
            Column((text_col + cursor_col.saturating_sub(view)).min(size.columns().saturating_sub(1))),
        );
        if text.is_empty() && !ghost.is_empty() && !running {
            let shown = design::fit(&ghost.replace('\n', " ↵ "), visible_cols);
            let end = design::width(&shown);
            self.draw_bar_at_col(&shown, offset, text_col, ghost_color, bg);
            if end + design::width(hint) <= visible_cols {
                let color = mix(bg, ui.accent, 0.75 * self.anim.progress(anim::Motion::Ghost));
                self.draw_bar_at_col(hint, offset, text_col + end, color, bg);
            }
            return cursor;
        }
        if text.is_empty() {
            let hint = if running { "Running — keys go to the program" } else { "Type a command…" };
            self.draw_bar_at_col(hint, offset, text_col, ui.muted, bg);
            return cursor;
        }

        // Characters `from..to` of a line which are inside the view.
        let clip_plain = |line: &[char], from: usize, to: usize| -> Option<(usize, String)> {
            let wide = |c: &char| unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
            let mut column: usize = line[..from.min(line.len())].iter().map(wide).sum();
            let mut part: Option<(usize, String)> = None;
            for c in &line[from.min(line.len())..to.min(line.len())] {
                if column >= view && column + wide(c) <= view + visible_cols {
                    part.get_or_insert((column - view, String::new())).1.push(*c);
                }
                column += wide(c);
            }
            part
        };
        // Right-to-left text goes one letter at a time, each to its own place.
        let clip = |line: &[char], from: usize, to: usize| -> Vec<(usize, String)> {
            let Some(places) = bidi::places(line) else {
                return clip_plain(line, from, to).into_iter().collect();
            };
            let part = &places[from.min(line.len())..to.min(line.len())];
            let seen = |&(column, _): &(usize, char)| {
                (view..view + visible_cols).contains(&column)
            };
            let letters = part.iter().flatten().copied().filter(seen);
            letters.map(|(column, glyph)| (column - view, glyph.to_string())).collect()
        };
        let col_x = |col: usize| size.padding_x() + (text_col + col) as f32 * cell_w;

        let lines: Vec<&str> = text.split('\n').collect();
        let mut rects = Vec::new();
        let mut words: Vec<(usize, usize, String, crate::display::color::Rgb)> = Vec::new();
        let mut appearing: Vec<(usize, usize, String, crate::display::color::Rgb, f32)> = Vec::new();
        let fresh: Vec<(usize, usize, f32)> = self
            .typed_new
            .iter()
            .map(|&(at, count, when)| (at, at + count, self.anim.since(when, anim::Motion::Type)))
            .filter(|new| new.2 < 1.)
            .collect();
        let mut start = 0;
        for (i, line) in lines.iter().enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let line_start = start;
            start += chars.len() + 1;
            if i < view_line || i >= view_line + shown {
                continue;
            }
            let row = i - view_line;
            for (from, len, kind) in warp::highlight(line) {
                let parts = clip(&chars, from, from + len);
                // Flags stand out as filled tags.
                for (col, part) in parts.iter().filter(|_| kind == warp::Kind::Flag) {
                    let x = col_x(*col) - 0.35 * cell_w;
                    let w = (design::width(part) as f32 + 0.7) * cell_w;
                    let y = row_y(row);
                    let fill = mix(bg, ui.accent, 0.4);
                    rects.push(RenderRect::rounded(x, y, w, cell_h, fill, 1., 4. * scale));
                }
                let color = match kind {
                    // A name the shell does not know turns red once it is done.
                    warp::Kind::Command if !shell.commands.is_empty() => {
                        let name: String = chars[from..from + len].iter().collect();
                        let open = caret_index == line_start + from + len;
                        match known_command(&name, &shell) {
                            true => green,
                            false if open => fg,
                            false => ui.error,
                        }
                    },
                    warp::Kind::Command => green,
                    warp::Kind::Subcommand => pale_blue,
                    warp::Kind::Text => yellow,
                    warp::Kind::Operator => ui.accent,
                    warp::Kind::Flag | warp::Kind::Arg => fg,
                };
                // Letters typed just now are drawn apart, as they fade in.
                let new = |i: usize| {
                    let i = line_start + i;
                    fresh.iter().rev().find(|(a, b, _)| (*a..*b).contains(&i)).map(|new| new.2)
                };
                if fresh.is_empty() || (from..from + len).all(|i| new(i).is_none()) {
                    words.extend(parts.into_iter().map(|(col, part)| (row, col, part, color)));
                    continue;
                }
                let mut at = from;
                while at < from + len {
                    let strength = new(at);
                    let end = (at..from + len).find(|&i| new(i) != strength).unwrap_or(from + len);
                    for (col, part) in clip(&chars, at, end) {
                        match strength {
                            Some(t) => appearing.push((row, col, part, color, t)),
                            None => words.push((row, col, part, color)),
                        }
                    }
                    at = end;
                }
            }
            if let Some((a, b)) = selection {
                let from = a.saturating_sub(line_start);
                let to = b.saturating_sub(line_start);
                for (col, part) in clip(&chars, from, to) {
                    rects.push(RenderRect::rounded(
                        col_x(col),
                        row_y(row),
                        design::width(&part) as f32 * cell_w,
                        cell_h,
                        mix(bg, ui.accent, 0.35),
                        1.,
                        2. * scale,
                    ));
                }
            }
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (row, col, part, color) in words {
            self.draw_bar_at_col(&part, offset + row, text_col + col, color, bg);
        }
        if !appearing.is_empty() {
            for (row, col, part, color, t) in appearing {
                let rise = ((1. - t) * 3. * scale).round();
                let shade = mix(bg, color, 0.35 + 0.65 * t);
                self.draw_text_at(&part, col_x(col), row_y(row) + rise, shade);
            }
            self.renderer.resize(&size);
        }

        // Marks at the edges say that a long line goes on.
        for (row, line) in lines.iter().skip(view_line).take(shown).enumerate() {
            let wide = design::width(line);
            if view > 0 && text_col > 0 && wide > 0 {
                self.draw_bar_at_col("‹", offset + row, text_col - 1, ui.accent, bg);
            }
            if wide > view + visible_cols {
                let at = (text_col + visible_cols).min(size.columns().saturating_sub(1));
                self.draw_bar_at_col("›", offset + row, at, ui.accent, bg);
            }
        }
        // How much there is, and which part of it is shown.
        if let Some(card) = self.input_card.filter(|_| count > shown) {
            let (top, tall) = (row_y(0), shown as f32 * cell_h);
            let wide = (4. * scale).max(3.);
            let track = tabs::Area { x: card.x + card.width - wide - 5. * scale, y: top, width: wide, height: tall };
            let thumb = (tall * shown as f32 / count as f32).max(14. * scale).min(tall);
            let along = view_line as f32 / (count - shown) as f32;
            let thumb = tabs::Area { y: top + (tall - thumb) * along, height: thumb, ..track };
            let mut rects = Vec::new();
            design::fill(&mut rects, track, mix(bg, fg, 0.07), wide / 2.);
            design::fill(&mut rects, thumb, mix(bg, fg, 0.35), wide / 2.);
            self.renderer.draw_rects(&size, &metrics, rects);
        }

        // The suggestion follows the last line.
        let last = lines.len() - 1;
        if last >= view_line && last < view_line + shown {
            let wide = design::width(lines[last]);
            let ghost = if wide < view { "" } else { ghost.as_str() };
            let end = wide.saturating_sub(view);
            let first = ghost.split('\n').next().unwrap_or_default();
            let ghost = design::fit(first, visible_cols.saturating_sub(end));
            let color = ghost_color;
            self.draw_bar_at_col(&ghost, offset + last - view_line, text_col + end, color, bg);
        }

        cursor
    }

    pub(super) fn draw_bar_at_col(
        &mut self,
        text: &str,
        line_offset: usize,
        col: usize,
        fg: crate::display::color::Rgb,
        bg: crate::display::color::Rgb,
    ) {
        let num_cols = self.size_info.columns();
        let _ = num_cols;
        // Anchor to window bottom regardless of grid reservation, so the
        // bar can never slide below the visible area.
        let total_lines = ((self.size_info.height()
            - self.size_info.padding_y()
            - self.size_info.padding_bottom())
            / self.size_info.cell_height()) as usize;
        let base = total_lines.saturating_sub(self.command_footer_lines + self.command_popup_rows);
        let point = Point::new(base + line_offset, Column(col));
        self.renderer.draw_string_alpha(
            point,
            fg,
            bg,
            0.0,
            design::cells(text),
            &self.size_info,
            &mut self.glyph_cache,
        );
    }
}
