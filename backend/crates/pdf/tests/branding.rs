#![cfg(test)]

use kernel::Locale;
use pdf::head::logo_size;
use pdf::layout::{Area, Element, Layout, Run, layout};
use pdf::theme::{BLACK, PdfTheme, Rgb};
use pdf::{Branding, Logo, build, document_pdf};

#[path = "support/design.rs"]
pub mod fixtures;

const TEAL: Rgb = Rgb {
    r: 0.25,
    g: 0.5,
    b: 0.75,
};

fn logo(width: u32, height: u32) -> Logo {
    let size = usize::try_from(width * height * 3).unwrap();
    Logo {
        width,
        height,
        rgb: (0..size)
            .map(|byte| u8::try_from(byte % 251).unwrap())
            .collect(),
    }
}

fn branded(branding: &Branding) -> Layout {
    let model = build(
        &fixtures::invoice(),
        &fixtures::invoice_parties(),
        Locale::Nl,
    )
    .unwrap();
    layout(&model, &PdfTheme::default(), branding)
}

fn bytes(document: &documents::Document, branding: &Branding) -> Vec<u8> {
    let parties = fixtures::invoice_parties();
    let theme = PdfTheme::default();
    document_pdf(document, &parties, Locale::Nl, &theme, branding)
        .unwrap()
        .bytes
}

fn runs(laid: &Layout) -> Vec<&Run> {
    let elements = laid.pages.iter().flat_map(|page| page.elements.iter());
    elements
        .filter_map(|element| match element {
            Element::Run(run) => Some(run),
            _ => None,
        })
        .collect()
}

fn images(laid: &Layout) -> Vec<Area> {
    let elements = laid.pages.iter().flat_map(|page| page.elements.iter());
    elements
        .filter_map(|element| match element {
            Element::Image(area) => Some(*area),
            _ => None,
        })
        .collect()
}

fn named(laid: &Layout, text: &str) -> usize {
    runs(laid)
        .into_iter()
        .filter(|run| run.text == text)
        .count()
}

#[test]
fn r1_e3_the_default_branding_uses_no_colour_and_no_image() {
    let branding = Branding::default();
    assert_eq!((branding.accent, branding.logo.clone()), (None, None));
    let laid = branded(&branding);
    assert_eq!(laid.logo, None);
    assert!(images(&laid).is_empty());
    let bar = &laid.pages[0].elements[0];
    assert!(matches!(bar, Element::Fill(_, color) if *color == BLACK));
    let amounts: Vec<Rgb> = runs(&laid)
        .into_iter()
        .filter(|run| run.size == 12.0)
        .map(|run| run.color)
        .collect();
    assert_eq!(amounts, [BLACK, BLACK, BLACK, BLACK]);
    assert_eq!(named(&laid, "Studio Noorderlicht BV"), 3);
    let raw = String::from_utf8_lossy(&bytes(&fixtures::invoice(), &branding)).to_string();
    assert!(!raw.contains("/Image") && !raw.contains("/XObject") && !raw.contains(" Do"));
}

#[test]
fn r1_the_accent_colours_the_bar_and_the_amounts_due() {
    let branding = Branding {
        accent: Some(TEAL),
        logo: None,
    };
    let laid = branded(&branding);
    let bar = &laid.pages[0].elements[0];
    assert!(matches!(bar, Element::Fill(_, color) if *color == TEAL));
    let coloured: Vec<&str> = runs(&laid)
        .into_iter()
        .filter(|run| run.color == TEAL)
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(coloured, ["€ 3.647,51", "€ 3.163,51"]);
    let labels: Vec<Rgb> = runs(&laid)
        .into_iter()
        .filter(|run| run.text == "Totaal" || run.text == "Te betalen")
        .map(|run| run.color)
        .collect();
    assert_eq!(labels, [BLACK, BLACK]);
    let raw = String::from_utf8_lossy(&bytes(&fixtures::invoice(), &branding)).to_string();
    assert!(
        raw.contains("0.25 0.5 0.75 rg\n0 838.89 595.28 3 re\nf"),
        "{raw}"
    );
}

#[test]
fn e2_logos_scale_into_the_logo_box() {
    assert_eq!(logo_size(&logo(1200, 300), 150.0, 34.0), (136.0, 34.0));
    assert_eq!(logo_size(&logo(300, 300), 150.0, 34.0), (34.0, 34.0));
    assert_eq!(logo_size(&logo(3000, 100), 150.0, 34.0), (150.0, 5.0));
    let branding = Branding {
        accent: None,
        logo: Some(logo(1200, 300)),
    };
    let laid = branded(&branding);
    let placed = Area {
        x: 50.0,
        y: 767.89,
        width: 136.0,
        height: 34.0,
    };
    assert_eq!(images(&laid), [placed]);
    assert_eq!(laid.logo, branding.logo);
    assert_eq!(named(&laid, "Studio Noorderlicht BV"), 2);
    let wordmark = runs(&laid).into_iter().any(|run| run.size == 14.0);
    assert!(!wordmark);
    let square = branded(&Branding {
        accent: None,
        logo: Some(logo(300, 300)),
    });
    let area = images(&square)[0];
    assert_eq!(
        (area.x, area.y, area.width, area.height),
        (50.0, 767.89, 34.0, 34.0)
    );
}

#[test]
fn r2_the_logo_is_embedded_once_as_an_rgb_image() {
    let mut long = fixtures::invoice();
    let lines = long.lines.clone();
    long.lines = (0..40)
        .map(|index| lines[index % lines.len()].clone())
        .collect();
    let small = logo(4, 2);
    let branding = Branding {
        accent: None,
        logo: Some(small.clone()),
    };
    let bytes = bytes(&long, &branding);
    let raw = String::from_utf8_lossy(&bytes).to_string();
    assert_eq!(raw.matches("/Subtype /Image").count(), 1);
    assert_eq!(raw.matches("/Im1 Do").count(), 1);
    assert!(
        raw.contains("q\n68 0 0 34 50 767.89 cm\n/Im1 Do\nQ"),
        "{raw}"
    );
    for needle in [
        "/Width 4",
        "/Height 2",
        "/ColorSpace /DeviceRGB",
        "/BitsPerComponent 8",
    ] {
        assert!(raw.contains(needle), "{needle}");
    }
    let loaded = lopdf::Document::load_mem(&bytes).unwrap();
    assert!(loaded.get_pages().len() > 1);
    let image = loaded
        .objects
        .values()
        .filter_map(|object| object.as_stream().ok())
        .find(|stream| {
            stream
                .dict
                .get(b"Subtype")
                .and_then(|value| value.as_name())
                .ok()
                == Some(b"Image".as_slice())
        })
        .unwrap();
    assert_eq!(image.content, small.rgb);
    let laid = branded(&branding);
    let area = images(&laid)[0];
    assert_eq!((area.width, area.height), (34.0 * 2.0, 34.0));
}

#[test]
fn e1_unusable_logos_fall_back_to_the_wordmark() {
    let mut short = logo(4, 2);
    short.rgb.pop();
    let mut long = logo(4, 2);
    long.rgb.push(0);
    let empty = Logo {
        width: 0,
        height: 2,
        rgb: Vec::new(),
    };
    let flat = Logo {
        width: 3,
        height: 0,
        rgb: Vec::new(),
    };
    assert!(logo(4, 2).usable());
    for broken in [short, long, empty, flat] {
        assert!(!broken.usable(), "{broken:?}");
        let branding = Branding {
            accent: None,
            logo: Some(broken),
        };
        assert_eq!(branding.logo(), None);
        let laid = branded(&branding);
        assert!(images(&laid).is_empty());
        assert_eq!(laid.logo, None);
        assert_eq!(named(&laid, "Studio Noorderlicht BV"), 3);
        let raw = String::from_utf8_lossy(&bytes(&fixtures::invoice(), &branding)).to_string();
        assert!(!raw.contains("/Image"));
    }
}
