use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

use crate::layout::{Area, Element, Frame, Layout, Run};
use crate::model::Logo;
use crate::text::encode;
use crate::theme::{BaseFont, KAPPA, PdfTheme, Rgb};

pub const REGULAR: Name<'static> = Name(b"F1");
pub const BOLD: Name<'static> = Name(b"F2");
pub const IMAGE: Name<'static> = Name(b"Im1");
pub const WIN_ANSI: Name<'static> = Name(b"WinAnsiEncoding");
pub const BITS: i32 = 8;
pub const FIRST_PAGE: i32 = 7;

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

fn fill(content: &mut Content, area: &Area, color: Rgb) {
    content.set_fill_rgb(color.r, color.g, color.b);
    content.rect(area.x, area.y, area.width, area.height);
    content.fill_nonzero();
}

fn frame(content: &mut Content, frame: &Frame) {
    let Area {
        x,
        y,
        width,
        height,
    } = frame.area;
    let (right, top) = (x + width, y + height);
    let r = frame.radius;
    let k = r * KAPPA;
    let color = frame.color;
    content.set_stroke_rgb(color.r, color.g, color.b);
    content.set_line_width(frame.width);
    content.move_to(x + r, y);
    content.line_to(right - r, y);
    content.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    content.line_to(right, top - r);
    content.cubic_to(right, top - r + k, right - r + k, top, right - r, top);
    content.line_to(x + r, top);
    content.cubic_to(x + r - k, top, x, top - r + k, x, top - r);
    content.line_to(x, y + r);
    content.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    content.close_path();
    content.stroke();
}

fn image(content: &mut Content, area: &Area) {
    let zero = f32::default();
    content.save_state();
    content.transform([area.width, zero, zero, area.height, area.x, area.y]);
    content.x_object(IMAGE);
    content.restore_state();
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
            Element::Fill(area, color) => fill(&mut content, area, *color),
            Element::Frame(shape) => frame(&mut content, shape),
            Element::Image(area) => image(&mut content, area),
        }
    }
    content.finish().to_vec()
}

fn embed(pdf: &mut Pdf, id: Ref, logo: &Logo) {
    let mut writer = pdf.image_xobject(id, &logo.rgb);
    writer.width(i32::try_from(logo.width).unwrap_or_default());
    writer.height(i32::try_from(logo.height).unwrap_or_default());
    writer.color_space().device_rgb();
    writer.bits_per_component(BITS);
}

pub fn render(layout: &Layout, theme: &PdfTheme) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let regular = Ref::new(3);
    let bold = Ref::new(4);
    let info = Ref::new(5);
    let picture = Ref::new(6);
    let page_ids: Vec<Ref> = (0..)
        .step_by(2)
        .take(layout.pages.len())
        .map(|offset| Ref::new(FIRST_PAGE + offset))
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
        if layout.logo.is_some() {
            resources.x_objects().pair(IMAGE, picture);
        }
        resources.finish();
        writer.finish();
        pdf.stream(content_id, &page_content(theme, &page.elements));
    }
    if let Some(logo) = &layout.logo {
        embed(&mut pdf, picture, logo);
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
