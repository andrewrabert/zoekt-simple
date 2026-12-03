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
