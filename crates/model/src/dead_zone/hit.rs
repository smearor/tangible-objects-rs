use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Millimeters;

use super::DeadZoneName;
use crate::TouchPoint;

/// A contact observed inside a dead zone on one frame.
///
/// Emitted per zone-contact pair on the frame's pre-filter touch
/// set: a contact inside several zones produces one hit each.
/// Counted for every zone (`enabled` or not) - a disabled zone
/// observes, so its hit history still answers "is the ghost still
/// there". `suppressed` flags the `enabled && inside` cases that
/// actually ate the contact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeadZoneHit {
    /// Zone the contact fell into.
    pub zone: DeadZoneName,
    /// The observed contact (slot, tracking id, position).
    pub contact: TouchPoint,
    /// Center→contact distance - the radius-fitting signal: a zone
    /// must cover the largest observed offset plus margin.
    pub offset: Millimeters,
    /// Whether the zone suppressed the contact this frame - only
    /// `enabled` zones suppress; disabled ones observe.
    pub suppressed: bool,
}
