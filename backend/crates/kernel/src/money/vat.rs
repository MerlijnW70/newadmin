use std::cmp::Ordering;

use super::MoneyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VatCategory {
    Standard,
    Zero,
    Exempt,
    ReverseCharge,
    IntraCommunity,
    Export,
    OutsideScope,
}

impl VatCategory {
    pub fn code(self) -> &'static str {
        match self {
            VatCategory::Standard => "S",
            VatCategory::Zero => "Z",
            VatCategory::Exempt => "E",
            VatCategory::ReverseCharge => "AE",
            VatCategory::IntraCommunity => "K",
            VatCategory::Export => "G",
            VatCategory::OutsideScope => "O",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VatRate {
    category: VatCategory,
    basis_points: u32,
}

impl VatRate {
    pub fn new(category: VatCategory, basis_points: u32) -> Result<Self, MoneyError> {
        let valid = match category {
            VatCategory::Standard => (1..=10_000).contains(&basis_points),
            VatCategory::Zero
            | VatCategory::Exempt
            | VatCategory::ReverseCharge
            | VatCategory::IntraCommunity
            | VatCategory::Export
            | VatCategory::OutsideScope => basis_points == 0,
        };
        if valid {
            Ok(Self {
                category,
                basis_points,
            })
        } else {
            Err(MoneyError::InvalidRate)
        }
    }

    pub fn nl_standard() -> Self {
        Self {
            category: VatCategory::Standard,
            basis_points: 2_100,
        }
    }

    pub fn nl_reduced() -> Self {
        Self {
            category: VatCategory::Standard,
            basis_points: 900,
        }
    }

    pub fn zero() -> Self {
        Self {
            category: VatCategory::Zero,
            basis_points: 0,
        }
    }

    pub fn category(self) -> VatCategory {
        self.category
    }

    pub fn basis_points(self) -> u32 {
        self.basis_points
    }
}

impl Ord for VatRate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.category
            .code()
            .cmp(other.category.code())
            .then_with(|| other.basis_points.cmp(&self.basis_points))
    }
}

impl PartialOrd for VatRate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
