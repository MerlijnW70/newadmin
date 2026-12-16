#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseFont {
    Helvetica,
    HelveticaBold,
}

impl BaseFont {
    pub fn name(self) -> &'static str {
        match self {
            BaseFont::Helvetica => "Helvetica",
            BaseFont::HelveticaBold => "Helvetica-Bold",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fonts {
    pub regular: BaseFont,
    pub bold: BaseFont,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub title: f32,
    pub mark: f32,
    pub wordmark: f32,
    pub sender: f32,
    pub return_line: f32,
    pub meta: f32,
    pub body: f32,
    pub subject: f32,
    pub table: f32,
    pub detail: f32,
    pub caption: f32,
    pub total: f32,
    pub running: f32,
    pub footer: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub text: Rgb,
    pub accent: Rgb,
    pub line: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Columns {
    pub position: f32,
    pub quantity: f32,
    pub price: f32,
    pub vat: f32,
    pub amount: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strokes {
    pub thin: f32,
    pub heavy: f32,
    pub frame: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Header {
    pub bar: f32,
    pub logo_width: f32,
    pub logo_height: f32,
    pub wordmark_width: f32,
    pub address_top: f32,
    pub return_gap: f32,
    pub window_gap: f32,
    pub left_column: f32,
    pub column_gap: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    pub leading: f32,
    pub block: f32,
    pub gap: f32,
    pub row: f32,
    pub pad: f32,
    pub section: f32,
    pub totals_width: f32,
    pub terms_width: f32,
    pub label_width: f32,
    pub box_pad: f32,
    pub radius: f32,
    pub sign_height: f32,
    pub footer_gap: f32,
    pub split: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfTheme {
    pub page: PageSize,
    pub margins: Margins,
    pub fonts: Fonts,
    pub sizes: Sizes,
    pub colors: Colors,
    pub columns: Columns,
    pub strokes: Strokes,
    pub header: Header,
    pub spacing: Spacing,
    pub separator: String,
}

pub const A4: PageSize = PageSize {
    width: 595.28,
    height: 841.89,
};

pub const BLACK: Rgb = Rgb {
    r: 0.0,
    g: 0.0,
    b: 0.0,
};

pub const GREY: Rgb = Rgb {
    r: 0.45,
    g: 0.45,
    b: 0.45,
};

pub const LIGHT_GREY: Rgb = Rgb {
    r: 0.88,
    g: 0.88,
    b: 0.88,
};

pub const KAPPA: f32 = 0.5523;

impl Default for PdfTheme {
    fn default() -> PdfTheme {
        PdfTheme {
            page: A4,
            margins: Margins {
                top: 40.0,
                right: 50.0,
                bottom: 28.0,
                left: 50.0,
            },
            fonts: Fonts {
                regular: BaseFont::Helvetica,
                bold: BaseFont::HelveticaBold,
            },
            sizes: Sizes {
                title: 22.0,
                mark: 14.0,
                wordmark: 14.0,
                sender: 8.0,
                return_line: 6.5,
                meta: 8.5,
                body: 9.5,
                subject: 10.5,
                table: 9.0,
                detail: 8.0,
                caption: 7.5,
                total: 12.0,
                running: 8.0,
                footer: 7.0,
            },
            colors: Colors {
                text: BLACK,
                accent: GREY,
                line: LIGHT_GREY,
            },
            columns: Columns {
                position: 18.0,
                quantity: 62.0,
                price: 62.0,
                vat: 36.0,
                amount: 70.0,
            },
            strokes: Strokes {
                thin: 0.5,
                heavy: 1.2,
                frame: 0.8,
            },
            header: Header {
                bar: 3.0,
                logo_width: 150.0,
                logo_height: 34.0,
                wordmark_width: 240.0,
                address_top: 116.0,
                return_gap: 2.0,
                window_gap: 6.0,
                left_column: 255.0,
                column_gap: 34.0,
            },
            spacing: Spacing {
                leading: 1.35,
                block: 16.0,
                gap: 8.0,
                row: 3.0,
                pad: 5.0,
                section: 10.0,
                totals_width: 220.0,
                terms_width: 230.0,
                label_width: 70.0,
                box_pad: 10.0,
                radius: 6.0,
                sign_height: 24.0,
                footer_gap: 6.0,
                split: 0.5,
            },
            separator: " · ".to_string(),
        }
    }
}
