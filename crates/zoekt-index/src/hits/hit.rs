//! A position in a corpus's rune stream, with Go's math.MaxUint32 "no more
//! hits" sentinel as its own variant.

use crate::corpus::RuneOffset;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Hit {
    At(RuneOffset),
    End,
}

/// u32::MAX is Go's sentinel, so Go's wrapping uint32 arithmetic maps onto
/// Hit unchanged.
impl From<u32> for Hit {
    fn from(offset: u32) -> Hit {
        if offset == u32::MAX {
            Hit::End
        } else {
            Hit::At(RuneOffset(offset))
        }
    }
}

impl From<Hit> for u32 {
    fn from(hit: Hit) -> u32 {
        match hit {
            Hit::At(offset) => offset.0,
            Hit::End => u32::MAX,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u32_max_is_the_end_sentinel() {
        assert_eq!(Hit::from(u32::MAX), Hit::End);
        assert_eq!(u32::from(Hit::End), u32::MAX);
    }

    #[test]
    fn other_offsets_round_trip() {
        assert_eq!(Hit::from(0), Hit::At(RuneOffset(0)));
        assert_eq!(Hit::from(u32::MAX - 1), Hit::At(RuneOffset(u32::MAX - 1)));
        assert_eq!(u32::from(Hit::At(RuneOffset(42))), 42);
    }

    #[test]
    fn end_orders_after_every_offset() {
        assert!(Hit::At(RuneOffset(u32::MAX - 1)) < Hit::End);
        assert!(Hit::At(RuneOffset(1)) < Hit::At(RuneOffset(2)));
    }
}
