//! Count-prefixed varint delta lists (Go toSizedDeltas / fromSizedDeltas /
//! marshalDocSections).

use crate::doc_section::{ByteSection, RuneSection};

/// binary.MaxVarintLen64.
const MAX_VARINT_LEN: usize = 10;

/// An encoded list: the number of values as a uvarint, then the delta of
/// each value from the previous one as a uvarint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SizedDeltas(Vec<u8>);

/// A varint that is truncated or does not fit in 64 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("truncated or overflowing varint")]
pub struct CorruptVarint;

impl SizedDeltas {
    /// Decodes the values. The count prefix is not checked against them.
    pub(crate) fn decode(encoded: &[u8]) -> Result<Vec<u32>, CorruptVarint> {
        let (count, read) = SizedDeltas::uvarint(encoded);
        if read < 0 {
            return Err(CorruptVarint);
        }
        let mut data = &encoded[read.unsigned_abs()..];
        let mut values = Vec::with_capacity(usize::try_from(count).unwrap_or(0).min(encoded.len()));
        let mut last: u32 = 0;
        while !data.is_empty() {
            let (delta, read) = SizedDeltas::uvarint(data);
            if read <= 0 {
                return Err(CorruptVarint);
            }
            last = last.wrapping_add(delta as u32);
            data = &data[read.unsigned_abs()..];
            values.push(last);
        }
        Ok(values)
    }

    /// Go fromSizedDeltas16: decode with 16-bit wrapping sums.
    pub(crate) fn decode_u16(encoded: &[u8]) -> Result<Vec<u16>, CorruptVarint> {
        let (_, read) = SizedDeltas::uvarint(encoded);
        if read < 0 {
            return Err(CorruptVarint);
        }
        let mut data = &encoded[read.unsigned_abs()..];
        let mut values = Vec::new();
        let mut last: u16 = 0;
        while !data.is_empty() {
            let (delta, read) = SizedDeltas::uvarint(data);
            if read <= 0 {
                return Err(CorruptVarint);
            }
            last = last.wrapping_add(delta as u16);
            data = &data[read.unsigned_abs()..];
            values.push(last);
        }
        Ok(values)
    }

    /// The count prefix alone, or 0 when it cannot be decoded.
    pub(crate) fn count(encoded: &[u8]) -> u64 {
        SizedDeltas::uvarint(encoded).0
    }

    /// Go binary.Uvarint: the value and the bytes read; 0 bytes when the
    /// input is truncated, a negative count on overflow.
    fn uvarint(buf: &[u8]) -> (u64, isize) {
        let mut value: u64 = 0;
        let mut shift = 0;
        for (index, &byte) in buf.iter().enumerate() {
            if index == MAX_VARINT_LEN {
                return (0, -(index as isize + 1));
            }
            if byte < 0x80 {
                if index == MAX_VARINT_LEN - 1 && byte > 1 {
                    return (0, -(index as isize + 1));
                }
                return (value | u64::from(byte) << shift, index as isize + 1);
            }
            value |= u64::from(byte & 0x7f) << shift;
            shift += 7;
        }
        (0, 0)
    }

    fn put_uvarint(out: &mut Vec<u8>, value: u64) {
        let mut value = value;
        while value >= 0x80 {
            out.push(value as u8 | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }
}

impl From<&[u32]> for SizedDeltas {
    fn from(values: &[u32]) -> SizedDeltas {
        let mut encoded = Vec::with_capacity(values.len() * 2);
        SizedDeltas::put_uvarint(&mut encoded, values.len() as u64);
        let mut last: u32 = 0;
        for &value in values {
            SizedDeltas::put_uvarint(&mut encoded, u64::from(value.wrapping_sub(last)));
            last = value;
        }
        SizedDeltas(encoded)
    }
}

impl From<&[ByteSection]> for SizedDeltas {
    fn from(sections: &[ByteSection]) -> SizedDeltas {
        let values: Vec<u32> = sections
            .iter()
            .flat_map(|section| [section.start.0, section.end.0])
            .collect();
        SizedDeltas::from(values.as_slice())
    }
}

impl From<&[RuneSection]> for SizedDeltas {
    fn from(sections: &[RuneSection]) -> SizedDeltas {
        let values: Vec<u32> = sections
            .iter()
            .flat_map(|section| [section.start.0, section.end.0])
            .collect();
        SizedDeltas::from(values.as_slice())
    }
}

impl AsRef<[u8]> for SizedDeltas {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_u32() {
        let values = [0, 5, 5, 300, 70_000, u32::MAX];
        let encoded = SizedDeltas::from(&values[..]);
        assert_eq!(SizedDeltas::count(&encoded.0), 6);
        assert_eq!(SizedDeltas::decode(&encoded.0).expect("decodes"), values);
    }

    #[test]
    fn decodes_u16_with_wrapping_sums() {
        // count 3, deltas 1, 0, 65535 (wraps 1 + 65535 to 0).
        let encoded = [3, 1, 0, 0xff, 0xff, 0x03];
        assert_eq!(
            SizedDeltas::decode_u16(&encoded).expect("decodes"),
            [1, 1, 0]
        );
    }

    #[test]
    fn empty_list() {
        let encoded = SizedDeltas::from(&[0_u32; 0][..]);
        assert_eq!(encoded.0, [0]);
        assert!(SizedDeltas::decode(&encoded.0).expect("decodes").is_empty());
        assert!(
            SizedDeltas::decode_u16(&encoded.0)
                .expect("decodes")
                .is_empty()
        );
    }

    #[test]
    fn rejects_truncated_varints() {
        assert_eq!(SizedDeltas::decode(&[2, 0x80]), Err(CorruptVarint));
        assert_eq!(SizedDeltas::decode_u16(&[2, 0x80]), Err(CorruptVarint));
    }

    #[test]
    fn uvarint_matches_go() {
        assert_eq!(SizedDeltas::uvarint(&[]), (0, 0));
        assert_eq!(SizedDeltas::uvarint(&[0xac, 0x02]), (300, 2));
        let max = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert_eq!(SizedDeltas::uvarint(&max), (u64::MAX, 10));
        let overflow = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        assert_eq!(SizedDeltas::uvarint(&overflow), (0, -10));
        assert_eq!(SizedDeltas::uvarint(&[0x80; 11]), (0, -11));
    }
}
