use crate::labels::fill;
use crate::layout::{Area, Element, Flow, Frame, Sheet, Style, rule, run};
use crate::model::{PdfModel, TotalKind};
use crate::text::width;
use crate::theme::{Align, PdfTheme};

fn lines_at(
    flow: &mut Flow,
    out: &mut Vec<Element>,
    text: &str,
    style: Style,
    (x, top): (f32, f32),
    room: f32,
    align: Align,
) -> f32 {
    let mut y = top;
    for line in flow.lines(text, style, room) {
        out.push(run(x, y, line, style, align));
        y -= flow.line_height(style.size);
    }
    y
}

fn terms(flow: &mut Flow, model: &PdfModel, out: &mut Vec<Element>) -> f32 {
    let theme = flow.theme;
    let spacing = theme.spacing;
    let x = flow.left();
    let room = spacing.terms_width;
    let terms = &model.terms;
    let heading = flow.style(true, theme.sizes.caption, theme.colors.accent);
    let title = terms.heading.to_uppercase();
    let mut y = lines_at(
        flow,
        out,
        &title,
        heading,
        (x, f32::default()),
        room,
        Align::Left,
    );
    y -= spacing.row;
    let label = flow.style(false, theme.sizes.meta, theme.colors.accent);
    let value = flow.style(false, theme.sizes.meta, theme.colors.text);
    let indent = spacing.label_width;
    for row in &terms.rows {
        let name = row.label.clone().unwrap_or_default();
        let room_label = indent - spacing.gap;
        let left = lines_at(flow, out, &name, label, (x, y), room_label, Align::Left);
        let at = (x + indent, y);
        let right = lines_at(flow, out, &row.value, value, at, room - indent, Align::Left);
        y = left.min(right);
    }
    if let Some(text) = &terms.text {
        y = lines_at(flow, out, text, value, (x, y), room, Align::Left);
    }
    for text in model.vat_notes.iter().chain(&model.notes) {
        y -= spacing.row;
        y = lines_at(flow, out, text, value, (x, y), room, Align::Left);
    }
    y
}

fn totals(flow: &mut Flow, model: &PdfModel, out: &mut Vec<Element>) -> f32 {
    let theme = flow.theme;
    let spacing = theme.spacing;
    let sizes = theme.sizes;
    let colors = theme.colors;
    let right = flow.right();
    let start = right - spacing.totals_width;
    let mut y = f32::default();
    for row in &model.totals {
        let (label, amount) = match row.kind {
            TotalKind::Plain => (
                flow.style(false, sizes.table, colors.accent),
                flow.style(false, sizes.table, colors.text),
            ),
            TotalKind::Note => (
                flow.style(false, sizes.detail, colors.accent),
                flow.style(false, sizes.detail, colors.accent),
            ),
            TotalKind::Total | TotalKind::Due => (
                flow.style(true, sizes.total, colors.text),
                flow.style(true, sizes.total, flow.brand),
            ),
        };
        if row.kind == TotalKind::Total {
            out.push(rule(start, right, y, theme.strokes.heavy, colors.text));
            y -= spacing.pad;
        }
        let shown = flow.clean(&row.amount);
        let used = width(&shown, amount.font, amount.size) + spacing.gap;
        let room = spacing.totals_width - used;
        let end = lines_at(flow, out, &row.label, label, (start, y), room, Align::Left);
        out.push(run(right, y, shown, amount, Align::Right));
        y = end - spacing.row;
    }
    y
}

pub fn bottom_row(flow: &mut Flow, model: &PdfModel) {
    let mut elements = Vec::new();
    let left = terms(flow, model, &mut elements);
    let right = totals(flow, model, &mut elements);
    let height = -left.min(right);
    flow.place(Sheet { elements, height });
}

pub fn acceptance(flow: &mut Flow, model: &PdfModel) {
    let Some(acceptance) = &model.acceptance else {
        return;
    };
    let theme = flow.theme;
    let spacing = theme.spacing;
    let colors = theme.colors;
    flow.cursor -= spacing.block;
    let pad = spacing.box_pad;
    let left = flow.left();
    let inner = flow.content_width() - pad - pad;
    let x = left + pad;
    let split = inner * spacing.split;
    let mut out = Vec::new();
    let heading = flow.style(true, theme.sizes.table, colors.text);
    let top = (x, -pad);
    let y = lines_at(
        flow,
        &mut out,
        &acceptance.heading,
        heading,
        top,
        split - spacing.gap,
        Align::Left,
    );
    let detail = flow.style(false, theme.sizes.detail, colors.accent);
    let text_end = lines_at(
        flow,
        &mut out,
        &acceptance.text,
        detail,
        (x, y),
        split - spacing.gap,
        Align::Left,
    );
    let sign_x = x + split;
    let sign_width = inner - split;
    let line_width = (sign_width - spacing.gap) * spacing.split;
    let line_y = -pad - spacing.sign_height;
    let caption = flow.style(false, theme.sizes.caption, colors.accent);
    let mut sign_end = line_y;
    for (index, label) in [&acceptance.name, &acceptance.signature]
        .into_iter()
        .enumerate()
    {
        let start = if index == 0 {
            sign_x
        } else {
            sign_x + line_width + spacing.gap
        };
        out.push(rule(
            start,
            start + line_width,
            line_y,
            theme.strokes.thin,
            colors.accent,
        ));
        let at = (start, line_y - spacing.row);
        sign_end = lines_at(flow, &mut out, label, caption, at, line_width, Align::Left);
    }
    let height = pad - text_end.min(sign_end);
    out.push(Element::Frame(Frame {
        area: Area {
            x: left,
            y: -height,
            width: flow.content_width(),
            height,
        },
        radius: spacing.radius,
        width: theme.strokes.frame,
        color: colors.line,
    }));
    flow.place(Sheet {
        elements: out,
        height,
    });
}

pub fn footer_line(theme: &PdfTheme) -> f32 {
    theme.margins.bottom + theme.sizes.footer * theme.spacing.leading
}

pub fn footer_rule(theme: &PdfTheme) -> f32 {
    footer_line(theme) + theme.spacing.footer_gap
}

pub fn finish(flow: &mut Flow, model: &PdfModel) {
    let theme = flow.theme;
    let style = flow.style(false, theme.sizes.footer, theme.colors.accent);
    let left = flow.left();
    let right = flow.right();
    let top = footer_line(theme);
    let line_y = footer_rule(theme);
    let joined = model.footer.join(&theme.separator);
    let joined = flow.clean(&joined);
    let label = flow.clean(&model.page_label);
    let count = flow.pages.len().to_string();
    for (index, page) in flow.pages.iter_mut().enumerate() {
        let number = (index + 1).to_string();
        let numbering = fill(&label, &[("page", &number), ("pages", &count)]);
        let thin = theme.strokes.thin;
        page.elements
            .push(rule(left, right, line_y, thin, theme.colors.line));
        if !joined.is_empty() {
            page.elements
                .push(run(left, top, joined.clone(), style, Align::Left));
        }
        page.elements
            .push(run(right, top, numbering, style, Align::Right));
    }
}
