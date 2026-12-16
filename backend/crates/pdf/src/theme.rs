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
pub struct Column {
    pub width: f32,
    pub align: Align,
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
    pub body: f32,
    pub subject: f32,
    pub table: f32,
    pub footer: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub text: Rgb,
    pub accent: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    pub leading: f32,
    pub block: f32,
    pub cell: f32,
    pub row: f32,
    pub top_split: f32,
    pub totals_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Seller,
    Buyer,
    Title,
    Meta,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfTheme {
    pub page: PageSize,
    pub margins: Margins,
    pub fonts: Fonts,
    pub sizes: Sizes,
    pub colors: Colors,
    pub columns: [Column; 6],
    pub rule: f32,
    pub spacing: Spacing,
    pub top_left: Vec<Block>,
    pub top_right: Vec<Block>,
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

impl Default for PdfTheme {
    fn default() -> PdfTheme {
        PdfTheme {
            page: A4,
            margins: Margins {
                top: 56.0,
                right: 50.0,
                bottom: 40.0,
                left: 50.0,
            },
            fonts: Fonts {
                regular: BaseFont::Helvetica,
                bold: BaseFont::HelveticaBold,
            },
            sizes: Sizes {
                title: 20.0,
                mark: 14.0,
                body: 9.5,
                subject: 10.5,
                table: 9.0,
                footer: 7.5,
            },
            colors: Colors {
                text: BLACK,
                accent: GREY,
            },
            columns: [
                Column {
                    width: 0.40,
                    align: Align::Left,
                },
                Column {
                    width: 0.09,
                    align: Align::Right,
                },
                Column {
                    width: 0.11,
                    align: Align::Left,
                },
                Column {
                    width: 0.14,
                    align: Align::Right,
                },
                Column {
                    width: 0.09,
                    align: Align::Right,
                },
                Column {
                    width: 0.17,
                    align: Align::Right,
                },
            ],
            rule: 0.6,
            spacing: Spacing {
                leading: 1.35,
                block: 18.0,
                cell: 3.0,
                row: 4.0,
                top_split: 0.5,
                totals_width: 0.5,
            },
            top_left: vec![Block::Seller, Block::Buyer],
            top_right: vec![Block::Title, Block::Meta],
            separator: " · ".to_string(),
        }
    }
}
