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
    let value: GoJson = serde_json::from_slice(bytes)?;
    T::deserialize(value)
}

/// Go json.NewDecoder(r).Decode: the first JSON value of the input; anything
/// after it is ignored.
pub fn decode_first<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = GoJson::deserialize(&mut deserializer)?;
    T::deserialize(value)
}

/// A parsed JSON value that keeps every object entry in document order,
/// repeated keys included, so Go's rules can be applied when reading it.
#[derive(Debug, Clone)]
enum GoJson {
    Null,
    Scalar(Value),
    Array(Vec<GoJson>),
    Object(Vec<(String, GoJson)>),
}

impl GoJson {
    /// The value as serde_json holds it, the last of repeated keys kept.
    fn into_value(self) -> Value {
        match self {
            GoJson::Null => Value::Null,
            GoJson::Scalar(value) => value,
            GoJson::Array(items) => {
                Value::Array(items.into_iter().map(GoJson::into_value).collect())
            }
            GoJson::Object(entries) => Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, value.into_value()))
                    .collect(),
            ),
        }
    }
}

impl<'de> serde::Deserialize<'de> for GoJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<GoJson, D::Error> {
        deserializer.deserialize_any(GoJsonVisitor)
    }
}

struct GoJsonVisitor;

impl<'de> Visitor<'de> for GoJsonVisitor {
    type Value = GoJson;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::Bool(value)))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::from(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::from(value)))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::from(value)))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::String(value.to_owned())))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<GoJson, E> {
        Ok(GoJson::Scalar(Value::String(value)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<GoJson, E> {
        Ok(GoJson::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<GoJson, E> {
        Ok(GoJson::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<GoJson, D::Error> {
        GoJson::deserialize(deserializer)
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<GoJson, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(GoJson::Array(items))
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<GoJson, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = map.next_entry()? {
            entries.push(entry);
        }
        Ok(GoJson::Object(entries))
    }
}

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
/// Nulls are dropped, as Go leaves a field unchanged for null; of repeated
/// entries for a field, the last in the document wins.
fn go_fields(
    object: Vec<(String, GoJson)>,
    fields: &'static [&'static str],
) -> Vec<(String, GoJson)> {
    let mut entries: Vec<(String, GoJson)> = Vec::with_capacity(object.len());
    for (key, value) in object {
        if matches!(value, GoJson::Null) {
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
    entries: std::vec::IntoIter<(String, GoJson)>,
    pending: Option<GoJson>,
}

impl GoMap {
    fn new(entries: Vec<(String, GoJson)>) -> GoMap {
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
            Some(value) => seed.deserialize(value),
            None => Err(de::Error::custom("value requested before its key")),
        }
    }
}

/// The elements of an array, each read with Go's rules.
struct GoSeq(std::vec::IntoIter<GoJson>);

impl<'de> de::SeqAccess<'de> for GoSeq {
    type Error = serde_json::Error;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> serde_json::Result<Option<T::Value>> {
        self.0
            .next()
            .map(|value| seed.deserialize(value))
            .transpose()
    }
}

/// Forwards to serde_json's own reading of a scalar.
macro_rules! forward_to_value {
    ($($method:ident)*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
                self.into_value().$method(visitor)
            }
        )*
    };
}

impl<'de> Deserializer<'de> for GoJson {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        match self {
            GoJson::Object(entries) => visitor.visit_map(GoMap::new(entries)),
            GoJson::Array(items) => visitor.visit_seq(GoSeq(items.into_iter())),
            GoJson::Null => visitor.visit_unit(),
            GoJson::Scalar(scalar) => scalar.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        match self {
            GoJson::Null => visitor.visit_none(),
            value => visitor.visit_some(value),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        match self {
            GoJson::Object(entries) => visitor.visit_map(GoMap::new(go_fields(entries, fields))),
            value => value.into_value().deserialize_struct(name, fields, visitor),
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
        self.into_value().deserialize_enum(name, variants, visitor)
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.into_value().deserialize_unit_struct(name, visitor)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Probe {
        #[serde(rename = "Name", default)]
        name: String,
        #[serde(rename = "Key", default)]
        key: i64,
        #[serde(rename = "Items", default)]
        items: Vec<Probe>,
    }

    fn probe(json: &str) -> Probe {
        from_slice(json.as_bytes()).expect("decodes")
    }

    #[test]
    fn escapes_html_and_line_separators() {
        let out = to_vec("<a&b>\u{2028}\u{2029}").expect("encodes");
        assert_eq!(out, br#""\u003ca\u0026b\u003e\u2028\u2029""#);
    }

    #[test]
    fn writes_floats_like_go() {
        let cases = [
            (8501.0, "8501"),
            (0.5, "0.5"),
            (0.0, "0"),
            (1e-7, "1e-7"),
            (1e21, "1e+21"),
            (-2.5e22, "-2.5e+22"),
            (1e20, "100000000000000000000"),
        ];
        for (value, want) in cases {
            assert_eq!(GoFloat::from(value).text(), want, "{value}");
        }
    }

    #[test]
    fn encode_line_ends_in_newline() {
        assert_eq!(encode_line(&1).expect("encodes"), b"1\n");
    }

    #[test]
    fn matches_keys_case_insensitively() {
        assert_eq!(
            probe(r#"{"name":"a","KEY":3}"#),
            Probe {
                name: "a".into(),
                key: 3,
                items: vec![]
            }
        );
    }

    #[test]
    fn folds_long_s_and_kelvin() {
        assert_eq!(probe("{\"\u{212A}ey\":7}").key, 7);
        assert_eq!(probe("{\"Name\":\"x\",\"\u{17F}\":1}").name, "x");
        let items = probe("{\"Item\u{17F}\":[{\"name\":\"n\"}]}").items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "n");
    }

    #[test]
    fn last_repeated_key_wins() {
        assert_eq!(probe(r#"{"Name":"a","name":"b","NAME":"c"}"#).name, "c");
        assert_eq!(probe(r#"{"name":"b","Name":"a"}"#).name, "a");
    }

    #[test]
    fn null_leaves_field_unset() {
        assert_eq!(
            probe(r#"{"Name":"a","name":null,"Key":null}"#),
            Probe {
                name: "a".into(),
                key: 0,
                items: vec![]
            }
        );
    }

    #[test]
    fn unknown_keys_are_ignored() {
        assert_eq!(probe(r#"{"Other":1,"Key":2}"#).key, 2);
    }

    #[test]
    fn nested_values_follow_go_rules() {
        let decoded = probe(r#"{"items":[{"NAME":"x"},{"key":1,"Key":2}]}"#);
        assert_eq!(decoded.items[0].name, "x");
        assert_eq!(decoded.items[1].key, 2);
    }

    #[test]
    fn decode_first_ignores_trailing_data() {
        let decoded: Probe = decode_first(br#"{"Name":"a"} trailing"#).expect("decodes");
        assert_eq!(decoded.name, "a");
        assert!(from_slice::<Probe>(br#"{"Name":"a"} trailing"#).is_err());
    }

    #[test]
    fn repeated_keys_in_maps_keep_document_order() {
        let decoded: std::collections::HashMap<String, i64> =
            from_slice(br#"{"b":1,"a":2,"b":3}"#).expect("decodes");
        assert_eq!(decoded["b"], 3);
        assert_eq!(decoded["a"], 2);
    }

    #[test]
    fn options_read_null_as_none() {
        let decoded: Option<i64> = from_slice(b"null").expect("decodes");
        assert_eq!(decoded, None);
        let decoded: Option<i64> = from_slice(b"4").expect("decodes");
        assert_eq!(decoded, Some(4));
    }
}
