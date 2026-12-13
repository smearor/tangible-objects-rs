//! Occupancy field sets for anonymous single-contact tangibles.
//!
//! A [`FieldSet`] declares a grid of named [`Field`]s (shapes with
//! occupancy semantics) - either screen-absolute or relative to an
//! optional [`WindowAnchor`] (SINGLE_CONTACT_FIELD.md). Fields may be
//! rectangles, circles or polygons - see [`Shape`]
//! (FIELD_SET_PASSTHROUGH.md).

mod anchor;
mod cell;
mod circle_shape;
mod count;
mod field_name;
mod name;
mod policy;
mod policy_parse_error;
mod polygon_shape;
mod set;
mod set_count;
mod shape;

pub use anchor::WindowAnchor;
pub use cell::Field;
pub use circle_shape::CircleShape;
pub use count::FieldCount;
pub use field_name::FieldName;
pub use name::FieldSetName;
pub use policy::FieldPolicy;
pub use policy_parse_error::FieldPolicyParseError;
pub use polygon_shape::PolygonShape;
pub use set::FieldSet;
pub use set::default_stability;
pub use set_count::FieldSetCount;
pub use shape::Shape;
