//! JSON as Go's encoding/json writes and reads it. Written: serde_json's
//! output with HTML characters, U+2028 and U+2029 escaped inside strings,
//! and floats in Go's shortest form. Read: object keys matched to struct
//! fields exactly or else case-insensitively, the last of repeated keys
//! winning, and a null leaving its field unset.

use std::io;

use serde::de::{self, DeserializeOwned, IntoDeserializer, Visitor};
use serde::{Deserialize as _, Deserializer, Serialize};
use serde_json::Value;

/// Go's json.Marshal formatting on top of serde_json's: `<`, `>` and `&` are
/// written as `\u003c`, `\u003e` and `\u0026`, U+2028 and U+2029 as `\u2028` and
/// `\u2029`, and floats as Go's floatEncoder writes them (`8501`, not
/// `8501.0`; exponent form below 1e-6 and from 1e21).
#[derive(Debug, Clone, Copy, Default)]
pub struct GoJsonFormatter;

impl serde_json::ser::Formatter for GoJsonFormatter {
    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        let mut start = 0;
        for (index, rune) in fragment.char_indices() {
            let escaped = match rune {
                '<' => "\\u003c",
                '>' => "\\u003e",
                '&' => "\\u0026",
                '\u{2028}' => "\\u2028",
                '\u{2029}' => "\\u2029",
                _ => continue,
            };
            writer.write_all(&fragment.as_bytes()[start..index])?;
            writer.write_all(escaped.as_bytes())?;
            start = index + rune.len_utf8();
        }
        writer.write_all(&fragment.as_bytes()[start..])
    }

    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(GoFloat::from(value).text().as_bytes())
    }

    fn write_f32<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        writer.write_all(GoFloat::from(f64::from(value)).text().as_bytes())
    }
}

/// A float as Go's encoding/json floatEncoder writes a float64.
#[derive(Debug, Clone, Copy)]
struct GoFloat(f64);

impl From<f64> for GoFloat {
    fn from(value: f64) -> GoFloat {
        GoFloat(value)
    }
}

impl GoFloat {
    /// strconv.AppendFloat(f, 'f', -1) for 1e-6 <= |f| < 1e21 (and 0), else
    /// 'e' with a signed exponent of at least one digit ("1e-7", "1e+21").
    fn text(self) -> String {
        let abs = self.0.abs();
        if abs == 0.0 || (1e-6..1e21).contains(&abs) {
            return format!("{}", self.0);
        }
        let exponent_form = format!("{:e}", self.0);
        match exponent_form.split_once('e') {
            Some((mantissa, exponent)) if !exponent.starts_with('-') => {
                format!("{mantissa}e+{exponent}")
            }
            _ => exponent_form,
        }
    }
}

/// Go json.Marshal.
pub fn to_vec<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, GoJsonFormatter);
    value.serialize(&mut serializer)?;
    Ok(out)
}

/// Go json.NewEncoder(w).Encode: json.Marshal plus a newline.
pub fn encode_line<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<u8>> {
    let mut out = to_vec(value)?;
    out.push(b'\n');
    Ok(out)
}

/// Go json.Unmarshal: the whole input is one JSON value.
pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let value: Value = serde_json::from_slice(bytes)?;
    T::deserialize(GoValue(value))
}

/// Go json.NewDecoder(r).Decode: the first JSON value of the input; anything
/// after it is ignored.
pub fn decode_first<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = Value::deserialize(&mut deserializer)?;
    T::deserialize(GoValue(value))
}

/// A parsed JSON value read with Go's rules for struct fields.
struct GoValue(Value);

/// Go's foldName: keys and field names compared under simple case folding.
fn fold(c: char) -> char {
    match c {
        '\u{17F}' => 's',
        '\u{212A}' => 'k',
        c => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(single), None) => single,
                _ => c,
            }
        }
    }
}

/// The object's entries keyed by the struct field each one decodes into: the
/// field of the same name, else the first whose name folds to the key's.
/// Nulls are dropped, as Go leaves a field unchanged for null.
fn go_fields(
    map: serde_json::Map<String, Value>,
    fields: &'static [&'static str],
) -> Vec<(String, Value)> {
    let mut entries: Vec<(String, Value)> = Vec::with_capacity(map.len());
    for (key, value) in map {
        if value.is_null() {
            continue;
        }
        let field = if fields.contains(&key.as_str()) {
            key
        } else {
            fields
                .iter()
                .find(|field| field.chars().map(fold).eq(key.chars().map(fold)))
                .map_or(key, |field| (*field).to_owned())
        };
        match entries.iter_mut().find(|(name, _)| *name == field) {
            Some(entry) => entry.1 = value,
            None => entries.push((field, value)),
        }
    }
    entries
}

/// The entries of an object, each value read with Go's rules.
struct GoMap {
    entries: std::vec::IntoIter<(String, Value)>,
    pending: Option<Value>,
}

impl GoMap {
    fn new(entries: Vec<(String, Value)>) -> GoMap {
        GoMap {
            entries: entries.into_iter(),
            pending: None,
        }
    }
}

impl<'de> de::MapAccess<'de> for GoMap {
    type Error = serde_json::Error;

    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> serde_json::Result<Option<K::Value>> {
        match self.entries.next() {
            Some((key, value)) => {
                self.pending = Some(value);
                seed.deserialize(key.into_deserializer()).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> serde_json::Result<V::Value> {
        match self.pending.take() {
            Some(value) => seed.deserialize(GoValue(value)),
            None => Err(de::Error::custom("value requested before its key")),
        }
    }
}

/// The elements of an array, each read with Go's rules.
struct GoSeq(std::vec::IntoIter<Value>);

impl<'de> de::SeqAccess<'de> for GoSeq {
    type Error = serde_json::Error;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> serde_json::Result<Option<T::Value>> {
        self.0
            .next()
            .map(|value| seed.deserialize(GoValue(value)))
            .transpose()
    }
}

/// Forwards to serde_json's own reading of a scalar.
macro_rules! forward_to_value {
    ($($method:ident)*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
                self.0.$method(visitor)
            }
        )*
    };
}

impl<'de> Deserializer<'de> for GoValue {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        match self.0 {
            Value::Object(map) => visitor.visit_map(GoMap::new(map.into_iter().collect())),
            Value::Array(items) => visitor.visit_seq(GoSeq(items.into_iter())),
            scalar => scalar.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        match self.0 {
            Value::Null => visitor.visit_none(),
            value => visitor.visit_some(GoValue(value)),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        match self.0 {
            Value::Object(map) => visitor.visit_map(GoMap::new(go_fields(map, fields))),
            value => value.deserialize_struct(name, fields, visitor),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.0.deserialize_enum(name, variants, visitor)
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.0.deserialize_unit_struct(name, visitor)
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.deserialize_any(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.deserialize_any(visitor)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        self.deserialize_any(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        self.deserialize_any(visitor)
    }

    forward_to_value! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_i128 deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64
        deserialize_u128 deserialize_f32 deserialize_f64 deserialize_char deserialize_str
        deserialize_string deserialize_bytes deserialize_byte_buf deserialize_unit
        deserialize_identifier deserialize_ignored_any
    }
}
