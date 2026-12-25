//! YAML profile and lossless JSON subset.
use super::decode_json;
use crate::{Document, FormatError, InputFormat};
use serde::{
    Deserialize,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use std::{fmt, sync::Arc};
use tq_core::{Number, NumberError, Object, Value};

/// Decodes a YAML stream one document at a time through `yaml_serde`.
///
/// Mapping keys must deserialize as strings; duplicates and tags are rejected
/// by the custom runtime-value visitor. YAML floats enter the explicit binary64
/// arithmetic side of tq's hybrid number model, and non-finite values fail.
///
/// # Errors
///
/// Returns YAML syntax or tq profile failures.
pub fn decode_yaml(
    bytes: &[u8],
    identity: impl Into<String>,
) -> Result<Vec<Document>, FormatError> {
    let identity = identity.into();
    // JSON is a YAML 1.2 subset. Prefer the exact-literal JSON decoder when
    // the complete source satisfies that subset so yaml_serde cannot round a
    // large decimal through its binary64 visitor before tq sees it.
    if is_json_number(bytes) || serde_json::from_slice::<serde_json::Value>(bytes).is_ok() {
        let mut documents = decode_json(bytes, identity.clone())?;
        for document in &mut documents {
            document.format = InputFormat::Yaml;
        }
        return Ok(documents);
    }
    let mut documents = Vec::new();
    for (index, document) in yaml_serde::Deserializer::from_slice(bytes).enumerate() {
        let value = YamlRuntime::deserialize(document)
            .map_err(|error| FormatError::Parse {
                format: InputFormat::Yaml,
                message: error.to_string(),
            })?
            .0;
        documents.push(Document {
            value,
            identity: identity.clone(),
            format: InputFormat::Yaml,
            index: crate::count_u64(index),
            line_number: crate::count_u64(index.saturating_add(1)),
        });
    }
    Ok(documents)
}

// A number outside tq's numeric envelope still belongs to the JSON subset.
// Forward it to the JSON decoder for its normal limit error.
fn is_json_number(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes.trim_ascii()).is_ok_and(|text| {
        matches!(
            Number::validate_literal(text),
            Ok(())
                | Err(NumberError::CoefficientDigits { .. }
                    | NumberError::Exponent { .. }
                    | NumberError::RenderedBytes { .. })
        )
    })
}
struct YamlRuntime(Value);

impl<'de> Deserialize<'de> for YamlRuntime {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(YamlVisitor)
    }
}

struct YamlVisitor;

impl<'de> Visitor<'de> for YamlVisitor {
    type Value = YamlRuntime;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON-shaped YAML value")
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(YamlRuntime(Value::Null))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(YamlRuntime(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(YamlRuntime(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        number(value.to_string()).map_err(E::custom)
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        number(value.to_string()).map_err(E::custom)
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;
        if value.fract() == 0.0 && value.abs() > MAX_EXACT_INTEGER {
            return Err(E::custom(
                "YAML integer is outside binary64's exact envelope; use a JSON-subset scalar to preserve it",
            ));
        }
        Number::from_f64(value)
            .map(Value::Number)
            .map(YamlRuntime)
            .map_err(E::custom)
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(YamlRuntime(Value::string(value)))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(YamlRuntime(Value::string(value)))
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<YamlRuntime>()? {
            values.push(value.0);
        }
        Ok(YamlRuntime(Value::array(values)))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Object::new();
        while let Some(key) = map.next_key::<yaml_serde::Value>()? {
            let yaml_serde::Value::String(key) = key else {
                return Err(de::Error::custom("YAML mapping keys must be strings"));
            };
            let key: Arc<str> = key.into();
            if values.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate mapping key '{key}'")));
            }
            let value = map.next_value::<YamlRuntime>()?;
            values.insert(key, value.0);
        }
        Ok(YamlRuntime(Value::object(values)))
    }

    fn visit_enum<A>(self, _data: A) -> Result<Self::Value, A::Error>
    where
        A: de::EnumAccess<'de>,
    {
        Err(de::Error::custom("custom YAML tags are unsupported"))
    }
}

fn number<E: fmt::Display>(literal: E) -> Result<YamlRuntime, tq_core::NumberError> {
    Number::parse(&literal.to_string())
        .map(Value::Number)
        .map(YamlRuntime)
}
