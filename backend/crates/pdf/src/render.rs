use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

use crate::layout::{Element, Layout, Run};
use crate::text::encode;
use crate::theme::{BaseFont, PdfTheme};

pub const REGULAR: Name<'static> = Name(b"F1");
pub const BOLD: Name<'static> = Name(b"F2");
pub const WIN_ANSI: Name<'static> = Name(b"WinAnsiEncoding");

fn font_name(theme: &PdfTheme, font: BaseFont) -> Name<'static> {
    if font == theme.fonts.regular {
        REGULAR
    } else {
        BOLD
    }
}

fn text(content: &mut Content, theme: &PdfTheme, run: &Run) {
    let color = run.color;
    content.set_fill_rgb(color.r, color.g, color.b);
    content.begin_text();
    content.set_font(font_name(theme, run.font), run.size);
    content.next_line(run.x, run.y);
    content.show(Str(&encode(&run.text)));
    content.end_text();
}

fn page_content(theme: &PdfTheme, elements: &[Element]) -> Vec<u8> {
    let mut content = Content::new();
    for element in elements {
        match element {
            Element::Run(run) => text(&mut content, theme, run),
            Element::Rule(rule) => {
                let color = rule.color;
                content.set_stroke_rgb(color.r, color.g, color.b);
                content.set_line_width(rule.width);
                content.move_to(rule.x1, rule.y);
                content.line_to(rule.x2, rule.y);
                content.stroke();
            }
        }
    }
    content.finish().to_vec()
}

pub fn render(layout: &Layout, theme: &PdfTheme) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let regular = Ref::new(3);
    let bold = Ref::new(4);
    let info = Ref::new(5);
    let first = 6;
    let page_ids: Vec<Ref> = (0..)
        .step_by(2)
        .take(layout.pages.len())
        .map(|offset| Ref::new(first + offset))
        .collect();
    pdf.catalog(catalog).pages(tree);
    let count: i32 = page_ids.iter().map(|_| 1).sum();
    pdf.pages(tree).kids(page_ids.iter().copied()).count(count);
    let size = theme.page;
    for (page, id) in layout.pages.iter().zip(&page_ids) {
        let content_id = Ref::new(id.get() + 1);
        let mut writer = pdf.page(*id);
        writer.parent(tree);
        writer.media_box(Rect::new(
            f32::default(),
            f32::default(),
            size.width,
            size.height,
        ));
        writer.contents(content_id);
        let mut resources = writer.resources();
        let mut fonts = resources.fonts();
        fonts.pair(REGULAR, regular);
        fonts.pair(BOLD, bold);
        fonts.finish();
        resources.finish();
        writer.finish();
        pdf.stream(content_id, &page_content(theme, &page.elements));
    }
    for (id, font) in [(regular, theme.fonts.regular), (bold, theme.fonts.bold)] {
        let mut writer = pdf.type1_font(id);
        writer.base_font(Name(font.name().as_bytes()));
        writer.encoding_predefined(WIN_ANSI);
    }
    let mut document = pdf.document_info(info);
    document.title(TextStr(&layout.title));
    document.producer(TextStr(""));
    document.finish();
    pdf.finish()
}
