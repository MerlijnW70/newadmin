use crate::layout::{Flow, Style, rule};
use crate::model::{LineRow, PdfModel};
use crate::theme::{Align, Rgb};

pub type Edges = [f32; 7];

pub const ALIGNS: [Align; 6] = [
    Align::Left,
    Align::Left,
    Align::Right,
    Align::Right,
    Align::Right,
    Align::Right,
];

pub fn edges(flow: &Flow) -> Edges {
    let columns = flow.theme.columns;
    let left = flow.left();
    let right = flow.right();
    let amount = right - columns.amount;
    let vat = amount - columns.vat;
    let price = vat - columns.price;
    let quantity = price - columns.quantity;
    [
        left,
        left + columns.position,
        quantity,
        price,
        vat,
        amount,
        right,
    ]
}

fn spans(edges: &Edges) -> impl Iterator<Item = (f32, f32)> {
    edges.iter().copied().zip(edges.iter().copied().skip(1))
}

fn cell(flow: &Flow, index: usize, (left, right): (f32, f32), align: Align) -> (f32, f32) {
    let gap = if index == 0 {
        f32::default()
    } else {
        flow.theme.spacing.gap
    };
    let x = match align {
        Align::Left => left + gap,
        Align::Right => right,
    };
    (x, right - left - gap)
}

type Cell = Vec<(String, Style)>;

fn cell_height(flow: &Flow, cell: &Cell) -> f32 {
    cell.iter()
        .map(|(_, style)| flow.line_height(style.size))
        .sum()
}

fn place(flow: &mut Flow, edges: &Edges, cells: &[Cell]) {
    let top = flow.cursor;
    for (index, ((lines, align), span)) in cells.iter().zip(ALIGNS).zip(spans(edges)).enumerate() {
        let (x, _) = cell(flow, index, span, align);
        let mut y = top;
        for (text, style) in lines {
            flow.put(x, y, text.clone(), *style, align);
            y -= flow.line_height(style.size);
        }
    }
}

fn header(flow: &mut Flow, model: &PdfModel, edges: &Edges) {
    let theme = flow.theme;
    let style = flow.style(true, theme.sizes.caption, theme.colors.accent);
    let cells: Vec<Cell> = model
        .headers
        .iter()
        .map(|text| vec![(flow.clean(&text.to_uppercase()), style)])
        .collect();
    place(flow, edges, &cells);
    flow.cursor -= flow.line_height(style.size) + theme.spacing.row;
    let heavy = theme.strokes.heavy;
    let text = theme.colors.text;
    flow.push(rule(edges[0], edges[6], flow.cursor, heavy, text));
}

fn wrapped(flow: &mut Flow, text: &str, style: Style, room: f32) -> Cell {
    let lines = flow.lines(text, style, room);
    lines.into_iter().map(|line| (line, style)).collect()
}

fn cells(flow: &mut Flow, row: &LineRow, edges: &Edges, color: Rgb) -> Vec<Cell> {
    let theme = flow.theme;
    let plain = flow.style(false, theme.sizes.table, color);
    let bold = flow.style(true, theme.sizes.table, color);
    let detail = flow.style(false, theme.sizes.detail, theme.colors.accent);
    let position = row.position.clone().unwrap_or_default();
    let texts = [
        &position,
        &row.title,
        &row.quantity,
        &row.unit_price,
        &row.vat,
        &row.amount,
    ];
    let mut cells = Vec::new();
    for (index, ((text, align), span)) in
        texts.into_iter().zip(ALIGNS).zip(spans(edges)).enumerate()
    {
        let (_, room) = cell(flow, index, span, align);
        let style = if index == 1 { bold } else { plain };
        let mut lines = wrapped(flow, text, style, room);
        if index == 1 {
            for text in &row.details {
                lines.extend(wrapped(flow, text, detail, room));
            }
        }
        cells.push(lines);
    }
    cells
}

fn line(flow: &mut Flow, model: &PdfModel, edges: &Edges, row: &LineRow, color: Rgb) {
    let theme = flow.theme;
    let cells = cells(flow, row, edges, color);
    let content = cells
        .iter()
        .map(|cell| cell_height(flow, cell))
        .fold(f32::default(), f32::max);
    let height = content + theme.spacing.pad + theme.spacing.pad;
    if !flow.fits(height) {
        flow.new_page();
        header(flow, model, edges);
    }
    flow.cursor -= theme.spacing.pad;
    place(flow, edges, &cells);
    flow.cursor -= content + theme.spacing.pad;
    let thin = theme.strokes.thin;
    flow.push(rule(
        edges[0],
        edges[6],
        flow.cursor,
        thin,
        theme.colors.line,
    ));
}

fn section(flow: &mut Flow, model: &PdfModel, edges: &Edges) {
    let theme = flow.theme;
    let style = flow.style(true, theme.sizes.caption, theme.colors.accent);
    let height = theme.spacing.section + flow.line_height(style.size);
    let text = flow.clean(&model.optional_heading.to_uppercase());
    let x = edges[1] + theme.spacing.gap;
    let first = model.optional_lines.first();
    let lead = match first {
        Some(first) => {
            let cells = cells(flow, first, edges, theme.colors.accent);
            let content = cells
                .iter()
                .map(|cell| cell_height(flow, cell))
                .fold(f32::default(), f32::max);
            content + theme.spacing.pad + theme.spacing.pad
        }
        None => f32::default(),
    };
    if !flow.fits(height + lead) {
        flow.new_page();
        header(flow, model, edges);
    }
    flow.cursor -= theme.spacing.section;
    flow.put(x, flow.cursor, text, style, Align::Left);
    flow.cursor -= flow.line_height(style.size);
}

pub fn table(flow: &mut Flow, model: &PdfModel) {
    let edges = edges(flow);
    header(flow, model, &edges);
    let theme = flow.theme;
    for row in &model.lines {
        line(flow, model, &edges, row, theme.colors.text);
    }
    if model.optional_lines.is_empty() {
        return;
    }
    section(flow, model, &edges);
    for row in &model.optional_lines {
        line(flow, model, &edges, row, theme.colors.accent);
    }
}
