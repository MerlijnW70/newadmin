use std::time::Duration;

use sqlx::types::Uuid;

const BASE_MILLIS: u64 = 1000;
const CAP_MILLIS: u64 = 3_600_000;
pub const BASE: Duration = Duration::from_millis(BASE_MILLIS);
pub const CAP: Duration = Duration::from_millis(CAP_MILLIS);
pub const JITTER_DIVISOR: u64 = 4;
const MAX_EXPONENT: u32 = 31;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;
const KEY_SEPARATOR: u8 = 0xff;

pub fn key_hash(event_id: Uuid, handler: &str) -> u64 {
    event_id
        .as_bytes()
        .iter()
        .chain(std::iter::once(&KEY_SEPARATOR))
        .chain(handler.as_bytes())
        .fold(FNV_OFFSET, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
        })
}

fn ceiling_millis(attempts: u32) -> u64 {
    let exponent = attempts.saturating_sub(1).min(MAX_EXPONENT);
    (BASE_MILLIS << exponent).min(CAP_MILLIS)
}

pub fn ceiling(attempts: u32) -> Duration {
    Duration::from_millis(ceiling_millis(attempts))
}

pub fn backoff(attempts: u32, event_id: Uuid, handler: &str) -> Duration {
    let ceiling = ceiling_millis(attempts);
    let jitter = key_hash(event_id, handler) % (ceiling / JITTER_DIVISOR + 1);
    Duration::from_millis(ceiling - jitter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r5_backoff_grows_exponentially_up_to_the_cap() {
        let ceilings: Vec<u64> = (0..=14).map(|n| ceiling(n).as_secs()).collect();
        let expected = [
            1, 1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 3600, 3600,
        ];
        assert_eq!(ceilings, expected);
        assert_eq!(ceiling(u32::MAX), CAP);
        let id = Uuid::from_u128(42);
        for attempts in [1, 2, 5, 13, 40, u32::MAX] {
            let delay = backoff(attempts, id, "mail");
            let top = ceiling(attempts);
            assert!(delay <= top && delay >= top * 3 / 4, "{attempts} {delay:?}");
            assert_eq!(delay, backoff(attempts, id, "mail"));
        }
    }

    #[test]
    fn r5_backoff_jitter_is_derived_from_the_delivery_key() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(key_hash(a, "mail"), 0xe516_c95b_4906_c9d0);
        assert_ne!(key_hash(a, "mail"), key_hash(b, "mail"));
        assert_ne!(key_hash(a, "mail"), key_hash(a, "sms"));
        let millis = |attempts, id, handler| backoff(attempts, id, handler).as_millis();
        assert_eq!(millis(1, a, "mail"), 804);
        assert_eq!(millis(13, a, "mail"), 2_975_571);
    }
}
