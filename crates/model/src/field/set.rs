use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use std::path::Path;
use std::path::PathBuf;

#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;

use super::Field;
use super::FieldName;
use super::FieldPolicy;
use super::FieldSetName;
use super::Shape;
use super::WindowAnchor;
use crate::FrameCount;
use crate::Region;
use crate::TouchPoint;

/// Default debounce stability for field sets (2 frames).
pub fn default_stability() -> FrameCount {
    FrameCount::new(2)
}

/// Default enabled state for field sets (`enabled = true`).
fn default_enabled() -> bool {
    true
}

/// A named set of occupancy fields - the application-supplied board.
///
/// Loaded from a `.toml` field-set file:
///
/// ```toml
/// name = "chess"
/// stability = 2
///
/// [window]          # optional: fields are window-relative
/// x_offset = 50.0
/// y_offset = 30.0
///
/// [[fields]]
/// name = "a1"
/// x_min = 0.0
/// y_min = 0.0
/// x_max = 100.0
/// y_max = 100.0
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::SimpleObject))]
#[cfg_attr(feature = "cynic", derive(cynic::QueryFragment))]
#[cfg_attr(
    feature = "cynic",
    cynic(
        schema_path = "../graphql/schema.graphql",
        graphql_type = "FieldSet",
        no_deserialize,
        rename_all = "camelCase"
    )
)]
pub struct FieldSet {
    /// Human-readable set name - the namespace of its fields.
    pub name: FieldSetName,
    /// Optional window anchor: field coordinates are interpreted
    /// relative to the application window instead of screen-absolute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowAnchor>,
    /// Consecutive frames required to confirm a count transition
    /// (debouncing, symmetric for place and lift). Default 2.
    #[serde(default = "default_stability")]
    pub stability: FrameCount,
    /// The occupancy cells of this set. Must be mutually disjoint -
    /// see [`Self::is_disjoint`].
    #[serde(rename = "fields")]
    pub fields: Vec<Field>,
    /// Whether contacts inside this set's fields are suppressed by the
    /// filter proxy (they never reach the OS). Default `false` -
    /// occupancy is informational only.
    ///
    /// Only meaningful under the `suppress` [`Self::policy`]: a
    /// `passthrough` policy wins over `suppress = true` (registration
    /// clears the flag and warns, FIELD_SET_PASSTHROUGH.md).
    #[serde(default)]
    pub suppress: bool,
    /// How the engine treats contacts inside the set's fields -
    /// `suppress` (default, today's pipeline) or `passthrough`
    /// (contacts bypass intervention and flow through unfiltered).
    #[serde(default)]
    pub policy: FieldPolicy,
    /// Whether the set participates in occupancy tracking and
    /// `suppress` filtering (`SetFieldSetEnabled` command). Disabled
    /// sets stay registered but are inert. Default `true`.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

impl FieldSet {
    /// Whether this set declares the `passthrough` policy - contacts
    /// inside its fields bypass intervention (guarded withholding,
    /// suppression, matching, spells) while occupancy stays tracked
    /// (FIELD_SET_PASSTHROUGH.md).
    pub fn is_passthrough(&self) -> bool {
        self.policy == FieldPolicy::Passthrough
    }

    /// Whether `suppress = true` collides with the `passthrough`
    /// policy - the policy wins, so registration clears the flag.
    /// Kept as a query so the registration path can warn before
    /// normalizing via [`Self::normalize_policy`].
    pub fn has_policy_conflict(&self) -> bool {
        self.is_passthrough() && self.suppress
    }

    /// Applies the policy precedence: `passthrough` wins over
    /// `suppress = true` by clearing the flag (callers warn when
    /// [`Self::has_policy_conflict`] was set beforehand).
    pub fn normalize_policy(&mut self) {
        if self.has_policy_conflict() {
            self.suppress = false;
        }
    }

    /// Whether `touch` lies inside `field` - evaluated in the field's
    /// coordinate space: window-relative when the set carries a
    /// `window` anchor, screen-absolute otherwise.
    pub fn field_contains(&self, field: &Field, touch: &TouchPoint) -> bool {
        let local = match &self.window {
            Some(anchor) => anchor.to_local(&touch.pos),
            None => Vec2::new(touch.pos.x, touch.pos.y),
        };
        field.shape.contains(&local)
    }

    /// Whether `point` lies inside any of the set's fields - same
    /// coordinate-space rules as [`Self::field_contains`] without
    /// singling out a field (SPELLS.md's field exclusion).
    pub fn contains_point(&self, point: &Vec2<Millimeters>) -> bool {
        let local = match &self.window {
            Some(anchor) => anchor.to_local(point),
            None => *point,
        };
        self.fields.iter().any(|field| field.shape.contains(&local))
    }

    /// Whether every field carries a usable shape and the shape kinds
    /// fit the anchor mode: a normalized `window` anchor (width +
    /// height set) only supports [`Shape::Rect`] - normalized
    /// `0.0..=1.0` coordinates have no defined meaning for circle
    /// radii or polygon vertices (FIELD_SET_PASSTHROUGH.md).
    pub fn is_valid(&self) -> bool {
        self.invalid_shape_field().is_none()
    }

    /// The first field violating the shape rules, if any - carries the
    /// name so a registration rejection can identify the offender.
    pub fn invalid_shape_field(&self) -> Option<FieldName> {
        let normalized = self
            .window
            .as_ref()
            .is_some_and(|anchor| anchor.width.is_some() && anchor.height.is_some());
        self.fields
            .iter()
            .find(|field| {
                !field.shape.is_valid() || (normalized && !matches!(field.shape, Shape::Rect(_)))
            })
            .map(|field| field.name.clone())
    }

    /// Whether all fields are mutually disjoint (no overlapping cells).
    /// Registration of an overlapping set is rejected.
    pub fn is_disjoint(&self) -> bool {
        self.overlap_pair().is_none()
    }

    /// The first overlapping field pair plus its intersection region -
    /// carries the fields (names + regions) so a rejection can say
    /// *where* they collide, not just which. Disjointness is measured
    /// on the shapes' bounding boxes - conservative for circles and
    /// polygons (FIELD_SET_PASSTHROUGH.md).
    pub fn overlap_pair(&self) -> Option<(&Field, &Field, Region)> {
        for (i, a) in self.fields.iter().enumerate() {
            for b in &self.fields[i + 1..] {
                if let Some(overlap) = a
                    .shape
                    .bounding_region()
                    .intersection(&b.shape.bounding_region())
                {
                    return Some((a, b, overlap));
                }
            }
        }
        None
    }

    /// Loads a field set from a `.toml` file.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        toml::from_str(&content)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }

    /// Loads all `.toml` field-set files from a directory, sorted by
    /// filename. Unreadable or invalid files are skipped and returned
    /// in the error list.
    pub fn load_dir(dir: &Path) -> (Vec<Self>, Vec<(PathBuf, std::io::Error)>) {
        let mut sets = Vec::new();
        let mut errors = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return (sets, errors);
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for file in files {
            match Self::load(&file) {
                Ok(set) => sets.push(set),
                Err(error) => errors.push((file, error)),
            }
        }
        (sets, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::FieldSet;
    use smearor_commons_geometry::Vec2;

    fn parse(toml: &str) -> Result<FieldSet, toml::de::Error> {
        toml::from_str(toml)
    }

    #[test]
    fn toml_parses_fields_and_defaults() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "chess"

            [[fields]]
            name = "a1"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 100.0
            "#,
        )?;
        assert_eq!(set.name.as_str(), "chess");
        assert_eq!(set.stability.as_u64(), 2);
        assert!(set.window.is_none());
        assert_eq!(set.fields.len(), 1);
        assert!(set.is_disjoint());
        Ok(())
    }

    #[test]
    fn window_anchor_and_normalized_fields() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            [window]
            x_offset = 50.0
            y_offset = 30.0
            width = 400.0
            height = 400.0

            [[fields]]
            name = "cell"
            x_min = 0.0
            y_min = 0.0
            x_max = 0.5
            y_max = 0.5
            "#,
        )?;
        let anchor = set.window.ok_or("window anchor expected")?;
        let local = anchor.to_local(&Vec2::new(250.0, 230.0));
        assert_eq!(local, Vec2::new(0.5, 0.5));
        assert!(set.fields[0].shape.contains(&local));
        let outside = anchor.to_local(&Vec2::new(350.0, 230.0));
        assert!(!set.fields[0].shape.contains(&outside));
        Ok(())
    }

    #[test]
    fn overlapping_fields_are_detected() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "bad"
            [[fields]]
            name = "a"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 100.0
            [[fields]]
            name = "b"
            x_min = 50.0
            y_min = 50.0
            x_max = 150.0
            y_max = 150.0
            "#,
        )?;
        assert!(!set.is_disjoint());
        Ok(())
    }

    #[test]
    fn circle_and_polygon_fields_parse() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            [[fields]]
            name = "pad"
            center = { x = 100.0, y = 140.0 }
            radius = 40.0
            [[fields]]
            name = "keybed"
            points = [[0.0, 0.0], [200.0, 0.0], [200.0, 80.0], [0.0, 80.0]]
            "#,
        )?;
        assert!(set.is_valid());
        assert!(set.is_disjoint());
        assert!(matches!(set.fields[0].shape, crate::Shape::Circle(_)));
        assert!(matches!(set.fields[1].shape, crate::Shape::Polygon(_)));
        Ok(())
    }

    #[test]
    fn invalid_shapes_fail_validation() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "bad"
            [[fields]]
            name = "degenerate"
            radius = 0.0
            center = { x = 0.0, y = 0.0 }
            "#,
        )?;
        assert!(!set.is_valid());
        let set = parse(
            r#"
            name = "bowtie"
            [[fields]]
            name = "self-crossing"
            points = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]
            "#,
        )?;
        assert!(!set.is_valid());
        Ok(())
    }

    #[test]
    fn normalized_anchor_rejects_non_rect_shapes() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            [window]
            x_offset = 50.0
            y_offset = 30.0
            width = 400.0
            height = 400.0

            [[fields]]
            name = "pad"
            center = { x = 0.5, y = 0.5 }
            radius = 0.2
            "#,
        )?;
        assert!(!set.is_valid());
        Ok(())
    }

    #[test]
    fn policy_defaults_to_suppress() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            [[fields]]
            name = "a1"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 100.0
            "#,
        )?;
        assert_eq!(set.policy, crate::FieldPolicy::Suppress);
        assert!(!set.is_passthrough());
        Ok(())
    }

    #[test]
    fn passthrough_policy_parses_and_reports() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            policy = "passthrough"
            [[fields]]
            name = "pad"
            center = { x = 100.0, y = 100.0 }
            radius = 40.0
            "#,
        )?;
        assert_eq!(set.policy, crate::FieldPolicy::Passthrough);
        assert!(set.is_passthrough());
        assert!(!set.has_policy_conflict());
        Ok(())
    }

    #[test]
    fn suppress_passthrough_conflict_normalizes() -> Result<(), Box<dyn std::error::Error>> {
        let mut set = parse(
            r#"
            name = "board"
            policy = "passthrough"
            suppress = true
            [[fields]]
            name = "pad"
            center = { x = 100.0, y = 100.0 }
            radius = 40.0
            "#,
        )?;
        assert!(set.has_policy_conflict());
        set.normalize_policy();
        assert!(!set.has_policy_conflict());
        assert!(!set.suppress);
        assert!(set.is_passthrough());
        Ok(())
    }

    /// Interface roundtrip: `fields.d` persists in the new format -
    /// serialize a mixed-shape passthrough set and parse it back
    /// (FIELD_SET_PASSTHROUGH phase 3).
    #[test]
    fn shapes_and_policy_toml_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
        let set = parse(
            r#"
            name = "board"
            policy = "passthrough"
            [[fields]]
            name = "cell"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 80.0
            [[fields]]
            name = "pad"
            center = { x = 100.0, y = 140.0 }
            radius = 40.0
            [[fields]]
            name = "tri"
            points = [[0.0, 0.0], [200.0, 0.0], [200.0, 80.0]]
            "#,
        )?;
        assert!(set.is_passthrough());
        assert!(set.is_valid());
        let serialized = toml::to_string(&set)?;
        let reparsed: FieldSet = toml::from_str(&serialized)?;
        assert!(reparsed.is_passthrough());
        assert_eq!(reparsed.fields.len(), 3);
        assert!(reparsed.is_valid());
        // old files without `policy`/`shape` keys still load (serde
        // defaults + untagged rect shape)
        let legacy = parse(
            r#"
            name = "legacy"
            [[fields]]
            name = "cell"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 80.0
            "#,
        )?;
        assert!(!legacy.is_passthrough());
        assert!(legacy.is_valid());
        Ok(())
    }
}
