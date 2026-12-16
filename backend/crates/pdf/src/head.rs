use crate::layout::{Area, Element, Flow, Style, rule};
use crate::model::{Logo, MetaRow, PdfModel};
use crate::text::width;
use crate::theme::Align;

pub fn logo_size(logo: &Logo, max_width: f32, max_height: f32) -> (f32, f32) {
    let (pixels_wide, pixels_high) = (logo.width as f32, logo.height as f32);
    let scale = (max_width / pixels_wide).min(max_height / pixels_high);
    (pixels_wide * scale, pixels_high * scale)
}

fn column(
    flow: &mut Flow,
    lines: &[(String, Style)],
    x: f32,
    top: f32,
    room: f32,
    align: Align,
) -> f32 {
    let mut cursor = top;
    for (text, style) in lines {
        for line in flow.lines(text, *style, room) {
            flow.put(x, cursor, line, *style, align);
            cursor -= flow.line_height(style.size);
        }
    }
    cursor
}

pub fn brand(flow: &mut Flow, model: &PdfModel, logo: Option<&Logo>) -> f32 {
    let theme = flow.theme;
    let header = theme.header;
    let top = flow.top();
    let left = flow.left();
    let left_end = match logo {
        Some(logo) => {
            let (width, height) = logo_size(logo, header.logo_width, header.logo_height);
            let y = top - height;
            flow.push(Element::Image(Area {
                x: left,
                y,
                width,
                height,
            }));
            y
        }
        None => {
            let style = flow.style(true, theme.sizes.wordmark, theme.colors.text);
            let lines = [(model.wordmark.clone(), style)];
            column(flow, &lines, left, top, header.wordmark_width, Align::Left)
        }
    };
    let size = theme.sizes.sender;
    let sender: Vec<(String, Style)> = model
        .sender
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let first = index == 0;
            let color = if first {
                theme.colors.text
            } else {
                theme.colors.accent
            };
            (text.clone(), flow.style(first, size, color))
        })
        .collect();
    let room = flow.content_width() - header.wordmark_width - theme.spacing.block;
    let right = flow.right();
    let right_end = column(flow, &sender, right, top, room, Align::Right);
    left_end.min(right_end)
}

fn buyer(flow: &mut Flow, model: &PdfModel, top: f32) -> f32 {
    let theme = flow.theme;
    let header = theme.header;
    let left = flow.left();
    let size = theme.sizes.return_line;
    let style = flow.style(false, size, theme.colors.accent);
    let joined = model.return_line.join(&theme.separator);
    let lines = [(joined, style)];
    let mut cursor = column(flow, &lines, left, top, header.left_column, Align::Left);
    cursor -= header.return_gap;
    let line = theme.colors.line;
    let end = left + header.left_column;
    flow.push(rule(left, end, cursor, theme.strokes.thin, line));
    cursor -= header.window_gap;
    let size = theme.sizes.body;
    let mut lines: Vec<(String, Style)> = model
        .buyer_block
        .iter()
        .enumerate()
        .map(|(index, text)| {
            (
                text.clone(),
                flow.style(index == 0, size, theme.colors.text),
            )
        })
        .collect();
    let grey = flow.style(false, size, theme.colors.accent);
    lines.extend(model.buyer_vat.iter().map(|vat| (vat.clone(), grey)));
    column(flow, &lines, left, cursor, header.left_column, Align::Left)
}

fn meta_row(flow: &mut Flow, row: &MetaRow, x: f32, top: f32) -> f32 {
    let theme = flow.theme;
    let size = theme.sizes.meta;
    let value = flow.style(false, size, theme.colors.text);
    let right = flow.right();
    let room = right - x;
    match &row.label {
        Some(label) => {
            let style = flow.style(false, size, theme.colors.accent);
            let label = flow.clean(label);
            let used = width(&label, style.font, style.size) + theme.spacing.gap;
            flow.put(x, top, label, style, Align::Left);
            let lines = [(row.value.clone(), value)];
            column(flow, &lines, right, top, room - used, Align::Right)
        }
        None => {
            let lines = [(row.value.clone(), value)];
            column(flow, &lines, x, top, room, Align::Left)
        }
    }
}

fn details(flow: &mut Flow, model: &PdfModel, top: f32) -> f32 {
    let theme = flow.theme;
    let header = theme.header;
    let x = flow.left() + header.left_column + header.column_gap;
    let room = flow.right() - x;
    let mut lines = vec![(
        model.title.clone(),
        flow.style(true, theme.sizes.title, theme.colors.text),
    )];
    if let Some(mark) = &model.draft_mark {
        let style = flow.style(true, theme.sizes.mark, theme.colors.accent);
        lines.push((mark.clone(), style));
    }
    let mut cursor = column(flow, &lines, x, top, room, Align::Left);
    for row in &model.meta {
        cursor = meta_row(flow, row, x, cursor) - theme.spacing.row;
    }
    cursor
}

pub fn address(flow: &mut Flow, model: &PdfModel, header_end: f32) -> f32 {
    let theme = flow.theme;
    let fixed = theme.page.height - theme.header.address_top;
    let top = fixed.min(header_end - theme.spacing.block);
    let left = buyer(flow, model, top);
    let right = details(flow, model, top);
    left.min(right)
}
