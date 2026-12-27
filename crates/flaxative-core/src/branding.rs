//! User-facing product name only. Persistence, protocol and package identifiers retain
//! their established values independently of the name displayed to people.

/// A compile-time product label embedded in static copy. The base name is defined
/// only here; multiple literal pieces are joined with that same name.
#[macro_export]
macro_rules! product_text {
    ($first:literal $(, $part:literal)+ $(,)?) => {
        concat!($first, $("Aurora", $part),+)
    };
}

/// The display name of a standard or preview build (never a storage or protocol key).
pub const fn name(preview: bool) -> &'static str {
    if preview {
        product_text!("", " Preview")
    } else {
        product_text!("", "")
    }
}
