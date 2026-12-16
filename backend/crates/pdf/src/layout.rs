use crate::bottom::{acceptance, bottom_row, finish, footer_rule};
use crate::head::{address, brand};
use crate::model::{Branding, Logo, PdfModel};
use crate::table::table;
use crate::text::{substitute, width, wrap};
use crate::theme::{Align, BaseFont, PdfTheme, Rgb};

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub area: Area,
    pub radius: f32,
    pub width: f32,
    pub color: Rgb,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Element {
    Run(Run),
    Rule(Rule),
    Fill(Area, Rgb),
    Frame(Frame),
    Image(Area),
}

impl Element {
    pub fn shifted(mut self, dy: f32) -> Element {
        match &mut self {
            Element::Run(run) => run.y += dy,
            Element::Rule(rule) => rule.y += dy,
            Element::Fill(area, _) | Element::Image(area) => area.y += dy,
            Element::Frame(frame) => frame.area.y += dy,
        }
        self
    }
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
    pub logo: Option<Logo>,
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

pub fn rule(x1: f32, x2: f32, y: f32, width: f32, color: Rgb) -> Element {
    Element::Rule(Rule {
        x1,
        x2,
        y,
        width,
        color,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sheet {
    pub elements: Vec<Element>,
    pub height: f32,
}

pub struct Flow<'a> {
    pub theme: &'a PdfTheme,
    pub pages: Vec<Page>,
    pub cursor: f32,
    pub bottom: f32,
    pub substituted: bool,
    pub brand: Rgb,
    pub running: String,
}

impl<'a> Flow<'a> {
    pub fn left(&self) -> f32 {
        self.theme.margins.left
    }

    pub fn content_width(&self) -> f32 {
        self.theme.page.width - self.theme.margins.left - self.theme.margins.right
    }

    pub fn right(&self) -> f32 {
        self.left() + self.content_width()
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
        let theme = self.theme;
        let bar = theme.header.bar;
        let page = theme.page;
        self.pages.push(Page::default());
        let area = Area {
            x: f32::default(),
            y: page.height - bar,
            width: page.width,
            height: bar,
        };
        self.push(Element::Fill(area, self.brand));
        self.cursor = self.top();
        if self.pages.len() > 1 {
            let style = self.style(false, theme.sizes.running, theme.colors.accent);
            let running = self.clean(&self.running.clone());
            self.put(self.right(), self.cursor, running, style, Align::Right);
            self.cursor -= self.line_height(style.size) + theme.spacing.block;
        }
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

    pub fn place(&mut self, sheet: Sheet) {
        if !self.fits(sheet.height) {
            self.new_page();
        }
        let dy = self.cursor;
        for element in sheet.elements {
            self.push(element.shifted(dy));
        }
        self.cursor -= sheet.height;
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

pub fn layout(model: &PdfModel, theme: &PdfTheme, branding: &Branding) -> Layout {
    let title = match &model.number {
        Some(number) => format!("{} {number}", model.title),
        None => model.title.clone(),
    };
    let logo = branding.logo();
    let mut flow = Flow {
        theme,
        pages: Vec::new(),
        cursor: f32::default(),
        bottom: footer_rule(theme) + theme.spacing.block,
        substituted: false,
        brand: branding.accent.unwrap_or(theme.colors.text),
        running: title.clone(),
    };
    flow.new_page();
    let header_end = brand(&mut flow, model, logo);
    flow.cursor = address(&mut flow, model, header_end) - theme.spacing.block;
    opening(&mut flow, model);
    table(&mut flow, model);
    flow.cursor -= theme.spacing.block;
    bottom_row(&mut flow, model);
    acceptance(&mut flow, model);
    finish(&mut flow, model);
    Layout {
        title,
        pages: flow.pages,
        substituted: flow.substituted,
        logo: logo.cloned(),
    }
}
