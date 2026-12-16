use crate::labels::fill;
use crate::model::PdfModel;
use crate::table::{table, totals};
use crate::text::{substitute, width, wrap};
use crate::theme::{Align, BaseFont, Block, PdfTheme, Rgb};

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub x: f32,
    pub y: f32,
    pub font: BaseFont,
    pub size: f32,
    pub color: Rgb,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub x1: f32,
    pub x2: f32,
    pub y: f32,
    pub width: f32,
    pub color: Rgb,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Element {
    Run(Run),
    Rule(Rule),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub elements: Vec<Element>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub title: String,
    pub pages: Vec<Page>,
    pub substituted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub font: BaseFont,
    pub size: f32,
    pub color: Rgb,
}

pub fn run(x: f32, y: f32, text: String, style: Style, align: Align) -> Element {
    let x = match align {
        Align::Left => x,
        Align::Right => x - width(&text, style.font, style.size),
    };
    Element::Run(Run {
        x,
        y: y - style.size,
        font: style.font,
        size: style.size,
        color: style.color,
        text,
    })
}

pub fn rule(theme: &PdfTheme, x1: f32, x2: f32, y: f32) -> Element {
    Element::Rule(Rule {
        x1,
        x2,
        y,
        width: theme.rule,
        color: theme.colors.accent,
    })
}

pub struct Flow<'a> {
    pub theme: &'a PdfTheme,
    pub pages: Vec<Page>,
    pub cursor: f32,
    pub bottom: f32,
    pub substituted: bool,
}

impl<'a> Flow<'a> {
    pub fn left(&self) -> f32 {
        self.theme.margins.left
    }

    pub fn content_width(&self) -> f32 {
        self.theme.page.width - self.theme.margins.left - self.theme.margins.right
    }

    pub fn top(&self) -> f32 {
        self.theme.page.height - self.theme.margins.top
    }

    pub fn style(&self, bold: bool, size: f32, color: Rgb) -> Style {
        let fonts = self.theme.fonts;
        Style {
            font: if bold { fonts.bold } else { fonts.regular },
            size,
            color,
        }
    }

    pub fn line_height(&self, size: f32) -> f32 {
        size * self.theme.spacing.leading
    }

    pub fn clean(&mut self, text: &str) -> String {
        let (clean, replaced) = substitute(text);
        self.substituted |= replaced;
        clean
    }

    pub fn lines(&mut self, text: &str, style: Style, max: f32) -> Vec<String> {
        let clean = self.clean(text);
        wrap(&clean, style.font, style.size, max)
    }

    pub fn new_page(&mut self) {
        self.pages.push(Page::default());
        self.cursor = self.top();
    }

    pub fn fits(&self, height: f32) -> bool {
        self.cursor - height >= self.bottom
    }

    pub fn push(&mut self, element: Element) {
        if let Some(page) = self.pages.last_mut() {
            page.elements.push(element);
        }
    }

    pub fn put(&mut self, x: f32, y: f32, text: String, style: Style, align: Align) {
        self.push(run(x, y, text, style, align));
    }

    pub fn rule(&mut self, x1: f32, x2: f32, y: f32) {
        self.push(rule(self.theme, x1, x2, y));
    }

    pub fn paragraph(&mut self, text: &str, style: Style) {
        let left = self.left();
        let lines = self.lines(text, style, self.content_width());
        let height = self.line_height(style.size);
        for line in lines {
            if !self.fits(height) {
                self.new_page();
            }
            self.put(left, self.cursor, line, style, Align::Left);
            self.cursor -= height;
        }
    }
}

struct Line {
    text: String,
    style: Style,
    align: Align,
    label: Option<(String, Style)>,
}

fn add(flow: &mut Flow, lines: &mut Vec<Line>, text: &str, style: Style, width: f32) {
    for text in flow.lines(text, style, width) {
        let align = Align::Left;
        lines.push(Line {
            text,
            style,
            align,
            label: None,
        });
    }
}

fn party(flow: &mut Flow, lines: &mut Vec<Line>, party: &[String], width: f32) {
    let theme = flow.theme;
    for (index, text) in party.iter().enumerate() {
        let style = flow.style(index == 0, theme.sizes.body, theme.colors.text);
        add(flow, lines, text, style, width);
    }
}

fn title(flow: &mut Flow, lines: &mut Vec<Line>, model: &PdfModel, width: f32) {
    let theme = flow.theme;
    let style = flow.style(true, theme.sizes.title, theme.colors.text);
    add(flow, lines, &model.title, style, width);
    if let Some(mark) = &model.draft_mark {
        let style = flow.style(true, theme.sizes.mark, theme.colors.accent);
        add(flow, lines, mark, style, width);
    }
    if let Some(number) = &model.number {
        let style = flow.style(true, theme.sizes.body, theme.colors.text);
        add(flow, lines, number, style, width);
    }
}

fn meta(flow: &mut Flow, lines: &mut Vec<Line>, model: &PdfModel, width: f32) {
    let theme = flow.theme;
    let body = flow.style(false, theme.sizes.body, theme.colors.text);
    let label_style = flow.style(false, theme.sizes.body, theme.colors.accent);
    for row in &model.meta {
        match &row.label {
            Some(label) => {
                let label = flow.clean(label);
                let text = flow.clean(&row.value);
                lines.push(Line {
                    text,
                    style: body,
                    align: Align::Right,
                    label: Some((label, label_style)),
                });
            }
            None => add(flow, lines, &row.value, body, width),
        }
    }
}

fn column_lines(flow: &mut Flow, model: &PdfModel, block: Block, width: f32) -> Vec<Line> {
    let mut lines = Vec::new();
    match block {
        Block::Seller => party(flow, &mut lines, &model.seller_block, width),
        Block::Buyer => party(flow, &mut lines, &model.buyer_block, width),
        Block::Title => title(flow, &mut lines, model, width),
        Block::Meta => meta(flow, &mut lines, model, width),
    }
    lines
}

fn top_column(flow: &mut Flow, model: &PdfModel, blocks: &[Block], x: f32, width: f32) -> f32 {
    let mut cursor = flow.top();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            cursor -= flow.theme.spacing.block;
        }
        for line in column_lines(flow, model, *block, width) {
            if let Some((label, style)) = line.label {
                flow.put(x, cursor, label, style, Align::Left);
            }
            let at = match line.align {
                Align::Left => x,
                Align::Right => x + width,
            };
            let height = flow.line_height(line.style.size);
            flow.put(at, cursor, line.text, line.style, line.align);
            cursor -= height;
        }
    }
    cursor
}

fn opening(flow: &mut Flow, model: &PdfModel) {
    let theme = flow.theme;
    let subject = flow.style(true, theme.sizes.subject, theme.colors.text);
    let intro = flow.style(false, theme.sizes.body, theme.colors.text);
    let texts = [(&model.subject, subject), (&model.intro, intro)];
    let mut drawn = false;
    for (text, style) in texts {
        if let Some(text) = text {
            flow.paragraph(text, style);
            drawn = true;
        }
    }
    if drawn {
        flow.cursor -= theme.spacing.block;
    }
}

fn footer(flow: &mut Flow, model: &PdfModel) -> Vec<String> {
    let theme = flow.theme;
    let style = flow.style(false, theme.sizes.footer, theme.colors.accent);
    let joined = model.footer.join(&theme.separator);
    let width = flow.content_width();
    flow.lines(&joined, style, width)
}

fn footer_top(flow: &Flow, lines: usize) -> f32 {
    let theme = flow.theme;
    theme.margins.bottom + flow.line_height(theme.sizes.footer) * (lines + 1) as f32
}

fn finish(flow: &mut Flow, model: &PdfModel, footer_lines: &[String]) {
    let theme = flow.theme;
    let style = flow.style(false, theme.sizes.footer, theme.colors.accent);
    let height = flow.line_height(style.size);
    let left = flow.left();
    let right = left + flow.content_width();
    let top = footer_top(flow, footer_lines.len());
    let label = flow.clean(&model.page_label);
    let count = flow.pages.len().to_string();
    for (index, page) in flow.pages.iter_mut().enumerate() {
        let number = (index + 1).to_string();
        let numbering = fill(&label, &[("page", &number), ("pages", &count)]);
        page.elements.push(rule(theme, left, right, top));
        let mut cursor = top;
        for line in footer_lines {
            page.elements
                .push(run(left, cursor, line.clone(), style, Align::Left));
            cursor -= height;
        }
        page.elements
            .push(run(right, cursor, numbering, style, Align::Right));
    }
}

pub fn layout(model: &PdfModel, theme: &PdfTheme) -> Layout {
    let mut flow = Flow {
        theme,
        pages: Vec::new(),
        cursor: f32::default(),
        bottom: theme.margins.bottom,
        substituted: false,
    };
    flow.new_page();
    let footer_lines = footer(&mut flow, model);
    flow.bottom = footer_top(&flow, footer_lines.len()) + theme.spacing.block;
    let width = flow.content_width();
    let split = width * theme.spacing.top_split;
    let left = flow.left();
    let gap = theme.spacing.block;
    let right_end = top_column(
        &mut flow,
        model,
        &theme.top_right,
        left + split,
        width - split,
    );
    let left_end = top_column(&mut flow, model, &theme.top_left, left, split - gap);
    flow.cursor = left_end.min(right_end) - gap;
    opening(&mut flow, model);
    table(&mut flow, model);
    totals(&mut flow, model);
    let body = flow.style(false, theme.sizes.body, theme.colors.text);
    let sections = model
        .vat_notes
        .iter()
        .chain(&model.payment)
        .chain(&model.notes);
    for section in sections {
        flow.cursor -= theme.spacing.row;
        flow.paragraph(section, body);
    }
    finish(&mut flow, model, &footer_lines);
    let title = match &model.number {
        Some(number) => format!("{} {number}", model.title),
        None => model.title.clone(),
    };
    Layout {
        title,
        pages: flow.pages,
        substituted: flow.substituted,
    }
}
