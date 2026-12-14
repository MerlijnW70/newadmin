use crate::layout::{Flow, Style};
use crate::model::{LineRow, PdfModel};
use crate::text::width;
use crate::theme::Align;

pub type Edges = [f32; 7];

pub fn edges(flow: &Flow) -> Edges {
    let columns = &flow.theme.columns;
    let total: f32 = columns.iter().map(|column| column.width).sum();
    let left = flow.left();
    let scale = flow.content_width() / total;
    let mut edges = [left; 7];
    let mut reached = left;
    for (edge, column) in edges.iter_mut().skip(1).zip(columns) {
        reached += column.width * scale;
        *edge = reached;
    }
    edges
}

fn spans(edges: &Edges) -> impl Iterator<Item = (f32, f32)> {
    edges.iter().copied().zip(edges.iter().copied().skip(1))
}

fn cell_x((left, right): (f32, f32), align: Align, padding: f32) -> f32 {
    match align {
        Align::Left => left + padding,
        Align::Right => right - padding,
    }
}

fn place(flow: &mut Flow, edges: &Edges, cells: &[Vec<(String, Style)>]) {
    let theme = flow.theme;
    let height = flow.line_height(theme.sizes.table);
    for ((lines, column), span) in cells.iter().zip(&theme.columns).zip(spans(edges)) {
        let align = column.align;
        let x = cell_x(span, align, theme.spacing.cell);
        let mut y = flow.cursor;
        for (text, style) in lines {
            flow.put(x, y, text.clone(), *style, align);
            y -= height;
        }
    }
}

fn header(flow: &mut Flow, model: &PdfModel, edges: &Edges) {
    let theme = flow.theme;
    let style = flow.style(true, theme.sizes.table, theme.colors.text);
    let cells: Vec<Vec<(String, Style)>> = model
        .headers
        .iter()
        .map(|text| vec![(flow.clean(text), style)])
        .collect();
    place(flow, edges, &cells);
    flow.cursor -= flow.line_height(style.size);
    flow.rule(edges[0], edges[6], flow.cursor);
    flow.cursor -= theme.spacing.row;
}

fn cells(flow: &mut Flow, row: &LineRow, edges: &Edges) -> Vec<Vec<(String, Style)>> {
    let theme = flow.theme;
    let style = flow.style(false, theme.sizes.table, theme.colors.text);
    let accent = flow.style(false, theme.sizes.table, theme.colors.accent);
    let texts = [
        &row.description,
        &row.quantity,
        &row.unit,
        &row.unit_price,
        &row.vat,
        &row.amount,
    ];
    let mut cells = Vec::new();
    for (index, (text, (left, right))) in texts.into_iter().zip(spans(edges)).enumerate() {
        let room = right - left - theme.spacing.cell - theme.spacing.cell;
        let mut lines: Vec<(String, Style)> = flow
            .lines(text, style, room)
            .into_iter()
            .map(|line| (line, style))
            .collect();
        if index == 0
            && let Some(marker) = &row.marker
        {
            let marked = flow.lines(marker, accent, room);
            lines.extend(marked.into_iter().map(|line| (line, accent)));
        }
        cells.push(lines);
    }
    cells
}

pub fn table(flow: &mut Flow, model: &PdfModel) {
    let edges = edges(flow);
    header(flow, model, &edges);
    let theme = flow.theme;
    let line_height = flow.line_height(theme.sizes.table);
    for row in &model.lines {
        let cells = cells(flow, row, &edges);
        let count = cells.iter().map(Vec::len).max().unwrap_or_default();
        let height = line_height * count as f32 + theme.spacing.row;
        if !flow.fits(height) {
            flow.new_page();
            header(flow, model, &edges);
        }
        place(flow, &edges, &cells);
        flow.cursor -= height;
    }
    flow.rule(edges[0], edges[6], flow.cursor);
}

pub fn totals(flow: &mut Flow, model: &PdfModel) {
    let theme = flow.theme;
    let content = flow.content_width();
    let right = flow.left() + content;
    let start = right - content * theme.spacing.totals_width;
    let line_height = flow.line_height(theme.sizes.body);
    let mut rows = Vec::new();
    for row in &model.totals {
        let style = flow.style(row.strong, theme.sizes.body, theme.colors.text);
        let amount = flow.clean(&row.amount);
        let room = right - start - width(&amount, style.font, style.size) - theme.spacing.block;
        let label = flow.lines(&row.label, style, room);
        rows.push((label, amount, style, row.strong));
    }
    let count: usize = rows.iter().map(|(label, ..)| label.len()).sum();
    let height = theme.spacing.block + line_height * count as f32;
    if !flow.fits(height) {
        flow.new_page();
    }
    flow.cursor -= theme.spacing.block;
    for (label, amount, style, strong) in rows {
        if strong {
            flow.rule(start, right, flow.cursor);
        }
        flow.put(right, flow.cursor, amount, style, Align::Right);
        for line in label {
            flow.put(start, flow.cursor, line, style, Align::Left);
            flow.cursor -= line_height;
        }
    }
}
