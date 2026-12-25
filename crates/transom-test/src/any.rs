//! Random values of everything that can be read from a message.

use std::fmt::{self, Display};

use arbitrary::Unstructured;
use serde::{
    Deserializer,
    de::{
        DeserializeOwned, DeserializeSeed, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
        VariantAccess, Visitor, value::StrDeserializer,
    },
    forward_to_deserialize_any,
};

/// Whole numbers next to the ends of the usual ranges.
const NUMBERS: [i64; 19] = [
    i32::MIN as i64,
    -65_536,
    -65_535,
    -101,
    -100,
    -1,
    0,
    1,
    2,
    3,
    10,
    100,
    101,
    9_999,
    10_000,
    65_535,
    65_536,
    u32::MAX as i64,
    i32::MAX as i64,
];

const FRACTIONS: [f64; 12] = [
    -10.5, -10.0, -0.1, 0.0, 0.01, 0.1, 0.5, 1.0, 1.25, 10.0, 60.0, 1e300,
];

const TEXTS: [&str; 7] = ["", "a", "mail", "us", "HEADLESS-1", "DP-1", "\"\\\u{7f} ü"];

/// The random bytes did not lead to a value, because the type wants something
/// that is not known here.
#[derive(Debug)]
struct Unknown(String);

impl Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unknown {}

impl serde::de::Error for Unknown {
    fn custom<T: Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

/// A random value of a type that messages contain. Every variant and every
/// field can appear, also those that are added later.
///
/// # Errors
///
/// Fails when the random bytes are used up.
///
/// # Panics
///
/// Panics when the type contains something that no message does.
pub fn any<T: DeserializeOwned>(random: &mut Unstructured<'_>) -> arbitrary::Result<T> {
    if random.is_empty() {
        return Err(arbitrary::Error::NotEnoughData);
    }
    Ok(T::deserialize(Any(random)).expect("the type has only usual values"))
}

struct Any<'a, 'b>(&'a mut Unstructured<'b>);

impl Any<'_, '_> {
    fn pick<T: Copy>(&mut self, list: &[T]) -> Result<T, Unknown> {
        let picked = self.0.choose(list);
        picked.copied().map_err(|error| Unknown(error.to_string()))
    }

    fn number(&mut self, min: i64, max: i64) -> Result<i64, Unknown> {
        let fitting = NUMBERS.into_iter().filter(|it| (min..=max).contains(it));
        self.pick(&fitting.collect::<Vec<_>>())
    }

    fn is(&mut self) -> Result<bool, Unknown> {
        self.pick(&[false, true])
    }
}

macro_rules! numbers {
    ($($name:ident: $type:ty),*) => {$(
        fn $name<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
            visitor.visit_i64(self.number(<$type>::MIN.into(), <$type>::MAX.into())?)
        }
    )*};
}

impl<'de> Deserializer<'de> for Any<'_, '_> {
    type Error = Unknown;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Unknown> {
        Err(Unknown("a type of value that no message has".into()))
    }

    numbers!(deserialize_i8: i8, deserialize_i16: i16, deserialize_i32: i32, deserialize_i64: i64);
    numbers!(deserialize_u8: u8, deserialize_u16: u16, deserialize_u32: u32);

    fn deserialize_u64<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        visitor.visit_i64(self.number(0, i64::MAX)?)
    }

    fn deserialize_f64<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        visitor.visit_f64(self.pick(&FRACTIONS)?)
    }

    fn deserialize_bool<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        visitor.visit_bool(self.is()?)
    }

    fn deserialize_str<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        visitor.visit_str(self.pick(&TEXTS)?)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Unknown> {
        self.deserialize_str(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        match self.is()? {
            true => visitor.visit_some(self),
            false => visitor.visit_none(),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, Unknown> {
        let left = self.pick(&[0, 1, 2, 3])?;
        visitor.visit_seq(Several(self.0, left))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Unknown> {
        visitor.visit_map(Fields(self.0, fields))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        mut self,
        _: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Unknown> {
        let variant = self.pick(variants)?;
        visitor.visit_enum(Variant(self.0, variant))
    }

    forward_to_deserialize_any! {
        i128 u128 f32 char bytes byte_buf unit unit_struct newtype_struct tuple tuple_struct map
        identifier ignored_any
    }
}

/// So many random values.
struct Several<'a, 'b>(&'a mut Unstructured<'b>, usize);

impl<'de> SeqAccess<'de> for Several<'_, '_> {
    type Error = Unknown;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Unknown> {
        let Some(left) = self.1.checked_sub(1) else {
            return Ok(None);
        };
        self.1 = left;
        seed.deserialize(Any(self.0)).map(Some)
    }
}

/// A random value for each of these fields.
struct Fields<'a, 'b>(&'a mut Unstructured<'b>, &'static [&'static str]);

impl<'de> MapAccess<'de> for Fields<'_, '_> {
    type Error = Unknown;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Unknown> {
        let name: Option<StrDeserializer<'_, _>> = self.1.first().map(|it| it.into_deserializer());
        name.map(|name| seed.deserialize(name)).transpose()
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Unknown> {
        self.1 = &self.1[1..];
        seed.deserialize(Any(self.0))
    }
}

/// This variant with random contents.
struct Variant<'a, 'b>(&'a mut Unstructured<'b>, &'static str);

impl<'de> EnumAccess<'de> for Variant<'_, '_> {
    type Error = Unknown;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self), Unknown> {
        let name: StrDeserializer<'_, _> = self.1.into_deserializer();
        Ok((seed.deserialize(name)?, self))
    }
}

impl<'de> VariantAccess<'de> for Variant<'_, '_> {
    type Error = Unknown;

    fn unit_variant(self) -> Result<(), Unknown> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Unknown> {
        seed.deserialize(Any(self.0))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Unknown> {
        Err(Unknown("a tuple, which no message has".into()))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Unknown> {
        visitor.visit_map(Fields(self.0, fields))
    }
}
