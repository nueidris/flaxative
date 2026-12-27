//! Just enough of the protobuf wire format to split a message into its fields, read the ones
//! the client understands and write them back: varints, the four wire types proto3 uses
//! (`VARINT`, `I64`, `LEN`, `I32`), and nothing else. Groups (wire types 3 and 4) are
//! malformed here, as they are for the fork's own field splitter
//! (`fluxer_app/src/features/user/state/SyncedPreferencesEngine.ts`, `skipWireValue`).
//!
//! Reading never panics: every length is checked against the buffer.

use super::PrefsError;

/// Wire type of `int32`, `int64`, `uint32`, `uint64`, `bool` and enums.
pub const VARINT: u8 = 0;
/// Wire type of `fixed64`, `sfixed64` and `double`.
pub const I64: u8 = 1;
/// Wire type of `string`, `bytes`, embedded messages and packed repeated fields.
pub const LEN: u8 = 2;
/// Wire type of `fixed32`, `sfixed32` and `float`.
pub const I32: u8 = 5;

/// The largest field number protobuf allows (2^29 - 1).
const MAX_FIELD_NUMBER: u64 = (1 << 29) - 1;

/// One field occurrence of a message, as it is on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field<'a> {
    /// The field number.
    pub number: u32,
    /// Its value.
    pub value: WireValue<'a>,
    /// The whole occurrence, tag included: what to copy to write it back unchanged.
    pub bytes: &'a [u8],
}

/// The value of a [`Field`], by wire type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireValue<'a> {
    /// `VARINT`.
    Varint(u64),
    /// `I64`, little endian.
    I64([u8; 8]),
    /// `LEN`: the bytes after the length.
    Len(&'a [u8]),
    /// `I32`, little endian.
    I32([u8; 4]),
}

/// Splits `buf` into its field occurrences, in wire order. Fails on a truncated value, a
/// length past the end, field number 0 or a wire type other than the four above.
pub fn fields(buf: &[u8]) -> Result<Vec<Field<'_>>, PrefsError> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < buf.len() {
        let start = at;
        let tag = read_varint(buf, &mut at)?;
        let number = tag >> 3;
        if number == 0 || number > MAX_FIELD_NUMBER {
            return Err(malformed(start, "field number out of range"));
        }
        let value = match tag & 7 {
            0 => WireValue::Varint(read_varint(buf, &mut at)?),
            1 => WireValue::I64(take::<8>(buf, &mut at)?),
            2 => {
                let len = read_varint(buf, &mut at)?;
                let end = usize::try_from(len)
                    .ok()
                    .and_then(|len| at.checked_add(len))
                    .filter(|end| *end <= buf.len())
                    .ok_or_else(|| malformed(at, "length past the end"))?;
                let value = &buf[at..end];
                at = end;
                WireValue::Len(value)
            }
            5 => WireValue::I32(take::<4>(buf, &mut at)?),
            _ => return Err(malformed(start, "unsupported wire type")),
        };
        out.push(Field {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "checked against MAX_FIELD_NUMBER above"
            )]
            number: number as u32,
            value,
            bytes: &buf[start..at],
        });
    }
    Ok(out)
}

fn malformed(offset: usize, reason: &'static str) -> PrefsError {
    PrefsError::Malformed { offset, reason }
}

fn read_varint(buf: &[u8], at: &mut usize) -> Result<u64, PrefsError> {
    let start = *at;
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *buf
            .get(*at)
            .ok_or_else(|| malformed(start, "truncated varint"))?;
        *at += 1;
        // Bits past the 64th are dropped, as every protobuf decoder does.
        value |= u64::from(byte & 0x7f).checked_shl(shift).unwrap_or(0);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(malformed(start, "varint longer than 10 bytes"))
}

fn take<const N: usize>(buf: &[u8], at: &mut usize) -> Result<[u8; N], PrefsError> {
    let bytes = buf
        .get(*at..*at + N)
        .and_then(|slice| <[u8; N]>::try_from(slice).ok())
        .ok_or_else(|| malformed(*at, "truncated fixed-width value"))?;
    *at += N;
    Ok(bytes)
}

/// Appends `value` as a varint.
pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        #[expect(clippy::cast_possible_truncation, reason = "the low 7 bits")]
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    #[expect(clippy::cast_possible_truncation, reason = "below 0x80")]
    out.push(value as u8);
}

/// Appends a field's tag.
pub(crate) fn put_tag(out: &mut Vec<u8>, number: u32, wire_type: u8) {
    put_varint(out, (u64::from(number) << 3) | u64::from(wire_type));
}

/// Appends a `VARINT` field, unless it is 0 (proto3 leaves defaults out).
pub(crate) fn put_varint_field(out: &mut Vec<u8>, number: u32, value: u64) {
    if value != 0 {
        put_tag(out, number, VARINT);
        put_varint(out, value);
    }
}

/// Appends a `LEN` field, whatever its length (for repeated entries and map entries).
pub(crate) fn put_len_field(out: &mut Vec<u8>, number: u32, value: &[u8]) {
    put_tag(out, number, LEN);
    put_varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

/// Appends a singular `string` field, unless it is empty.
pub(crate) fn put_string_field(out: &mut Vec<u8>, number: u32, value: &str) {
    if !value.is_empty() {
        put_len_field(out, number, value.as_bytes());
    }
}

/// Appends an embedded message field, unless the message encodes to nothing.
pub(crate) fn put_message_field(out: &mut Vec<u8>, number: u32, encoded: &[u8]) {
    if !encoded.is_empty() {
        put_len_field(out, number, encoded);
    }
}
