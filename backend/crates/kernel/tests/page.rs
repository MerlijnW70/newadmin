#![cfg(test)]

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kernel::AppError;
use kernel::codes::INVALID_CURSOR;
use kernel::page::{
    Limit, Offset, Page, PageSize, decode_cursor, decode_id_cursor, encode_cursor, invalid_cursor,
};
use uuid::Uuid;

#[test]
fn e2_limits_default_and_clamp_to_one_through_the_maximum() {
    let cases = [
        (None, 50),
        (Some(i64::MIN), 1),
        (Some(-5), 1),
        (Some(0), 1),
        (Some(1), 1),
        (Some(2), 2),
        (Some(199), 199),
        (Some(200), 200),
        (Some(201), 200),
        (Some(10_000), 200),
        (Some(i64::MAX), 200),
    ];
    for (requested, clamped) in cases {
        assert_eq!(
            Limit::new(requested, 50, 200).get(),
            clamped,
            "{requested:?}"
        );
    }
    assert_eq!(Limit::new(None, 50, 100).get(), 50);
    assert_eq!(Limit::new(Some(101), 50, 100).get(), 100);
    assert_eq!(Limit::new(None, 500, 100).get(), 100);
    assert_eq!(Limit::new(Some(9), 0, 0).get(), 1);
    assert_eq!(Limit::new(Some(-9), 0, -3).get(), 1);
}

#[test]
fn e2_limits_give_rows_and_an_overfetch_without_overflow() {
    let limit = Limit::new(Some(7), 50, 200);
    assert_eq!(limit.rows(), 7usize);
    assert_eq!(limit.overfetch(), 8);
    let huge = Limit::new(Some(i64::MAX), 50, i64::MAX);
    assert_eq!(huge.get(), i64::MAX);
    assert_eq!(huge.overfetch(), i64::MAX);
    assert_eq!(huge.rows(), usize::try_from(i64::MAX).unwrap());
}

#[test]
fn e2_page_sizes_carry_their_default_and_maximum() {
    const SIZE: PageSize = PageSize::new(50, 100);
    assert_eq!((SIZE.default, SIZE.max), (50, 100));
    assert_eq!(SIZE.limit(None), Limit::new(None, 50, 100));
    assert_eq!(SIZE.limit(None).get(), 50);
    assert_eq!(SIZE.limit(Some(101)).get(), 100);
    assert_eq!(SIZE.limit(Some(0)).get(), 1);
    assert_eq!(SIZE.limit(Some(i64::MAX)).get(), 100);
}

#[test]
fn e2_offsets_never_go_below_zero() {
    let cases = [
        (None, 0),
        (Some(i64::MIN), 0),
        (Some(-5), 0),
        (Some(0), 0),
        (Some(1), 1),
        (Some(30), 30),
    ];
    for (requested, rows) in cases {
        assert_eq!(Offset::new(requested).rows(), rows, "{requested:?}");
    }
    let max = usize::try_from(i64::MAX).unwrap();
    assert_eq!(Offset::new(Some(i64::MAX)).rows(), max);
}

#[test]
fn e3_cursors_round_trip() {
    let id = Uuid::from_u128(42);
    for key in ["", "acme bv", "ébène"] {
        let cursor = encode_cursor(id, key);
        assert!(!cursor.contains(['+', '/', '=']), "{cursor}");
        assert_eq!(decode_cursor(&cursor), Ok((id, key.to_string())));
    }
    let mut bytes = id.as_bytes().to_vec();
    assert_eq!(encode_cursor(id, ""), URL_SAFE_NO_PAD.encode(&bytes));
    bytes.extend_from_slice(b"bob");
    assert_eq!(encode_cursor(id, "bob"), URL_SAFE_NO_PAD.encode(&bytes));
    assert_eq!(decode_id_cursor(&encode_cursor(id, "")), Ok(id));
}

#[test]
fn e3_malformed_cursors_give_the_invalid_cursor_error() {
    let id = Uuid::from_u128(42);
    let mut bad_utf8 = id.as_bytes().to_vec();
    bad_utf8.push(0xff);
    let short = URL_SAFE_NO_PAD.encode([1u8; 15]);
    let bad_utf8 = URL_SAFE_NO_PAD.encode(bad_utf8);
    for garbage in ["not a cursor", "!!", "", "%%", &short, &bad_utf8] {
        assert_eq!(decode_cursor(garbage), Err(invalid_cursor()), "{garbage}");
        assert_eq!(
            decode_id_cursor(garbage),
            Err(invalid_cursor()),
            "{garbage}"
        );
    }
    let keyed = encode_cursor(id, "acme");
    assert_eq!(decode_id_cursor(&keyed), Err(invalid_cursor()));
    let long = URL_SAFE_NO_PAD.encode([1u8; 17]);
    assert_eq!(decode_id_cursor(&long), Err(invalid_cursor()));
    assert_eq!(
        invalid_cursor(),
        AppError::BadRequest {
            code: INVALID_CURSOR,
            message: "The cursor is not valid".into(),
        }
    );
    assert_eq!(invalid_cursor().code(), "invalid_cursor");
    assert_eq!(invalid_cursor().status_code(), 400);
}

#[test]
fn e3_overfetched_rows_are_cut_to_the_limit_with_a_next_cursor() {
    let key = |row: &u128| encode_cursor(Uuid::from_u128(*row), "");
    let rows: Vec<u128> = vec![1, 2, 3];
    let full = Page::from_overfetch(rows.clone(), Limit::new(Some(2), 50, 100), key);
    assert_eq!(full.items, [1, 2]);
    assert_eq!(
        full.next_cursor,
        Some(encode_cursor(Uuid::from_u128(2), ""))
    );
    let exact = Page::from_overfetch(rows.clone(), Limit::new(Some(3), 50, 100), key);
    assert_eq!(
        exact,
        Page {
            items: vec![1, 2, 3],
            next_cursor: None,
        }
    );
    let short = Page::from_overfetch(rows, Limit::new(Some(4), 50, 100), key);
    assert_eq!(short.items, [1, 2, 3]);
    assert_eq!(short.next_cursor, None);
    let empty = Page::from_overfetch(Vec::new(), Limit::new(Some(1), 50, 100), key);
    assert_eq!(empty.items, Vec::<u128>::new());
    assert_eq!(empty.next_cursor, None);
}
